//! What a run shows: the answer as it arrives, and a line for each step.

use super::log::Log;
use super::markdown;
use super::style::{cut, paint, Style};
use super::term;
use rak::agent::Event;
use rak::text::one_line;
use serde_json::{json, Value};
use std::cell::RefCell;
use std::io::Write;
use std::rc::Rc;

/// `edit_file src/a.rs (3 → 5 lines)`: enough to follow along, never the
/// whole text of an edit.
/// The project folder, for showing paths in it relative to it.
static PROJECT: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// Set once, when the run starts.
pub fn set_project(folder: &std::path::Path) {
    let _ = PROJECT.set(folder.to_string_lossy().trim_end_matches('/').to_string());
}

/// Pure — unit-tested. A path inside `project` shown relative to it, so the
/// part that tells files apart is not cut off; anything else as it is.
pub fn relative_to(project: &str, value: &str) -> String {
    match value.strip_prefix(project) {
        Some("") => ".".to_string(),
        Some(rest) if rest.starts_with('/') => rest.trim_start_matches('/').to_string(),
        _ => value.to_string(),
    }
}

fn shown(value: &str) -> String {
    match PROJECT.get() {
        Some(project) if !project.is_empty() => relative_to(project, value),
        _ => value.to_string(),
    }
}

pub fn describe(name: &str, args: &Value) -> String {
    let path_text = |key: &str| shown(args.get(key).and_then(Value::as_str).unwrap_or(""));
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("");
    let lines = |key: &str| text(key).split('\n').count();
    match name {
        "edit_file" => match args.get("edits").and_then(Value::as_array) {
            Some(list) => format!("edit_file {}  ({} edits)", path_text("path"), list.len()),
            None => format!("edit_file {}  ({} → {} lines)", path_text("path"), lines("old_text"), lines("new_text")),
        },
        "write_file" => format!("write_file {}  ({} bytes)", path_text("path"), text("content").len()),
        "apply_patch" => match rak::tools::patch::parse(text("patch")) {
            Some(hunks) => {
                let (n, added, removed) = rak::tools::patch::counts(&hunks);
                format!("apply_patch {}  ({n} hunk{}, +{added}/-{removed})", path_text("path"), if n == 1 { "" } else { "s" })
            }
            None => format!("apply_patch {}", path_text("path")),
        },
        "run_shell" => format!("run_shell {}", one_line(text("command"), 110)),
        "delegate" => format!("delegate  {}", one_line(text("task"), 90)),
        "todo" => {
            let steps = args.get("steps").and_then(Value::as_array).map_or(0, Vec::len);
            let done = args.get("steps").and_then(Value::as_array).map_or(0, |s| s.iter().filter(|s| s["status"] == "done").count());
            format!("todo  ({done}/{steps} done)")
        }
        "brainstorm" => {
            let with = if text("model").is_empty() { String::new() } else { format!(" with {}", one_line(text("model"), 40)) };
            format!("brainstorm{with}: {}", one_line(text("question"), 80))
        }
        "workflow" => match text("action") {
            "save" => {
                let (wf, _) = rak::workflow::parse(text("markdown"));
                let when = wf.when.as_ref().map(|w| format!(", {w}")).unwrap_or_default();
                format!("workflow save \"{}\"  ({}{when})", one_line(&wf.name, 60), plural(wf.all_steps().len(), "step"))
            }
            action => format!("workflow {action} {}", one_line(text("name"), 80)).trim_end().to_string(),
        },
        "save_skill" => format!("save_skill \"{}\"  ({} lines)", one_line(text("name"), 60), lines("instructions")),
        _ => {
            let mut parts: Vec<String> = args
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| format!("{k}={}", one_line(&v.as_str().map(shown).unwrap_or_else(|| v.to_string()), 60)))
                .collect();
            parts.sort();
            format!("{name} {}", parts.join(" "))
        }
    }
}

