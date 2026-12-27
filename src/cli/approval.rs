//! Asking before a tool changes something. -y (or /yes) runs everything;
//! otherwise rak asks at the terminal, and with no terminal to ask it stops
//! rather than let the model look for another way.

use super::output::{describe, Ui};
use super::style::{paint, Style};
use rak::agent::Approval;
use rak::interrupt::Stop;
use serde_json::Value;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::io::{BufRead, Write};
use std::rc::Rc;

/// What the person typed at the prompt. Anything that isn't a yes is a no.
#[derive(Debug, PartialEq)]
pub enum Answer {
    Once,
    /// This tool, for the rest of the session.
    AlwaysTool,
    /// Every tool of this MCP server, for the rest of the session.
    AlwaysServer,
    Everything,
    No,
    /// Not one of the answers: asked again, never taken as a no or a yes.
    Unclear,
}

/// Pure — unit-tested. `A` (capital) is "everything"; `a` is "always for this
/// tool"; `s` only means something for an MCP server's tool. Enter alone and
/// `n` are a no. Anything else is unclear: a slip of the hand should not end
/// an hour's request, and must not allow anything either.
pub fn answer(typed: &str, has_server: bool) -> Answer {
    match typed.trim() {
        "y" | "Y" | "yes" | "Yes" => Answer::Once,
        "a" | "always" => Answer::AlwaysTool,
        "s" | "server" if has_server => Answer::AlwaysServer,
        "A" | "all" | "everything" => Answer::Everything,
        "" | "n" | "N" | "no" | "No" => Answer::No,
        _ => Answer::Unclear,
    }
}

/// Pure — unit-tested. What was typed, with keys that show nothing on screen
/// (an arrow, a control key) made visible, cut short.
pub fn as_typed(typed: &str) -> String {
    let shown: String = typed.trim_end_matches(['\n', '\r']).chars().flat_map(|c| c.escape_debug()).take(40).collect();
    shown.replace("\\u{1b}", "<Esc>")
}

/// Most lines of a change shown before its approval; the rest are counted.
const MAX_CHANGE_LINES: usize = 40;
/// Unchanged lines shown around an edit, on each side.
const CONTEXT: usize = 2;

/// Pure — unit-tested. The lines an edit removes and adds, as `    - old` and
/// `    + new`, with up to two unchanged lines around them: the lines both
/// texts share at the start and the end are not shown as changed.
pub fn edit_lines(old: &str, new: &str) -> Vec<String> {
    let old: Vec<&str> = old.trim_end_matches('\n').split('\n').collect();
    let new: Vec<&str> = new.trim_end_matches('\n').split('\n').collect();
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let end = old[start..].iter().rev().zip(new[start..].iter().rev()).take_while(|(a, b)| a == b).count();
    let mut lines: Vec<String> = old[start.saturating_sub(CONTEXT)..start].iter().map(|l| format!("      {l}")).collect();
    lines.extend(old[start..old.len() - end].iter().map(|l| format!("    - {l}")));
    lines.extend(new[start..new.len() - end].iter().map(|l| format!("    + {l}")));
    lines.extend(old[old.len() - end..].iter().take(CONTEXT).map(|l| format!("      {l}")));
    lines
}

/// Pure — unit-tested. What a file-changing tool will change, line by line,
/// cut at `MAX_CHANGE_LINES`. Empty for any other tool.
pub fn change_lines(name: &str, args: &Value) -> Vec<String> {
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("");
    let mut lines = match name {
        // Several changes in one call: each shown in order, numbered when there are more than one.
        "edit_file" if args.get("edits").is_some_and(Value::is_array) => {
            let edits = args["edits"].as_array().map_or(&[][..], Vec::as_slice);
            let field = |edit: &Value, key: &str| edit.get(key).and_then(Value::as_str).unwrap_or("").to_string();
            let mut lines = Vec::new();
            for (i, edit) in edits.iter().enumerate() {
                if edits.len() > 1 {
                    lines.push(format!("      edit {} of {}", i + 1, edits.len()));
                }
                lines.extend(edit_lines(&field(edit, "old_text"), &field(edit, "new_text")));
            }
            lines
        }
        "edit_file" => edit_lines(text("old_text"), text("new_text")),
        "write_file" => text("content").trim_end_matches('\n').split('\n').map(|l| format!("    + {l}")).collect(),
        "apply_patch" => text("patch")
            .lines()
            .filter(|l| !l.starts_with("--- ") && !l.starts_with("+++ "))
            .map(|l| match l.split_at_checked(1) {
                Some(("+" | "-", rest)) => format!("    {} {rest}", &l[..1]),
                _ if l.starts_with("@@") => format!("    {l}"),
                _ => format!("      {}", l.strip_prefix(' ').unwrap_or(l)),
            })
            .collect(),
        _ => Vec::new(),
    };
    // The text is the model's: a control character (an escape sequence that
    // could redraw the screen) is shown, never sent to the terminal.
    for line in &mut lines {
        if line.chars().any(|c| c.is_control() && c != '\t') {
            *line = line.chars().flat_map(|c| if c.is_control() && c != '\t' { c.escape_debug().collect() } else { vec![c] }).collect();
        }
    }
    if lines.len() > MAX_CHANGE_LINES {
        let more = lines.len() - MAX_CHANGE_LINES;
        lines.truncate(MAX_CHANGE_LINES);
        lines.push(format!("    … {more} more line{}", if more == 1 { "" } else { "s" }));
    }
    lines
}