/// Pure — unit-tested. The lines shown when rak moves to another model:
/// what happens now, short enough not to be cut, then the error on its own
/// line, unless the person was just asked with that error in the question.
/// Each line comes with whether it may be cut to the terminal's width: when
/// nothing answers at the address, or no connection is made, the error is
/// whole, with `explain`'s words on where the address came from.
pub fn fallback_note(
    to: &str,
    why: &str,
    failure: rak::fallback::Failure,
    asked: bool,
    explain: &dyn Fn(&str) -> String,
) -> Vec<(String, bool)> {
    use rak::fallback::Failure;
    let now = match failure {
        Failure::Midway => format!("doing this step again with {to}"),
        _ => format!("now using {to}"),
    };
    let mut lines = vec![(now, true)];
    let at_an_address = rak::provider::nothing_answers_at(why).is_some() || rak::provider::cannot_connect_at(why).is_some();
    if !asked {
        lines.push(if at_an_address { (explain(why), false) } else { (one_line(why, 200), true) });
    }
    lines
}

/// Pure — unit-tested. "1 turn", "2 turns".
pub fn plural(n: usize, word: &str) -> String {
    if n == 1 {
        format!("1 {word}")
    } else {
        format!("{n} {word}s")
    }
}

/// Pure — unit-tested. "3 tool calls", or "3 tool calls (+14 in helpers)"
/// when delegate's helpers made calls of their own.
pub fn calls(own: usize, helpers: usize) -> String {
    let own = plural(own, "tool call");
    if helpers == 0 {
        own
    } else {
        format!("{own} (+{helpers} in helpers)")
    }
}

/// What is on screen, shared by everything that prints during a request.
pub struct Ui {
    /// Chat: progress goes to stdout with the answer. One request: to stderr,
    /// so `rak "…" > answer.txt` holds only the answer.
    pub chat: bool,
    /// Progress lines are shown at all.
    pub show: bool,
    pub out_color: bool,
    pub err_color: bool,
    /// The answer's text is printed as it arrives.
    pub live: bool,
    pub renderer: Option<markdown::Renderer>,
    /// The last text printed did not end its line.
    pub line_open: bool,
    /// The fallback question was just shown, with the error in it.
    pub asked: bool,
    /// The `Thinking…` line, on a terminal.
    pub thinking: Option<super::thinking::Thinking>,
}

impl Ui {
    /// A model call begins: after a second with nothing to show, `Thinking…`.
    pub fn wait(&mut self) {
        if self.show && !self.line_open {
            if let Some(thinking) = &mut self.thinking {
                thinking.start();
            }
        }
    }

    /// Takes the `Thinking…` line away before anything else is shown; a long
    /// wait leaves one line saying how long it was.
    pub fn waited(&mut self) {
        let Some(waited) = self.thinking.as_mut().and_then(|thinking| thinking.stop()) else { return };
        if waited >= super::thinking::WORTH_NOTING {
            self.progress(Some(Style::Dim), &super::thinking::label("Thought for", waited.as_secs()));
        }
    }

    /// A piece of the answer, as it arrives.
    pub fn delta(&mut self, piece: &str) {
        if !self.live {
            return;
        }
        match &mut self.renderer {
            // Markdown is shown a whole line at a time.
            Some(renderer) => print!("{}", renderer.push(piece)),
            None => {
                print!("{piece}");
                self.line_open = !piece.ends_with('\n');
            }
        }
        let _ = std::io::stdout().flush();
    }

    /// Writes out answer text still held back and ends its line. Before a
    /// tool runs or asks, so what the model said before the call is shown
    /// before it, and at the end of the answer.
    pub fn end_line(&mut self) {
        if let Some(renderer) = &mut self.renderer {
            let rest = renderer.finish();
            if !rest.is_empty() {
                println!("{rest}");
            }
        }
        if self.line_open {
            println!();
            self.line_open = false;
        }
        let _ = std::io::stdout().flush();
    }

    /// A progress line, styled for whichever stream it lands on.
    pub fn progress(&mut self, style: Option<Style>, text: &str) {
        if !self.show {
            return;
        }
        self.end_line();
        let styled = |color: bool| style.map(|s| paint(color, s, text)).unwrap_or_else(|| text.to_string());
        if self.chat {
            println!("{}", styled(self.out_color));
        } else {
            eprintln!("{}", styled(self.err_color));
        }
    }

    /// A whole answer that was not shown as it arrived.
    pub fn answer(&mut self, text: &str) {
        match &mut self.renderer {
            Some(_) => {
                let mut renderer = markdown::Renderer::default();
                print!("{}", renderer.push(&format!("{text}\n")));
                let rest = renderer.finish();
                if !rest.is_empty() {
                    println!("{rest}");
                }
            }
            None => println!("{text}"),
        }
    }
}

/// A progress line cut to the terminal's width, so it stays one line.
pub fn fit(line: &str) -> String {
    cut(line, term::size().0.saturating_sub(1).max(20))
}

/// Pure — unit-tested. The line for a retry. When nothing answers at the
/// address it is retried twice, quickly, and the whole message comes after,
/// so this line names the address only.
pub fn retry_line(attempt: usize, error: &str) -> String {
    if let Some(url) = rak::provider::nothing_answers_at(error) {
        return format!("  nothing answers at {url} — trying again…");
    }
    match rak::provider::cannot_connect_at(error) {
        Some((url, why)) => format!("  could not reach {url} ({why}) — trying again ({attempt})…"),
        None => format!("  retrying model call ({attempt}): {}", one_line(error, 120)),
    }
}

/// What the agent's events do: written to the log, and shown.
/// `explain`: where the model server's address came from, for an error that
/// says nothing answers there (`session::name_address`).
pub fn reporter(log: Log, ui: Rc<RefCell<Ui>>, explain: impl Fn(&str) -> String) -> impl for<'a> FnMut(&Event<'a>) {
    move |event| {
        let mut ui = ui.borrow_mut();
        // Whatever comes next is shown where the `Thinking…` line was.
        if !matches!(event, Event::Calling) {
            ui.waited();
        }
        match event {
            Event::Calling => ui.wait(),
            Event::Replied => {}
            Event::ModelCalled { turn, usage, millis } => {
                log.write(json!({ "event": "model_call", "turn": turn, "input_tokens": usage.input, "cached_tokens": usage.cached, "cache_write_tokens": usage.cache_write, "output_tokens": usage.output, "ms": millis }));
            }
            Event::Retrying { attempt, error } => {
                log.write(json!({ "event": "retry", "attempt": attempt, "error": error }));
                ui.progress(Some(Style::Yellow), &retry_line(*attempt, error));
            }
            Event::Delta(piece) => ui.delta(piece),
            Event::Text(text) => {
                log.write(json!({ "event": "text", "text": text }));
                if !ui.live {
                    ui.progress(None, text.trim());
                }
            }
            Event::ToolStarted { name, args } => {
                log.write(json!({ "event": "tool_call", "tool": name, "arguments": args }));
                ui.progress(Some(Style::Cyan), &fit(&format!("→ {}", describe(name, args))));
            }
            Event::ToolFinished { name, ok, denied, text, millis } => {
                log.write(json!({ "event": "tool_result", "tool": name, "ok": ok, "denied": denied, "ms": millis, "result": text }));
                if *denied {
                    ui.progress(Some(Style::Yellow), "  ✗ not allowed");
                } else if *name == "todo" && *ok {
                    // The task list is shown whole: it is the plan the person follows.
                    for line in text.lines().skip(1).filter(|l| !l.starts_with("Mark progress with")) {
                        ui.progress(Some(Style::Dim), &fit(&format!("    {line}")));
                    }
                } else {
                    let line = format!("  {} {}", if *ok { "✓" } else { "✗" }, one_line(&without_numbers(name, text), 110));
                    ui.progress(Some(if *ok { Style::Dim } else { Style::Red }), &fit(&line));
                    if let Some(shown) = edited_test_line(name, *ok, text) {
                        ui.progress(Some(Style::Yellow), &fit(&shown));
                    }
                    if let Some(shown) = fence_line(name, text) {
                        ui.progress(Some(Style::Yellow), &fit(shown));
                    }
                }
            }
            Event::Note(note) => {
                log.write(json!({ "event": "note", "note": note }));
                ui.progress(Some(Style::Dim), &format!("  {note}"));
            }
            Event::FellBack { to, why, failure } => {
                log.write(json!({ "event": "fallback", "to": to, "error": why, "reason": format!("{failure:?}") }));
                // Progress is hidden (--json, --quiet): a switch still says why, on stderr.
                if !ui.show {
                    eprintln!("rak: now using {to}: {}", rak::text::one_line(why, 200));
                }
                ui.end_line();
                let asked = std::mem::take(&mut ui.asked);
                for (i, (line, may_cut)) in fallback_note(to, why, *failure, asked, &explain).iter().enumerate() {
                    let (style, mark) = if i == 0 { (Style::Yellow, "↪ ") } else { (Style::Dim, "  ") };
                    let line = format!("{mark}{line}");
                    ui.progress(Some(style), &if *may_cut { fit(&line) } else { line });
                }
            }
        }
    }
}