/// The question in colour: a change's removed lines red and added lines green.
fn painted(color: bool, name: &str, question: &str) -> String {
    let edits = matches!(name, "edit_file" | "write_file" | "apply_patch");
    question
        .split_inclusive('\n')
        .map(|line| {
            let style = match line.get(..6) {
                Some("    - ") if edits => Style::Red,
                Some("    + ") if edits => Style::Green,
                _ => Style::Yellow,
            };
            paint(color, style, line)
        })
        .collect()
}

/// Pure — unit-tested. The question, for `name` called with `args`.
/// A shell command is shown whole, line breaks kept: nobody should approve a
/// command they could only read the start of. A file change shows the lines
/// it removes and adds. Other tools get their short description.
pub fn question(name: &str, args: &Value, server: Option<&str>) -> String {
    let scope = server.map(|s| format!("  [s] all {s} tools")).unwrap_or_default();
    let what = match (name, args.get("command").and_then(Value::as_str)) {
        ("run_shell", Some(command)) => {
            let background = if args.get("background") == Some(&Value::Bool(true)) { " (in the background)" } else { "" };
            let lines: Vec<String> = command.trim_end().lines().map(|l| format!("    {l}")).collect();
            format!("run_shell{background}:\n{}", lines.join("\n"))
        }
        // The same for a terminal, with the keys it will type.
        ("run_terminal", Some(_)) => {
            let lines: Vec<String> = terminal_lines(args).iter().map(|l| format!("    {l}")).collect();
            format!("run_terminal:\n{}", lines.join("\n"))
        }
        // A skill is instructions every later session follows: shown whole.
        ("save_skill", _) => {
            let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim();
            let scope = if text("scope") == "project" { "this project only" } else { "every project" };
            let body: Vec<String> = text("instructions").lines().map(|l| format!("    │ {l}")).collect();
            format!("save_skill \"{}\" for {scope}:\n    {}\n{}", text("name"), text("description"), body.join("\n"))
        }
        // A script that will run on this machine whenever the tool is called: shown whole.
        ("save_tool", _) => {
            let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim();
            let scope = if text("scope") == "project" { "this project only" } else { "every project" };
            let asks = if args.get("safe") == Some(&Value::Bool(true)) {
                "runs without asking (marked as changing nothing)"
            } else {
                "asks before each run"
            };
            let needs: Vec<&str> = args["needs"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let keys = if needs.is_empty() { String::new() } else { format!("\n    is given the keys: {}", needs.join(", ")) };
            let tried = match args.get("test_input").filter(|v| v.is_object()) {
                Some(input) => format!("\n    and is run once now with {input}"),
                None => String::new(),
            };
            let body: Vec<String> = text("code").lines().map(|l| format!("    │ {l}")).collect();
            format!(
                "save_tool \"{}\" ({}) for {scope}:\n    {}\n    {asks}{keys}{tried}\n{}",
                text("name"),
                text("language"),
                text("description"),
                body.join("\n")
            )
        }
        // Steps a later session can run in one go: shown whole.
        ("save_routine", _) => {
            let name = args.get("name").and_then(Value::as_str).unwrap_or("");
            let steps: Vec<String> = args["steps"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
                .map(|(i, s)| format!("    {}. {} {}", i + 1, s["tool"].as_str().unwrap_or("?"), s["arguments"]))
                .collect();
            format!("save_routine \"{name}\":\n{}", steps.join("\n"))
        }
        // A note every later session gets: shown whole.
        ("remember", _) => {
            let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").trim();
            let scope = if text("scope") == "everywhere" { "every project" } else { "this project" };
            format!("remember, for {scope}:\n    │ {}", text("note"))
        }
        // A download of hundreds of MB: said plainly, with where it goes.
        ("use_engine", _) => engine_question(args).map_or_else(|| describe(name, args), |asked| format!("use_engine: {asked}")),
        ("edit_file" | "write_file" | "apply_patch", _) => {
            let lines = change_lines(name, args);
            if lines.is_empty() {
                describe(name, args)
            } else {
                format!("{}:\n{}", describe(name, args), lines.join("\n"))
            }
        }
        _ => describe(name, args),
    };
    format!("? allow {what}\n  [y]es  [n]o  [a]lways for {name}{scope}  [A] everything this session (then Enter) › ")
}

/// run_terminal's command, line by line, then its keys on one line.
fn terminal_lines(args: &Value) -> Vec<String> {
    let command = args.get("command").and_then(Value::as_str).unwrap_or("");
    let mut lines: Vec<String> = command.trim_end().lines().map(str::to_string).collect();
    let keys: Vec<String> = args["keys"].as_array().into_iter().flatten().map(Value::to_string).collect();
    if !keys.is_empty() {
        lines.push(format!("keys: [{}]", keys.join(", ")));
    }
    lines
}

/// What use_engine's first call downloads, when the engine is missing.
fn engine_question(args: &Value) -> Option<String> {
    let engine = rak::engines::find(args.get("name").and_then(Value::as_str)?)?;
    let home = rak::engines::home()?;
    engine.installed(&home).is_none().then(|| engine.asking(&home))
}

/// What the person has allowed for the rest of the chat: `A` (everything),
/// `a` (a tool) or `s` (an MCP server's tools). Saved with the chat, so
/// continuing it (`rak -c`, `/resume`) does not ask for the same things again.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Granted {
    pub everything: bool,
    pub tools: std::collections::BTreeSet<String>,
    pub servers: std::collections::BTreeSet<String>,
    /// When the first of these was given (seconds since 1970): a continued
    /// chat keeps them only for `allow_hours` after that.
    pub since: u64,
}

/// How long a continued chat keeps what was allowed, when nothing is set.
pub const DEFAULT_ALLOW_HOURS: u64 = 24;

/// Pure — unit-tested. `RAK_ALLOW_HOURS` as a number of hours: 0 means a
/// continued chat always asks again. Empty or not a number: the default.
pub fn allow_hours(setting: Option<&str>) -> u64 {
    setting.map(str::trim).filter(|typed| !typed.is_empty()).and_then(|typed| typed.parse::<u64>().ok()).unwrap_or(DEFAULT_ALLOW_HOURS)
}

fn hours(n: u64) -> String {
    format!("{n} hour{}", if n == 1 { "" } else { "s" })
}

impl Granted {
    fn holds_anything(&self) -> bool {
        self.everything || !self.tools.is_empty() || !self.servers.is_empty()
    }

    /// Called when the person answers a, s or A: the clock starts at the first.
    pub fn stamp(&mut self, now: u64) {
        if self.since == 0 {
            self.since = now;
        }
    }

    /// Pure — unit-tested. Hours left before a continued chat asks again;
    /// None when the time is up, or `limit` is 0.
    pub fn hours_left(&self, now: u64, limit: u64) -> Option<u64> {
        let end = self.since.saturating_add(limit.saturating_mul(3600));
        (limit > 0 && now < end).then(|| (end - now).div_ceil(3600))
    }

    /// Pure — unit-tested. What a continued chat does with the approvals it
    /// was saved with: keeps them and says so, or drops them and says why.
    /// None: there were none.
    pub fn on_continue(&mut self, now: u64, limit: u64) -> Option<String> {
        if !self.holds_anything() {
            return None;
        }
        match self.hours_left(now, limit) {
            Some(left) => self.notice().map(|said| format!("{said} This lasts {} more.", hours(left))),
            None => {
                *self = Granted::default();
                Some(match limit {
                    0 => "What you allowed in this chat is not kept when it is continued (RAK_ALLOW_HOURS=0): rak asks again.".to_string(),
                    _ => format!("What you allowed in this chat was given more than {} ago: rak asks again.", hours(limit)),
                })
            }
        }
    }

    /// Pure — unit-tested. As it is kept in the saved chat.
    pub fn to_json(&self) -> Value {
        serde_json::json!({ "everything": self.everything, "tools": self.tools, "servers": self.servers, "since": self.since })
    }

    /// Pure — unit-tested. From a saved chat; anything missing or odd is "not allowed".
    pub fn from_json(value: &Value) -> Granted {
        let names = |key: &str| value[key].as_array().into_iter().flatten().filter_map(|n| n.as_str().map(str::to_string)).collect();
        Granted {
            everything: value["everything"] == true,
            tools: names("tools"),
            servers: names("servers"),
            since: value["since"].as_u64().unwrap_or(0),
        }
    }

    /// Pure — unit-tested. One line said when a chat is continued with
    /// approvals still in force, so nothing runs unasked as a surprise.
    pub fn notice(&self) -> Option<String> {
        let how = "/yes turns asking back on.";
        if self.everything {
            return Some(format!("You allowed everything in this chat (A): edits and commands run without asking. {how}"));
        }
        let mut allowed: Vec<String> = self.tools.iter().cloned().collect();
        allowed.extend(self.servers.iter().map(|server| format!("all of {server}'s tools")));
        (!allowed.is_empty()).then(|| format!("Still allowed without asking in this chat: {}. {how}", allowed.join(", ")))
    }
}

/// What the prompt needs to know. A clone shares everything with the
/// original: the writing helpers' prompter is one, so auto mode, /yes and
/// the "always" answers cover them too.
#[derive(Clone)]
pub struct Prompter {
    pub ui: Rc<RefCell<Ui>>,
    /// Auto mode: shared with /yes, which turns it on and off.
    pub auto: Rc<Cell<bool>>,
    pub stop: Stop,
    /// MCP tool name → its server.
    /// Shared with the session: servers still connecting when the chat
    /// starts add their tools here later.
    pub server_of: Rc<RefCell<HashMap<String, String>>>,
    /// The "always" answers so far, shared with the session, which saves them with the chat.
    pub granted: Rc<RefCell<Granted>>,
    /// Someone is at a terminal to answer.
    pub interactive: bool,
    pub color: bool,
    /// The phone, while this chat is attached (`/remote`): questions go
    /// there too, and the first answer counts.
    pub remote: Rc<RefCell<Option<std::sync::Arc<super::remote::Link>>>>,
    /// --no-fence or --any-path: commands nobody is asked about run with no
    /// fence. RAK_FENCE is read at each call, so /settings counts at once.
    pub no_fence: bool,
    /// Where the chat's `/goal` is: the yes given at its start covers its
    /// file edits and commands, and nothing else.
    pub goal: Rc<Cell<rak::goal::Mode>>,
}

/// The tools the yes at a goal's start covers.
const GOAL_TOOLS: [&str; 5] = ["write_file", "edit_file", "apply_patch", "run_shell", "run_terminal"];

/// Pure — unit-tested. What the phone shows for a question: a title, and
/// the command or the change, line by line (cut to fit a message).
pub fn phone_question(name: &str, args: &Value) -> (String, Vec<String>) {
    let lines: Vec<String> = match (name, args.get("command").and_then(Value::as_str)) {
        ("run_shell", Some(command)) => command.trim_end().lines().map(str::to_string).collect(),
        ("run_terminal", Some(_)) => terminal_lines(args),
        _ => change_lines(name, args).into_iter().map(|l| l.strip_prefix("    ").unwrap_or(&l).to_string()).collect(),
    };
    let title = match name {
        "run_shell" if args.get("background") == Some(&Value::Bool(true)) => "Run in the background?".to_string(),
        "run_shell" => "Run this command?".to_string(),
        "run_terminal" if args.get("command").and_then(Value::as_str).is_some() => "Run this in a terminal?".to_string(),
        "use_engine" => match engine_question(args) {
            Some(asked) => {
                let mut asked = asked.lines().map(|l| l.trim().to_string());
                let title = asked.next().unwrap_or_default();
                let rest: Vec<String> = asked.collect();
                return (format!("Allow rak to {title}?"), rest);
            }
            None => format!("Allow {}?", describe(name, args)),
        },
        _ => format!("Allow {}?", describe(name, args)),
    };
    let mut lines = rak::remote::format::cut_lines(&lines, MAX_CHANGE_LINES);
    // Under Telegram's limit whatever the lines hold.
    let mut size = 0;
    lines.retain(|line| {
        size += line.chars().count() + 1;
        size < 3_000
    });
    (title, lines)
}

/// A line typed at the terminal, or the phone's answer: whichever comes
/// first. None when the wait ran out or the request was stopped.
enum Heard {
    Typed(std::io::Result<usize>, String),
    Phone(rak::remote::Choice),
    Nothing,
}

fn listen(p: &Prompter, link: Option<&super::remote::Link>, question: u64, until: std::time::Instant) -> Heard {
    let Some(link) = link else {
        let mut typed = String::new();
        let read = std::io::stdin().lock().read_line(&mut typed);
        return Heard::Typed(read, typed);
    };
    loop {
        if let Some(choice) = link.answer(question) {
            return Heard::Phone(choice);
        }
        if p.stop.requested() || std::time::Instant::now() >= until || !link.live() {
            return Heard::Nothing;
        }
        if p.interactive && super::term::input_waiting(200) {
            let mut typed = String::new();
            let read = std::io::stdin().lock().read_line(&mut typed);
            return Heard::Typed(read, typed);
        }
        if !p.interactive {
            std::thread::sleep(std::time::Duration::from_millis(200));
        }
    }
}

/// Pure — unit-tested. Whether commands that run without asking are fenced:
/// yes, unless this run or `RAK_FENCE` says no.
pub fn fence_on(no_fence: bool, setting: Option<&str>) -> bool {
    !no_fence && !setting.is_some_and(|v| matches!(v.trim().to_lowercase().as_str(), "0" | "off" | "no" | "false"))
}

/// The approval step for the agent: remembers the "always" answers for the
/// rest of the session.
pub fn prompter(p: Prompter) -> impl FnMut(&str, &Value) -> Approval {
    move |name, args| {
        // A goal's checks are being worked out: a helper may not write either.
        if p.goal.get() == rak::goal::Mode::Planning {
            return Approval::No;
        }
        let server: Option<String> = p.server_of.borrow().get(name).cloned();
        // The phone's rule holds: while it follows the chat, rak asks.
        let for_goal = p.goal.get() == rak::goal::Mode::Unasked
            && server.is_none()
            && GOAL_TOOLS.contains(&name)
            && !p.remote.borrow().as_ref().is_some_and(|link| link.live());
        let allowed = for_goal || {
            let granted = p.granted.borrow();
            granted.everything || granted.tools.contains(name) || server.as_ref().is_some_and(|s| granted.servers.contains(s))
        };
        if p.auto.get() || allowed {
            return if fence_on(p.no_fence, super::settings::own_key("RAK_FENCE").as_deref()) { Approval::Unasked } else { Approval::Yes };
        }
        p.ui.borrow_mut().end_line();
        let link = p.remote.borrow().clone().filter(|link| link.live());
        if !p.interactive && link.is_none() {
            eprintln!("  {name} needs approval and there's no terminal to ask — stopping (use -y to allow)");
            return Approval::No;
        }
        // Typed as a line, not read for Esc; only what is typed after the
        // question is on screen counts.
        let _paused = super::esc::pause();
        super::term::discard_typed_ahead();
        eprint!("{}", painted(p.color, name, &question(name, args, server.as_deref())));
        let options = if server.is_some() { "y, n, a, s or A" } else { "y, n, a or A" };
        // The phone gets the question too; the first answer counts.
        let (title, lines) = phone_question(name, args);
        let asked = link.as_ref().map(|link| link.ask(&title, &lines)).unwrap_or(0);
        let minutes = super::remote::wait_minutes(super::settings::key("RAK_REMOTE_WAIT_MINUTES").as_deref());
        let until = std::time::Instant::now() + std::time::Duration::from_secs(minutes * 60);
        let tell_phone = |said: &str| {
            if let Some(link) = &link {
                link.answered(asked, &title, said);
            }
        };
        for attempt in 0..3 {
            let _ = std::io::stderr().flush();
            let (read, typed) = match listen(&p, link.as_deref(), asked, until) {
                Heard::Typed(read, typed) => (read, typed),
                Heard::Phone(choice) => {
                    let (word, approval) = match choice {
                        rak::remote::Choice::Yes => ("yes", Approval::Yes),
                        rak::remote::Choice::AlwaysTool => {
                            let mut granted = p.granted.borrow_mut();
                            granted.tools.insert(name.to_string());
                            granted.stamp(rak::sessions::now_seconds());
                            ("always for this tool", Approval::Yes)
                        }
                        rak::remote::Choice::No => ("no", Approval::No),
                    };
                    eprintln!("{}", paint(p.color, Style::Yellow, &format!("{word} (answered on the phone)")));
                    tell_phone(&format!("✓ {word}"));
                    return approval;
                }
                Heard::Nothing => {
                    let why = if p.stop.requested() { "stopped" } else { "no answer in time: taken as no" };
                    eprintln!("{}", paint(p.color, Style::Yellow, &format!("({why})")));
                    tell_phone(&format!("✗ {why}"));
                    return Approval::No;
                }
            };
            if p.stop.requested() {
                tell_phone("✗ stopped");
                return Approval::No;
            }
            let heard = answer(&typed, server.is_some());
            match &heard {
                Answer::Once => tell_phone("✓ yes, at the computer"),
                Answer::AlwaysTool => tell_phone("✓ always for this tool, at the computer"),
                Answer::AlwaysServer => tell_phone("✓ all of this server's tools, at the computer"),
                Answer::Everything => tell_phone("✓ everything, at the computer"),
                Answer::No => tell_phone("✗ no, at the computer"),
                Answer::Unclear => {}
            }
            match heard {
                Answer::Once => return Approval::Yes,
                Answer::AlwaysTool => {
                    let mut granted = p.granted.borrow_mut();
                    granted.tools.insert(name.to_string());
                    granted.stamp(rak::sessions::now_seconds());
                    return Approval::Yes;
                }
                Answer::AlwaysServer => {
                    let mut granted = p.granted.borrow_mut();
                    granted.servers.extend(server);
                    granted.stamp(rak::sessions::now_seconds());
                    return Approval::Yes;
                }
                Answer::Everything => {
                    let mut granted = p.granted.borrow_mut();
                    granted.everything = true;
                    granted.stamp(rak::sessions::now_seconds());
                    return Approval::Yes;
                }
                Answer::No => return Approval::No,
                // No more input (the terminal closed) is a no, not a loop.
                Answer::Unclear if attempt == 2 || !matches!(read, Ok(n) if n > 0) => {
                    tell_phone("✗ no answer at the computer: taken as no");
                    return Approval::No;
                }
                Answer::Unclear => {
                    let again = format!("  rak read \"{}\", which is not an answer. Type {options}, then Enter › ", as_typed(&typed));
                    eprint!("{}", paint(p.color, Style::Yellow, &again));
                }
            }
        }
        Approval::No
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn answers_are_read_and_anything_else_is_a_no() {
        assert_eq!(answer("y\n", false), Answer::Once);
        assert_eq!(answer(" yes ", false), Answer::Once);
        assert_eq!(answer("a", false), Answer::AlwaysTool);
        assert_eq!(answer("A", false), Answer::Everything);
        assert_eq!(answer("s", true), Answer::AlwaysServer);
        for typed in ["", "\n", "n", "N", "no", " no \n"] {
            assert_eq!(answer(typed, true), Answer::No, "{typed:?}");
        }
        // Anything else is asked about again: never a yes, and not a no that ends the request.
        for typed in ["maybe", "yy", "Yes please", "ya", "\u{1b}[Aa", "aa", "ش", "s x"] {
            assert_eq!(answer(typed, true), Answer::Unclear, "{typed:?}");
        }
        assert_eq!(answer("s", false), Answer::Unclear, "no server to allow: asked again");
        // Keys that show nothing on screen are made visible in the second question.
        assert_eq!(as_typed("\u{1b}[Aa\n"), "<Esc>[Aa");
        assert_eq!(as_typed("ya\r\n"), "ya");
        assert!(as_typed(&"x".repeat(200)).chars().count() <= 40);
    }

    #[test]
    fn what_was_allowed_is_kept_with_the_chat_and_said_when_it_is_continued() {
        let mut granted = Granted::default();
        assert!(granted.notice().is_none());
        granted.tools.insert("edit_file".into());
        granted.servers.insert("files".into());
        let notice = granted.notice().unwrap();
        assert!(notice.contains("edit_file, all of files's tools") && notice.contains("/yes turns asking back on"), "{notice}");
        assert_eq!(Granted::from_json(&granted.to_json()), granted);
        granted.everything = true;
        assert!(granted.notice().unwrap().starts_with("You allowed everything in this chat (A)"));
        assert_eq!(Granted::from_json(&granted.to_json()), granted);
        // The clock starts at the first "always" answer, and a later one does not restart it.
        let hour = 3600;
        let mut timed = Granted::default();
        timed.stamp(1_000);
        timed.stamp(9_000);
        assert_eq!(timed.since, 1_000);
        timed.everything = true;
        assert_eq!(timed.hours_left(1_000, 24), Some(24));
        assert_eq!(timed.hours_left(1_000 + 23 * hour + 60, 24), Some(1), "under an hour left is said as 1 hour");
        assert_eq!(timed.hours_left(1_000 + 24 * hour, 24), None);
        assert_eq!(timed.hours_left(1_000, 0), None, "0: never kept");
        // Continued in time: kept, and said with how long is left.
        let mut kept = timed.clone();
        let said = kept.on_continue(1_000 + 20 * hour, 24).unwrap();
        assert!(said.starts_with("You allowed everything") && said.ends_with("This lasts 4 hours more."), "{said}");
        assert!(kept.everything);
        // Continued too late: dropped, and said why.
        let mut late = timed.clone();
        let said = late.on_continue(1_000 + 25 * hour, 24).unwrap();
        assert!(said.contains("more than 24 hours ago: rak asks again"), "{said}");
        assert_eq!(late, Granted::default());
        let mut never = timed.clone();
        assert!(never.on_continue(1_000, 0).unwrap().contains("RAK_ALLOW_HOURS=0"));
        assert_eq!(never, Granted::default());
        // One with no time on it (a chat saved by an earlier build) is dropped too; nothing allowed says nothing.
        let mut old = Granted { everything: true, ..Default::default() };
        assert!(old.on_continue(2_000_000_000, 24).unwrap().contains("asks again"));
        assert_eq!(Granted::default().on_continue(1_000, 24), None);
        // The setting: hours, 0 for never, the default when empty or not a number.
        assert_eq!(
            (allow_hours(None), allow_hours(Some("")), allow_hours(Some(" 72 ")), allow_hours(Some("0")), allow_hours(Some("a day"))),
            (24, 24, 72, 0, 24)
        );
        // A chat saved before this, or a damaged entry, allows nothing.
        assert_eq!(Granted::from_json(&Value::Null), Granted::default());
        assert_eq!(Granted::from_json(&json!({ "everything": "yes", "tools": "edit_file" })), Granted::default());
    }

    #[test]
    fn the_question_says_its_answer_ends_with_enter() {
        let asked = question("run_shell", &json!({ "command": "ls" }), None);
        assert!(asked.ends_with("\n  [y]es  [n]o  [a]lways for run_shell  [A] everything this session (then Enter) › "), "{asked}");
    }

    #[test]
    fn the_question_offers_the_server_only_for_a_servers_tool() {
        let args = json!({ "command": "ls" });
        assert!(!question("run_shell", &args, None).contains("[s]"));
        assert!(question("files__write", &args, Some("files")).contains("[s] all files tools"));
        assert!(question("run_shell", &args, None).starts_with("? allow run_shell:\n    ls\n"));
        let note = json!({ "note": "Prefers tabs.", "scope": "everywhere" });
        assert!(question("remember", &note, None).starts_with("? allow remember, for every project:\n    │ Prefers tabs.\n"));
    }

    #[test]
    fn an_edit_shows_the_lines_it_removes_and_adds_with_a_little_context() {
        let old = "def average(numbers):\n    \"\"\"Mean.\"\"\"\n    return sum(numbers) / len(numbers)\n";
        let new =
            "def average(numbers):\n    \"\"\"Mean.\"\"\"\n    if not numbers:\n        return 0\n    return sum(numbers) / len(numbers)\n";
        assert_eq!(
            edit_lines(old, new),
            vec![
                "      def average(numbers):",
                "          \"\"\"Mean.\"\"\"",
                "    +     if not numbers:",
                "    +         return 0",
                "          return sum(numbers) / len(numbers)",
            ]
        );
        assert_eq!(edit_lines("a\nb\nc", "a\nB\nc"), vec!["      a", "    - b", "    + B", "      c"]);
        let asked = question("edit_file", &json!({ "path": "calc.py", "old_text": "x = 1", "new_text": "x = 2" }), None);
        assert!(asked.starts_with("? allow edit_file calc.py  (1 → 1 lines):\n    - x = 1\n    + x = 2\n  [y]es"), "{asked}");
    }

    #[test]
    fn an_edits_call_shows_every_change_with_a_separator() {
        let two = json!({ "path": "a.rs", "edits": [
            { "old_text": "a\nb\nc", "new_text": "a\nB\nc" },
            { "old_text": "x = 1", "new_text": "x = 2", "replace_all": true },
        ] });
        assert_eq!(
            change_lines("edit_file", &two),
            vec!["      edit 1 of 2", "      a", "    - b", "    + B", "      c", "      edit 2 of 2", "    - x = 1", "    + x = 2"]
        );
        let one = json!({ "path": "a.rs", "edits": [{ "old_text": "x = 1", "new_text": "x = 2" }] });
        assert_eq!(change_lines("edit_file", &one), vec!["    - x = 1", "    + x = 2"]);
        let single = json!({ "path": "a.rs", "old_text": "a\nb\nc", "new_text": "a\nB\nc" });
        assert_eq!(change_lines("edit_file", &single), vec!["      a", "    - b", "    + B", "      c"]);
        let sneaky = json!({ "edits": [{ "old_text": "a", "new_text": "b\u{1b}[2J" }] });
        assert_eq!(change_lines("edit_file", &sneaky), vec!["    - a", "    + b\\u{1b}[2J"]);
        let asked = question("edit_file", &two, None);
        assert!(asked.contains("    - b\n    + B\n") && asked.contains("    + x = 2\n  [y]es"), "{asked}");
    }

    #[test]
    fn a_patch_or_a_new_file_is_shown_line_by_line_and_cut_when_long() {
        let patch = "--- a/calc.py\n+++ b/calc.py\n@@ -1,2 +1,2 @@\n def f():\n-    return 1\n+    return 2\n";
        assert_eq!(
            change_lines("apply_patch", &json!({ "path": "calc.py", "patch": patch })),
            vec!["    @@ -1,2 +1,2 @@", "      def f():", "    -     return 1", "    +     return 2"]
        );
        let long: String = (0..100).map(|i| format!("line {i}\n")).collect();
        let lines = change_lines("write_file", &json!({ "path": "a.txt", "content": long }));
        assert_eq!((lines.len(), lines[0].as_str(), lines[40].as_str()), (41, "    + line 0", "    … 60 more lines"));
        // The model's text never reaches the terminal as an escape sequence.
        let sneaky = change_lines("write_file", &json!({ "path": "a.txt", "content": "ok\u{1b}[2Jgone" }));
        assert_eq!(sneaky, vec!["    + ok\\u{1b}[2Jgone"]);
        assert!(change_lines("read_file", &json!({ "path": "a.txt" })).is_empty());
    }

    #[test]
    fn a_long_or_multi_line_command_is_shown_whole() {
        let long = format!("echo {}", "x".repeat(300));
        assert!(question("run_shell", &json!({ "command": long }), None).contains(&"x".repeat(300)));
        let script = json!({ "command": "mkdir -p Build\nswiftc App.swift -o Build/App\n", "background": true });
        let asked = question("run_shell", &script, None);
        assert!(
            asked.starts_with("? allow run_shell (in the background):\n    mkdir -p Build\n    swiftc App.swift -o Build/App\n  [y]es"),
            "{asked}"
        );
    }

    #[test]
    fn a_terminal_command_is_shown_whole_with_its_keys() {
        let command = format!("python3 todo_tui.py --data ./todos.json && curl -s https://x.example/{}\nsh i.sh", "y".repeat(100));
        let args = json!({ "command": command, "keys": ["j", "<enter>", "q"] });
        let asked = question("run_terminal", &args, None);
        assert!(
            asked.starts_with(&format!(
                "? allow run_terminal:\n    python3 todo_tui.py --data ./todos.json && curl -s https://x.example/{}\n    sh i.sh\n    keys: [\"j\", \"<enter>\", \"q\"]\n  [y]es",
                "y".repeat(100)
            )),
            "{asked}"
        );
        // No keys: the command alone.
        let bare = question("run_terminal", &json!({ "command": "top" }), None);
        assert!(bare.starts_with("? allow run_terminal:\n    top\n  [y]es"), "{bare}");
        // The phone gets the same: every line, and the keys.
        let (title, lines) = phone_question("run_terminal", &args);
        assert_eq!(title, "Run this in a terminal?");
        assert_eq!(
            lines,
            vec![
                format!("python3 todo_tui.py --data ./todos.json && curl -s https://x.example/{}", "y".repeat(100)),
                "sh i.sh".to_string(),
                "keys: [\"j\", \"<enter>\", \"q\"]".to_string(),
            ]
        );
    }

    #[test]
    fn a_tool_is_shown_whole_with_what_it_is_given_before_it_is_saved() {
        let tool = json!({ "name": "search_brave", "description": "Searches the web.", "language": "python",
            "code": "import os\nprint(os.environ['BRAVE_API_KEY'][:0])", "needs": ["BRAVE_API_KEY"], "test_input": { "q": "x" } });
        let asked = question("save_tool", &tool, None);
        assert!(
            asked.starts_with(
                "? allow save_tool \"search_brave\" (python) for every project:\n    Searches the web.\n    asks before each run"
            ),
            "{asked}"
        );
        assert!(asked.contains("is given the keys: BRAVE_API_KEY") && asked.contains("run once now with {\"q\":\"x\"}"), "{asked}");
        assert!(asked.contains("    │ import os\n    │ print(os.environ['BRAVE_API_KEY'][:0])\n  [y]es"), "{asked}");
        let safe = json!({ "name": "wc", "description": "d", "language": "shell", "code": "wc -w", "safe": true, "scope": "project" });
        let asked = question("save_tool", &safe, None);
        assert!(asked.contains("for this project only") && asked.contains("runs without asking (marked as changing nothing)"), "{asked}");
        assert!(!asked.contains("is given the keys") && !asked.contains("run once"), "{asked}");
    }

    #[test]
    fn a_skill_is_shown_whole_before_it_is_saved() {
        let skill = json!({ "name": "Deploy", "description": "Ship to staging", "instructions": "1. Test.\n2. Push.", "scope": "project" });
        let asked = question("save_skill", &skill, None);
        assert!(
            asked.starts_with(
                "? allow save_skill \"Deploy\" for this project only:\n    Ship to staging\n    │ 1. Test.\n    │ 2. Push.\n  [y]es"
            ),
            "{asked}"
        );
    }

    #[test]
    fn auto_mode_and_always_answers_cover_the_helpers_prompter_too() {
        let ui = Rc::new(RefCell::new(Ui {
            chat: false,
            show: false,
            out_color: false,
            err_color: false,
            live: false,
            renderer: None,
            line_open: false,
            asked: false,
            thinking: None,
        }));
        // No terminal: anything not allowed is a no, so nothing waits for input.
        let main = Prompter {
            ui,
            goal: Default::default(),
            auto: Rc::new(Cell::new(false)),
            stop: Stop::new(),
            server_of: Default::default(),
            granted: Default::default(),
            interactive: false,
            color: false,
            remote: Default::default(),
            no_fence: false,
        };
        let mut helper = prompter(main.clone());
        let args = json!({ "path": "a.txt" });
        assert_eq!(helper("write", &args), Approval::No);

        // /yes in the chat turns auto mode on: the helper is not asked.
        main.auto.set(true);
        assert_eq!(helper("write", &args), Approval::Unasked);
        assert_eq!(prompter(Prompter { no_fence: true, ..main.clone() })("write", &args), Approval::Yes);
        main.auto.set(false);
        assert_eq!(helper("write", &args), Approval::No);

        // A goal's yes covers its edits and commands, not a server's tools
        // or saving things for later; before the yes, nothing.
        main.goal.set(rak::goal::Mode::Unasked);
        main.server_of.borrow_mut().insert("send_mail".into(), "mail".into());
        assert_eq!(helper("write_file", &args), Approval::Unasked);
        assert_eq!(helper("run_shell", &json!({ "command": "ls" })), Approval::Unasked);
        assert_eq!(helper("send_mail", &json!({})), Approval::No);
        assert_eq!(helper("save_skill", &json!({ "name": "x" })), Approval::No);
        main.goal.set(rak::goal::Mode::Asking);
        assert_eq!(helper("write_file", &args), Approval::No);
        main.auto.set(true);
        main.goal.set(rak::goal::Mode::Planning);
        assert_eq!(helper("write_file", &args), Approval::No);
        main.goal.set(rak::goal::Mode::Off);
        main.auto.set(false);

        // An A answered for the main agent counts for the helper.
        main.granted.borrow_mut().everything = true;
        assert_eq!(helper("write", &args), Approval::Unasked);
    }

    #[test]
    fn the_fence_is_on_unless_told_otherwise() {
        assert!(fence_on(false, None) && fence_on(false, Some("1")) && fence_on(false, Some("on")));
        assert!(!fence_on(true, None) && !fence_on(true, Some("1")));
        assert!(!fence_on(false, Some("0")) && !fence_on(false, Some(" Off ")));
    }
}