/// The path of an existing test a tool result says was edited.
fn edited_test(text: &str) -> Option<&str> {
    let line = text.lines().find_map(|l| l.strip_prefix("Note: ").filter(|r| r.contains(rak::tools::EXISTING_TEST_NOTE)))?;
    line.split(&format!(" {}", rak::tools::EXISTING_TEST_NOTE)).next()
}

/// The line shown when a finished tool edited an existing test: only the edit
/// tools' own successful results count, never text a tool merely returned.
fn edited_test_line(name: &str, ok: bool, text: &str) -> Option<String> {
    if !(ok && matches!(name, "write_file" | "edit_file" | "apply_patch")) {
        return None;
    }
    edited_test(text).map(|path| format!("  edited an existing test: {path}"))
}

/// The line shown when the fence may have stopped a command's write, or when
/// there is no fence to stop one: only for the tools that run commands, whose
/// result ends with rak's own note.
fn fence_line(name: &str, text: &str) -> Option<&'static str> {
    if !matches!(name, "run_shell" | "run_terminal") {
        return None;
    }
    let last = text.lines().last()?;
    if last.starts_with(rak::tools::fence::STOPPED) {
        Some("  the fence may have stopped a write (/add-dir PATH or --no-fence allows it)")
    } else if last.starts_with(rak::tools::fence::MISSING) {
        Some("  no fence here: commands nobody is asked about can write anywhere")
    } else {
        None
    }
}

/// The start of what `read_file` gave, without the line numbers that are there
/// for the model; any other tool's result as it is.
fn without_numbers(tool: &str, text: &str) -> String {
    if tool != "read_file" {
        return text.to_string();
    }
    let bare = |line: &'_ str| match line.split_once('\t') {
        Some((n, rest)) if n.bytes().all(|b| b.is_ascii_digit()) => rest.to_string(),
        _ => line.to_string(),
    };
    // One row is shown: a few lines fill it.
    text.lines().take(40).map(bare).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    #[test]
    fn line_numbers_are_left_out_of_the_row_under_a_read() {
        assert_eq!(super::without_numbers("read_file", "[lines 2–3 of 5]\n2\ta\n3\tb\tc"), "[lines 2–3 of 5]\na\nb\tc");
        assert_eq!(super::without_numbers("run_shell", "2\ta"), "2\ta");
    }

    use super::*;

    #[test]
    fn a_retry_after_a_refused_connection_is_one_short_line() {
        let refused = rak::provider::nothing_answers("http://host.docker.internal:11999/v1");
        assert_eq!(super::retry_line(1, &refused), "  nothing answers at http://host.docker.internal:11999/v1 — trying again…");
        let timed_out = rak::provider::cannot_connect("http://10.255.255.1:11434/v1", "connection timed out");
        assert_eq!(
            super::retry_line(3, &timed_out),
            "  could not reach http://10.255.255.1:11434/v1 (connection timed out) — trying again (3)…"
        );
        let busy = "the model server answered 503: busy";
        assert_eq!(super::retry_line(2, busy), "  retrying model call (2): the model server answered 503: busy");
    }

    fn note(path: &str) -> String {
        format!("Replaced 1 occurrence in x.\nNote: {path} {}. Fix your code.", rak::tools::EXISTING_TEST_NOTE)
    }

    #[test]
    fn an_edited_existing_test_is_picked_out_of_a_result() {
        assert_eq!(edited_test(&note("tests/test_a.py")), Some("tests/test_a.py"));
        assert_eq!(edited_test("Replaced 1 occurrence in a.py."), None);
    }

    #[test]
    fn a_line_with_the_phrase_but_not_the_note_prefix_is_not_a_note() {
        let text = format!("fn x() {{ \"tests/a.py {}\" }}", rak::tools::EXISTING_TEST_NOTE);
        assert_eq!(edited_test(&text), None);
    }

    #[test]
    fn a_stopped_write_is_shown_only_for_a_command_and_only_from_raks_own_note() {
        let text = format!("exit 1\nrm: Operation not permitted\n{} …)", rak::tools::fence::STOPPED);
        assert!(fence_line("run_shell", &text).unwrap().contains("--no-fence"));
        assert_eq!(fence_line("read_file", &text), None);
        assert_eq!(fence_line("run_shell", &format!("{text}\nmore")), None);
        assert!(fence_line("run_terminal", &format!("exit 0\n{} …)", rak::tools::fence::MISSING)).unwrap().contains("no fence here"));
    }

    #[test]
    fn only_a_successful_edit_tool_shows_the_edited_test_line() {
        let text = note("tests/test_a.py");
        for tool in ["write_file", "edit_file", "apply_patch"] {
            assert_eq!(edited_test_line(tool, true, &text).as_deref(), Some("  edited an existing test: tests/test_a.py"));
        }
        for tool in ["read_file", "run_shell", "delegate", "mcp__x__y"] {
            assert_eq!(edited_test_line(tool, true, &text), None, "{tool}");
        }
        assert_eq!(edited_test_line("edit_file", false, &text), None);
    }

    #[test]
    fn helper_calls_are_shown_apart() {
        assert_eq!(calls(3, 0), "3 tool calls");
        assert_eq!(calls(1, 14), "1 tool call (+14 in helpers)");
    }

    #[test]
    fn steps_are_described_briefly() {
        let edit = json!({ "path": "a.rs", "old_text": "x\ny\nz", "new_text": "x" });
        assert_eq!(describe("edit_file", &edit), "edit_file a.rs  (3 → 1 lines)");
        let many = json!({ "path": "a.rs", "edits": [{ "old_text": "x", "new_text": "y" }, { "old_text": "p", "new_text": "q" }] });
        assert_eq!(describe("edit_file", &many), "edit_file a.rs  (2 edits)");
        assert_eq!(describe("write_file", &json!({ "path": "b", "content": "hello" })), "write_file b  (5 bytes)");
        assert_eq!(
            describe("apply_patch", &json!({ "path": "c", "patch": "@@ -1 +1,2 @@\n-a\n+b\n+c\n" })),
            "apply_patch c  (1 hunk, +2/-1)"
        );
        assert_eq!(describe("run_shell", &json!({ "command": "cargo  test\n--quiet" })), "run_shell cargo test --quiet");
        assert_eq!(describe("files__search", &json!({ "q": "x", "limit": 3 })), "files__search limit=3 q=x");
        assert_eq!(relative_to("/home/a/rak", "/home/a/rak/src/agent.rs"), "src/agent.rs");
        assert_eq!(relative_to("/home/a/rak", "/home/a/rak"), ".");
        assert_eq!(relative_to("/home/a/rak", "/home/a/rakish/x.rs"), "/home/a/rakish/x.rs", "a folder that only starts the same");
        assert_eq!(relative_to("/home/a/rak", "/etc/hosts"), "/etc/hosts");
        use rak::fallback::Failure;
        let same = |why: &str| why.to_string();
        let cut = |line: &str| (line.to_string(), true);
        assert_eq!(
            fallback_note("anthropic · claude-haiku-5-5", "the model server answered 503: busy", Failure::Transient, false, &same),
            [cut("now using anthropic · claude-haiku-5-5"), cut("the model server answered 503: busy")],
            "what happens now on its own line, so a long error never cuts it"
        );
        assert_eq!(fallback_note("x · y", "connection reset", Failure::Midway, false, &same)[0], cut("doing this step again with x · y"));
        assert_eq!(
            fallback_note("x · y", "answered 401: bad key", Failure::Config, true, &same),
            [cut("now using x · y")],
            "the question showed the error"
        );
        // Nothing answers, or no connection: the whole message, naming where
        // the address came from, never cut to the terminal's width.
        let named = |why: &str| format!("{why} (named)");
        for down in [
            rak::provider::nothing_answers("http://localhost:9/v1"),
            rak::provider::cannot_connect("http://10.255.255.1:11434/v1", "connection timed out"),
        ] {
            assert_eq!(
                fallback_note("ollama · kimi-k2.6:cloud", &down, Failure::Transient, false, &named),
                [cut("now using ollama · kimi-k2.6:cloud"), (format!("{down} (named)"), false)]
            );
        }
        assert_eq!(
            (plural(1, "turn"), plural(2, "turn"), plural(0, "tool call")),
            ("1 turn".into(), "2 turns".into(), "0 tool calls".into())
        );
    }
}
