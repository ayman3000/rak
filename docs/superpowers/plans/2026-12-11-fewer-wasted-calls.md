# Fewer Wasted Calls Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** rak does the same work in fewer model calls: task-list progress is marked in the model's text instead of with tool calls, several edits to one file go in one call, named files are read without a separate listing step, and the prompt says which Python exists.

**Architecture:** `todo.rs` learns to read `[done: n]` markers and number its steps. The agent gets a hook that sees every reply's text; the CLI wires it to the task list. `edit_file` accepts an `edits` list applied all-or-nothing. Two prompt lines change, and one is added when only one Python is installed. Then three benchmark runs (small tasks, a real-project bug, a second model) decide what stays.

**Tech Stack:** Rust (`serde_json`), Python 3 for benchmark scripts, Pi 1.9.0 (installed at `/private/tmp/claude-501/-Users-aymanmoustafa-projects-my-repos-packages-swift-rak/e8eb7226-9d28-4eb1-a808-5ee46a013783/scratchpad/pi/node_modules/.bin/pi`).

**Spec:** `docs/superpowers/specs/2026-12-11-fewer-wasted-calls-design.md`

## Global Constraints

- Markers: `[done: 2]` or `[done: 1, 3]`, case and spaces don't matter. Only the model's own reply text is read, never tool output. Only numbers that are steps count.
- The task list stays only for work with several steps; its description keeps "Skip it for small tasks."
- A model that calls `todo` for progress keeps working exactly as today.
- `edit_file` with `edits` applies all or nothing; the single `old_text`/`new_text` form is unchanged.
- The Python line is added only when exactly one of `python3` / `python` is on the PATH.
- Nothing rak can do today is taken away.
- No new dependencies.
- `cargo test` and `cargo clippy --all-targets -- -D warnings` pass after every task.
- Commit messages end with a blank line, then `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.
- Docs and user-facing text: plain words, short sentences, no marketing.

## File Structure

- `src/tools/todo.rs`: numbered steps, `done_markers`, `TodoList::mark_from_text`, new end-check wording and description.
- `src/agent.rs`: `ReplyTextHook` and its call sites; prompt lines.
- `src/cli/session.rs`: wires the hook to the task list; the Python line.
- `src/tools/fs.rs`: `edit_file`'s `edits`.
- `bench/real_bug/` (new): the real-project task, its hidden test, `run.py`.
- `bench/against_pi.py` (new): small-task runs, rak variants against Pi.
- `docs/tools.md`, `docs/benchmarks.md`.

---

### Task 1: Read `[done: n]` markers into the task list

**Files:**
- Modify: `src/tools/todo.rs` (whole file is 173 lines)

**Interfaces:**
- Produces: `pub fn done_markers(text: &str) -> Vec<usize>`; `impl TodoList { pub fn mark_from_text(&self, text: &str) -> Marked }`; `pub struct Marked { pub ticked: Vec<String>, pub note: Option<String> }`. `render` now numbers steps: `Task list (1/3 done):\n1. [x] Read the code\n2. [>] Fix the bug\n3. [ ] Run the tests`.

- [ ] **Step 1: Write the failing tests**

Add to `mod tests` in `src/tools/todo.rs`:

```rust
    #[test]
    fn markers_are_read_in_any_case_and_spacing() {
        assert_eq!(done_markers("ok [done: 2] then"), [2]);
        assert_eq!(done_markers("[DONE:1, 3] and [Done : 4]"), [1, 3, 4]);
        assert_eq!(done_markers("[done:2,2]"), [2], "each number once");
        assert!(done_markers("done: 2, [don: 3], [done: x], [done:]").is_empty());
    }

    #[test]
    fn markers_tick_steps_and_unknown_numbers_are_said_once() {
        let list = TodoList::default();
        let tool = Todo(list.clone());
        tool.run(&json!({ "steps": [
            { "text": "Parse the codes", "status": "in_progress" },
            { "text": "Merge cart lines", "status": "pending" },
            { "text": "Run the tests", "status": "pending" }
        ] }));
        let marked = list.mark_from_text("Codes parse now. [done: 1] [done: 7]");
        assert_eq!(marked.ticked, ["Parse the codes"]);
        assert!(marked.note.as_deref().unwrap().contains("1 to 3"), "{:?}", marked.note);
        assert_eq!(list.steps()[0].status, "done");
        let again = list.mark_from_text("[done: 9]");
        assert!(again.ticked.is_empty() && again.note.is_none(), "the numbers are said once per request");
        assert!(list.mark_from_text("[done: 1]").ticked.is_empty(), "a step already done isn't ticked again");
        // A new request may say it again.
        list.begin_request();
        assert!(list.mark_from_text("[done: 9]").note.is_some());
    }

    #[test]
    fn markers_without_a_list_do_nothing() {
        let list = TodoList::default();
        let marked = list.mark_from_text("[done: 1]");
        assert!(marked.ticked.is_empty() && marked.note.is_none());
    }

    #[test]
    fn steps_marked_in_the_answer_satisfy_the_end_check() {
        let list = TodoList::default();
        let tool = Todo(list.clone());
        tool.run(&json!({ "steps": [{ "text": "A", "status": "pending" }, { "text": "B", "status": "pending" }] }));
        list.mark_from_text("All done. [done: 1, 2]");
        assert!(list.open_note().is_none());
    }
```

In the existing test `the_list_is_kept_shown_and_checked_once_per_request`, change the two expected renders to the numbered form:

```rust
        assert_eq!(shown.text, "Task list (1/3 done):\n1. [x] Read the code\n2. [>] Fix the bug\n3. [ ] Run the tests");
```
```rust
        assert_eq!(other.text, "Task list (0/2 done):\n1. [ ] Explore\n2. [ ] Write tests");
```

and replace its open-note check with one that also checks the new wording:

```rust
        let note = list.open_note().unwrap();
        assert!(note.contains("2. Fix the bug\n3. Run the tests") && !note.contains("Read the code"), "{note}");
        assert!(note.contains("[done: n]"), "{note}");
```

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --lib tools::todo`
Expected: compile errors: `cannot find function done_markers`, no method `mark_from_text`.

- [ ] **Step 3: Implement**

In `src/tools/todo.rs`:

Add a field to `State`:

```rust
    /// The model was told this request which step numbers exist.
    told_numbers: bool,
```

Replace `begin_request` with:

```rust
    /// A new request starts: the finish check only looks at a list it updates.
    pub fn begin_request(&self) {
        let mut state = self.0.lock().unwrap();
        state.touched = false;
        state.told_numbers = false;
    }
```

Add, in `impl TodoList`:

```rust
    /// Ticks the steps a reply's text marks with `[done: n]`. Only the
    /// model's own text comes here, never tool output. A number that isn't a
    /// step is ignored, and once per request the model is told which exist.
    pub fn mark_from_text(&self, text: &str) -> Marked {
        let numbers = done_markers(text);
        let mut state = self.0.lock().unwrap();
        if numbers.is_empty() || state.steps.is_empty() {
            return Marked::default();
        }
        let count = state.steps.len();
        let mut ticked = Vec::new();
        let mut unknown = false;
        for n in numbers {
            match state.steps.get_mut(n.wrapping_sub(1)) {
                Some(step) if n >= 1 => {
                    if step.status != "done" {
                        step.status = "done".to_string();
                        ticked.push(step.text.clone());
                    }
                }
                _ => unknown = true,
            }
        }
        if !ticked.is_empty() {
            state.touched = true;
        }
        let note = (unknown && !state.told_numbers).then(|| {
            state.told_numbers = true;
            format!("[task list] The steps are numbered 1 to {count}; other numbers in [done: n] were ignored.")
        });
        Marked { ticked, note }
    }
```

Add before `pub fn render`:

```rust
/// What a reply's markers did: the steps ticked, and a note for the model
/// when it named numbers that aren't steps (once per request).
#[derive(Debug, Default)]
pub struct Marked {
    pub ticked: Vec<String>,
    pub note: Option<String>,
}

/// Pure — unit-tested. The step numbers in `[done: 2]` / `[DONE: 1, 3]`
/// markers, in order, each once. Case and spaces don't matter.
pub fn done_markers(text: &str) -> Vec<usize> {
    let lower = text.to_lowercase();
    let mut out: Vec<usize> = Vec::new();
    let mut rest = lower.as_str();
    while let Some(at) = rest.find('[') {
        rest = &rest[at + 1..];
        let Some(end) = rest.find(']') else { break };
        let inside = &rest[..end];
        if let Some((word, numbers)) = inside.split_once(':') {
            if word.trim() == "done" {
                let parsed: Option<Vec<usize>> = numbers.split(',').map(|n| n.trim().parse().ok()).collect();
                for n in parsed.unwrap_or_default() {
                    if !out.contains(&n) {
                        out.push(n);
                    }
                }
            }
        }
        rest = &rest[end..];
    }
    out
}
```

In `render`, number the lines:

```rust
pub fn render(steps: &[Step]) -> String {
    let done = steps.iter().filter(|s| s.status == "done").count();
    let lines: Vec<String> = steps
        .iter()
        .enumerate()
        .map(|(i, s)| {
            let mark = match s.status.as_str() {
                "done" => "[x]",
                "in_progress" => "[>]",
                _ => "[ ]",
            };
            format!("{}. {mark} {}", i + 1, s.text)
        })
        .collect();
    format!("Task list ({done}/{} done):\n{}", steps.len(), lines.join("\n"))
}
```

In `open_note`, number the open steps and change the wording:

```rust
        let open: Vec<String> = state
            .steps
            .iter()
            .enumerate()
            .filter(|(_, s)| s.status != "done")
            .map(|(i, s)| format!("{}. {}", i + 1, s.text))
            .collect();
        (!open.is_empty()).then(|| {
            format!(
                "[task list] These steps are not marked done:\n{}\nFinish what is really left. For steps that are \
                 done, write [done: n] in your answer (no todo call needed). Say plainly which you are leaving and \
                 why. Then give your final summary.",
                open.join("\n")
            )
        })
```

Replace the tool's `description`:

```rust
    fn description(&self) -> &str {
        "Your plan, for work with three or more steps: 3-7 steps, each naming something the request asks for that \
         can be checked (\"output sorted newest first\", not \"write the code\"). Send it once, in the same reply as \
         your first reads. Mark progress by writing [done: n] (or [done: 1, 3]) in your reply text, next to your \
         tool calls or in your answer: no todo call needed. Call todo again only to change the plan. Skip it for \
         small tasks."
    }
```

At the end of `run`, make the result say how progress is marked:

```rust
        ToolResult::ok(format!("{shown}\nMark progress with [done: n] in your reply text; call todo again only to change the plan."))
```

Update the first test's expectation of `shown.text` accordingly: assert `shown.text.starts_with("Task list (1/3 done):\n1. [x] Read the code\n2. [>] Fix the bug\n3. [ ] Run the tests\n")` and that it contains `"[done: n]"`; and for `other.text`, `starts_with("Task list (0/2 done):\n1. [ ] Explore\n2. [ ] Write tests\n")`.

- [ ] **Step 4: Fix the chat's display of the list**

`src/cli/output.rs:252-256` prints the list's lines after the first. The tool's result now has a last line of advice for the model; don't show it to the person. Replace:

```rust
                    for line in text.lines().skip(1) {
```

with:

```rust
                    for line in text.lines().skip(1).filter(|l| !l.starts_with("Mark progress with")) {
```

- [ ] **Step 5: Run the tests and see them pass**

Run: `cargo test --lib tools::todo`, then `cargo test` and `cargo clippy --all-targets -- -D warnings`.
Expected: all pass, no warnings. A test elsewhere that matched the old un-numbered render or the old note wording should be updated to the new form; name it in the commit message.

- [ ] **Step 6: Commit**

```bash
git add src/tools/todo.rs src/cli/output.rs
git commit -m "Task list: numbered steps, progress marked with [done: n] in the model's text"
```

---

### Task 2: The agent passes every reply's text to the task list

**Files:**
- Modify: `src/agent.rs`: a new hook type and field (next to `finish_check`, line 233), its calls in `run` (final answer at line 724; tool-call replies at line 784), tests
- Modify: `src/cli/session.rs`: wire the hook (next to `agent.finish_check`, line 864)

**Interfaces:**
- Consumes: `TodoList::mark_from_text(&str) -> Marked` (Task 1).
- Produces: `pub type ReplyTextHook = Box<dyn FnMut(&str) -> (Vec<String>, Option<String>)>;` and `pub reply_text: Option<ReplyTextHook>` on `Agent` (returns the ticked step texts and an optional note for the model).

- [ ] **Step 1: Write the failing tests**

In `src/agent.rs` `mod tests`:

```rust
    #[test]
    fn a_replys_text_goes_to_the_hook_and_its_note_rides_on_the_steps_last_result() {
        let reply_with_marker = Reply {
            content: "Reading it. [done: 1]".into(),
            tool_calls: vec![ToolCall { id: "c0".into(), name: "list_dir".into(), arguments: json!({ "path": "." }).to_string() }],
            usage: Usage { input: 10, output: 2, ..Default::default() },
            native: None,
        };
        let mut s = setup("reply-text", vec![Ok(reply_with_marker), Ok(text("Done. [done: 2]"))], 10);
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let log = seen.clone();
        s.agent.reply_text = Some(Box::new(move |text: &str| {
            log.borrow_mut().push(text.to_string());
            (vec![format!("ticked from: {text}")], text.contains("[done: 1]").then(|| "NOTE FOR MODEL".to_string()))
        }));
        let notes = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let shown = notes.clone();
        s.agent.on_event(move |e| {
            if let Event::Note(n) = e {
                shown.borrow_mut().push(n.to_string());
            }
        });
        assert_eq!(s.agent.run("go").outcome, Outcome::Done);
        assert_eq!(*seen.borrow(), ["Reading it. [done: 1]", "Done. [done: 2]"], "both replies, the answer too");
        let sent = s.seen.borrow();
        let last_tool = sent[1].iter().rev().find(|m| m["role"] == "tool").unwrap();
        assert!(last_tool["content"].as_str().unwrap().ends_with("NOTE FOR MODEL"), "{last_tool}");
        assert!(notes.borrow().iter().any(|n| n.contains("marked done")), "{:?}", notes.borrow());
    }

    #[test]
    fn markers_in_the_final_answer_count_before_the_finish_check() {
        let mut s = setup("reply-text-final", vec![Ok(text("All done. [done: 1]"))], 10);
        let ticked = std::rc::Rc::new(std::cell::Cell::new(false));
        let t = ticked.clone();
        s.agent.reply_text = Some(Box::new(move |text: &str| {
            if text.contains("[done: 1]") {
                t.set(true);
            }
            (vec![], None)
        }));
        let order = ticked.clone();
        s.agent.finish_check = Some(Box::new(move |_| {
            assert!(order.get(), "the answer's markers were read before the check");
            None
        }));
        assert_eq!(s.agent.run("go").outcome, Outcome::Done);
    }
```

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --lib reply_text` and `cargo test --lib markers_in_the_final_answer`
Expected: compile error: no field `reply_text` on `Agent`.

- [ ] **Step 3: Implement**

In `src/agent.rs`, next to `pub type FinishCheck` (line 193):

```rust
/// Sees the text of every reply the model sends (never tool output): returns
/// what it ticked off, to show the person, and a note for the model, if any.
pub type ReplyTextHook = Box<dyn FnMut(&str) -> (Vec<String>, Option<String>)>;
```

Add a field next to `pub finish_check` in `pub struct Agent`:

```rust
    /// Sees each reply's text (the task list reads `[done: n]` markers here).
    pub reply_text: Option<ReplyTextHook>,
```

and `reply_text: None,` in `Agent::new`'s struct literal (next to `finish_check: None,`).

Add a method in `impl Agent` (near `check_cut`):

```rust
    /// Hands a reply's text to `reply_text`; shows what it ticked; returns its
    /// note for the model.
    fn read_reply_text(&mut self, text: &str) -> Option<String> {
        if text.trim().is_empty() {
            return None;
        }
        let (ticked, note) = self.reply_text.as_mut().map(|hook| hook(text))?;
        for step in ticked {
            let line = format!("marked done: {step}");
            (self.on_event)(&Event::Note(&line));
        }
        note
    }
```

In `run`, in the `if reply.tool_calls.is_empty() {` branch, as the first statement after the empty-reply retry block and before the repair check (`if !failed.is_empty() && repairs < MAX_REPAIRS ...`), add:

```rust
                // Markers in the answer count before the finish check reads the list.
                let _ = self.read_reply_text(&reply.content);
```

Find the exact place by reading the code between line 724 and line 745; it must come before `self.finish_check` is called.

For replies with tool calls: right after

```rust
            self.messages.push(assistant_message(&reply));
            if !reply.content.trim().is_empty() {
                (self.on_event)(&Event::Text(&reply.content));
            }
```

add:

```rust
            let text_note = self.read_reply_text(&reply.content);
```

and after the loop that pushes each tool result (the `for (index, call) in reply.tool_calls.iter().enumerate()` loop that ends with `self.messages.push(json!({ "role": "tool", "tool_call_id": call.id, "content": result.1 }));`), before the images are pushed, add:

```rust
            // A note about the reply's own text goes with the step's last
            // result: a message of its own between results breaks some servers.
            if let Some(note) = text_note {
                if let Some(last) = self.messages.iter_mut().rev().find(|m| m["role"] == "tool") {
                    let content = last["content"].as_str().unwrap_or("").to_string();
                    last["content"] = json!(format!("{content}\n\n{note}"));
                }
            }
```

In `src/cli/session.rs`, after `agent.finish_check = ...` (line 864-865), add:

```rust
    let marks = todo.clone();
    agent.reply_text = Some(Box::new(move |text: &str| {
        let marked = marks.mark_from_text(text);
        (marked.ticked, marked.note)
    }));
```

(`todo` is the `TodoList` made at line 741; check it is still in scope there, clone it earlier if it was moved.)

- [ ] **Step 4: Run the tests and see them pass**

Run: `cargo test --lib reply_text`, `cargo test --lib markers_in_the_final_answer`, then `cargo test` and `cargo clippy --all-targets -- -D warnings`.
Expected: all pass.

- [ ] **Step 5: Commit**

```bash
git add src/agent.rs src/cli/session.rs
git commit -m "The task list reads [done: n] from every reply's text, the final answer included"
```

---

### Task 3: Several edits to one file in one `edit_file` call

**Files:**
- Modify: `src/tools/fs.rs:164-237` (`EditFile`), tests in its `mod tests`

**Interfaces:**
- Produces: `edit_file` accepts `edits: [{old_text, new_text, replace_all?}]`; the single form is unchanged.

- [ ] **Step 1: Write the failing tests**

In `src/tools/fs.rs` `mod tests` (use the module's existing temp-dir/`Ctx` setup; look at an existing `EditFile` test there and copy its setup lines):

```rust
    #[test]
    fn several_edits_go_in_one_call_and_apply_in_order() {
        let dir = crate::tools::testing::temp_dir("edits-many");
        let ctx = Ctx::new(&dir, false);
        std::fs::write(dir.join("a.py"), "x = 1\ny = 2\nz = 3\n").unwrap();
        let tool = EditFile(ctx);
        let r = tool.run(&json!({ "path": "a.py", "edits": [
            { "old_text": "x = 1", "new_text": "x = 10" },
            { "old_text": "z = 3", "new_text": "z = 30" },
            { "old_text": "x = 10", "new_text": "x = 100" }
        ] }));
        assert!(r.ok, "{}", r.text);
        assert_eq!(std::fs::read_to_string(dir.join("a.py")).unwrap(), "x = 100\ny = 2\nz = 30\n");
        assert!(r.text.contains("3 edits"), "{}", r.text);
    }

    #[test]
    fn one_failed_edit_writes_nothing_and_says_which() {
        let dir = crate::tools::testing::temp_dir("edits-fail");
        let ctx = Ctx::new(&dir, false);
        std::fs::write(dir.join("a.py"), "x = 1\ny = 2\n").unwrap();
        let r = EditFile(ctx).run(&json!({ "path": "a.py", "edits": [
            { "old_text": "x = 1", "new_text": "x = 10" },
            { "old_text": "nope", "new_text": "never" }
        ] }));
        assert!(!r.ok);
        assert!(r.text.contains("edit 2 of 2") && r.text.contains("Nothing was changed"), "{}", r.text);
        assert_eq!(std::fs::read_to_string(dir.join("a.py")).unwrap(), "x = 1\ny = 2\n");
    }

    #[test]
    fn the_single_form_and_its_errors_are_unchanged() {
        let dir = crate::tools::testing::temp_dir("edits-single");
        let ctx = Ctx::new(&dir, false);
        std::fs::write(dir.join("a.py"), "x = 1\n").unwrap();
        let tool = EditFile(ctx);
        let r = tool.run(&json!({ "path": "a.py", "old_text": "x = 1", "new_text": "x = 2" }));
        assert!(r.ok && r.text == "Replaced 1 occurrence in a.py.", "{}", r.text);
        assert!(!tool.run(&json!({ "path": "a.py", "new_text": "y" })).ok);
        assert!(!tool.run(&json!({ "path": "a.py", "edits": [] })).ok, "an empty list is an error");
    }
```

If the module's tests need the file to have been read first (`Ctx` stale checks), follow what the existing `EditFile` tests do.

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --lib edits`
Expected: the first two fail (`edits` is ignored: "edit_file requires `old_text`").

- [ ] **Step 3: Implement**

Replace `EditFile`'s `description`, `parameters` and `run` with:

```rust
    fn description(&self) -> &'static str {
        "Edit an existing file by replacing exact text: `old_text` → `new_text`. Preferred for changes to an \
         existing file: no diff markers needed. `old_text` must occur exactly once — include a few surrounding \
         lines to make it unique — or set `replace_all`. For several changes to one file, send them together in \
         `edits` (applied in order, all or nothing) instead of one call each. Trailing whitespace is tolerated. If \
         it isn't found, the error shows the file's current lines near the closest match. Requires approval."
    }
    fn parameters(&self) -> Value {
        let change = json!({
            "type": "object",
            "properties": {
                "old_text": { "type": "string", "description": "The exact text to replace, copied from the file." },
                "new_text": { "type": "string", "description": "The replacement text." },
                "replace_all": { "type": "boolean", "description": "Replace every occurrence (default false: exactly one)." }
            },
            "required": ["old_text", "new_text"]
        });
        json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "File to edit (a leading ~ is expanded)." },
                "old_text": change["properties"]["old_text"],
                "new_text": change["properties"]["new_text"],
                "replace_all": change["properties"]["replace_all"],
                "edits": { "type": "array", "items": change, "description": "Several changes to this file, applied in order; instead of old_text/new_text." }
            },
            "required": ["path"]
        })
    }
    fn needs_approval(&self) -> bool {
        true
    }
    fn run(&self, args: &Value) -> ToolResult {
        let Some(raw) = str_arg(args, "path").filter(|s| !s.is_empty()) else {
            return ToolResult::err("edit_file requires a `path`.");
        };
        // The changes asked for: a list, or the single form.
        let changes: Vec<(String, String, bool)> = match args.get("edits").and_then(Value::as_array) {
            Some(list) => {
                if list.is_empty() {
                    return ToolResult::err("`edits` is empty: give each change's `old_text` and `new_text`.");
                }
                let mut out = Vec::new();
                for (i, item) in list.iter().enumerate() {
                    let Some(old) = str_arg(item, "old_text").filter(|s| !s.is_empty()) else {
                        return ToolResult::err(format!("edit {} of {}: `old_text` is missing. Nothing was changed.", i + 1, list.len()));
                    };
                    let Some(new) = str_arg(item, "new_text") else {
                        return ToolResult::err(format!("edit {} of {}: `new_text` is missing. Nothing was changed.", i + 1, list.len()));
                    };
                    out.push((old.to_string(), new.to_string(), bool_arg(item, "replace_all").unwrap_or(false)));
                }
                out
            }
            None => {
                let Some(old) = str_arg(args, "old_text").filter(|s| !s.is_empty()) else {
                    return ToolResult::err("edit_file requires `old_text` (the exact text to replace), or `edits`.");
                };
                let Some(new) = str_arg(args, "new_text") else {
                    return ToolResult::err("edit_file requires `new_text`.");
                };
                vec![(old.to_string(), new.to_string(), bool_arg(args, "replace_all").unwrap_or(false))]
            }
        };
        let path = self.0.resolve(raw);
        if let Some(reason) = self.0.write_block_reason(&path) {
            return ToolResult::err(format!("Refusing to edit {raw}: {reason}."));
        }
        let source = match read_text(&path, raw, " to edit") {
            Ok(t) => t,
            Err(e) if e.text.starts_with("Cannot read") => {
                return ToolResult::err(format!("{}. Use write_file to create a new file.", e.text))
            }
            Err(e) => return e,
        };
        let many = changes.len() > 1;
        let mut edited = source;
        let mut replaced = 0;
        for (i, (old, new, all)) in changes.iter().enumerate() {
            let which = if many { format!("edit {} of {}: ", i + 1, changes.len()) } else { String::new() };
            match replace_once_or_all(&edited, old, new, *all, raw) {
                Ok((text, count)) => {
                    edited = text;
                    replaced += count;
                }
                Err(why) => return ToolResult::err(format!("{which}{why}")),
            }
        }
        if let Some(rejection) = verify::check(&path, &edited) {
            return ToolResult::err(rejection.message(raw));
        }
        self.0.about_to_write(&path);
        if let Err(e) = std::fs::write(&path, edited) {
            return ToolResult::err(format!("Write failed: {e}"));
        }
        self.0.wrote(&path);
        if many {
            ToolResult::ok(format!("Applied {} edits ({replaced} replacements) in {raw}.", changes.len()))
        } else {
            ToolResult::ok(format!("Replaced {replaced} occurrence{} in {raw}.", if replaced == 1 { "" } else { "s" }))
        }
    }
```

Add after `impl Tool for EditFile`:

```rust
/// One change to `source`: the edited text and how many places changed, or
/// why not (nothing is written by the caller then).
fn replace_once_or_all(source: &str, old: &str, new: &str, all: bool, raw: &str) -> Result<(String, usize), String> {
    let too_many = |count: usize| {
        format!(
            "`old_text` occurs {count} times in {raw}. Include more surrounding lines to make it unique, \
             or set replace_all to change every occurrence. Nothing was changed."
        )
    };
    let exact = source.matches(old).count();
    if exact > 0 {
        if exact > 1 && !all {
            return Err(too_many(exact));
        }
        return Ok((if all { source.replace(old, new) } else { source.replacen(old, new, 1) }, exact));
    }
    match replace_ignoring_trailing_whitespace(old, new, source, all) {
        Some((_, n)) if n > 1 && !all => Err(too_many(n)),
        Some(done) => Ok(done),
        None => Err(format!("`old_text` was not found in {raw}. Nothing was changed. {}", nearby(old, source))),
    }
}
```

`src/cli/output.rs` describes an `edit_file` call for the person; if it reads `old_text` only, make it say `edit_file {path}  (N edits)` when `edits` is present. Read the `"edit_file"` arm in `describe` and extend it in the same style.

- [ ] **Step 4: Run the tests and see them pass**

Run: `cargo test --lib edits`, `cargo test --lib edit_file`, then `cargo test` and `cargo clippy --all-targets -- -D warnings`.
Expected: all pass. Existing `edit_file` tests must pass unchanged, except one asserting the old "requires `old_text`" text exactly: update it to the new text and name it in the commit.

- [ ] **Step 5: Commit**

```bash
git add src/tools/fs.rs src/cli/output.rs
git commit -m "edit_file: several changes to one file in one call, all or nothing"
```

---

### Task 4: Two prompt lines, and the Python line

**Files:**
- Modify: `src/agent.rs:1481-1484` (`system_prompt`)
- Modify: `src/cli/session.rs` (next to `BIG_PROJECTS` at line 737)

**Interfaces:**
- Produces: `pub fn python_note(has_python3: bool, has_python: bool) -> Option<&'static str>` in `src/cli/session.rs`.

- [ ] **Step 1: Write the failing tests**

In `src/cli/session.rs` `mod tests`:

```rust
    #[test]
    fn the_python_line_only_when_one_python_is_there() {
        use super::python_note;
        assert_eq!(python_note(true, false), Some("Python here is `python3` (there is no `python`)."));
        assert_eq!(python_note(false, true), Some("Python here is `python` (there is no `python3`)."));
        assert_eq!(python_note(true, true), None);
        assert_eq!(python_note(false, false), None);
    }
```

In `src/agent.rs` `mod tests`:

```rust
    #[test]
    fn the_prompt_reads_named_files_first_and_plans_with_the_first_reads() {
        let p = system_prompt(std::path::Path::new("/tmp/x"), false, None);
        assert!(p.contains("Read the files the request names."), "{p}");
        assert!(p.contains("never edit a file you haven't read"), "{p}");
        assert!(!p.contains("list and read files first"), "{p}");
        assert!(p.contains("[done: n]"), "{p}");
    }
```

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --bin rak the_python_line` and `cargo test --lib the_prompt_reads_named_files`
Expected: compile error (`python_note` missing) and an assertion failure.

- [ ] **Step 3: Implement**

In `src/agent.rs` `system_prompt`, replace these two lines of the prompt:

```
         Look before you change: list and read files first. Make focused edits.\n\
         For a task with several steps, start with a short plan in the todo tool (when you have it): each step a \
         requirement of the request you can check. Keep thinking short; the plan is where it goes. Tick steps off as \
         you go; when all are done and checked, answer.\n\
```

with:

```
         Read the files the request names. List or map the project only when you need to find something, and do \
         it in the same reply as your first reads. Look before you change: never edit a file you haven't read. \
         Make focused edits.\n\
         For a task with several steps, make a short plan with the todo tool (when you have it), in the same reply \
         as your first reads: each step a requirement of the request you can check. Keep thinking short; the plan \
         is where it goes. Mark steps done by writing [done: n] in your reply text as you go; when all are done and \
         checked, answer.\n\
```

In `src/cli/session.rs`, add near `BIG_PROJECTS`'s definition:

```rust
/// Pure — unit-tested. A prompt line naming the only Python there is, so the
/// model doesn't try the missing one first; None when both or neither exist.
pub fn python_note(has_python3: bool, has_python: bool) -> Option<&'static str> {
    match (has_python3, has_python) {
        (true, false) => Some("Python here is `python3` (there is no `python`)."),
        (false, true) => Some("Python here is `python` (there is no `python3`)."),
        _ => None,
    }
}

/// Whether `program` is a file in one of PATH's folders (no process is run).
fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}
```

and right after the `BIG_PROJECTS` push (line 737-739):

```rust
    if allowed("run_shell") {
        if let Some(line) = python_note(on_path("python3"), on_path("python")) {
            config.system_prompt.push('\n');
            config.system_prompt.push_str(line);
        }
    }
```

(`allowed` is the closure used on line 737; check its exact name and signature there. `src/cli/mic.rs:42` has the same `on_path`; if both are in the same crate module tree, move it to one shared place, e.g. `src/cli/term.rs` or a small `src/cli/path.rs`, and use it from both, instead of a copy.)

- [ ] **Step 4: Run the tests and see them pass**

Run: the two tests, then `cargo test` and `cargo clippy --all-targets -- -D warnings`.
Expected: all pass. Tests that match the old prompt text must be updated to the new text and named in the commit.

- [ ] **Step 5: Measure the fixed cost**

```bash
cargo build --release
W=$(mktemp -d); H=$(mktemp -d); cd $W
env -i PATH="$PATH" HOME=$H NO_COLOR=1 /Users/aymanmoustafa/projects/my_repos/packages/swift/rak/target/release/rak -y --json --no-mcp --provider ollama -m kimi-k2.6:cloud "Reply with only the word: ok. Do not use any tools." | python3 -c 'import sys,json;t=sys.stdin.read();print(json.loads(t[t.find("{"):])["input_tokens"])'
```

Expected: about 2,780 (it was 2,716 on main; this change adds the `edits` schema and the Python line). Write the number in the commit message.

- [ ] **Step 6: Commit**

```bash
git add src/agent.rs src/cli/session.rs src/cli/mic.rs
git commit -m "Prompt: read named files first, plan with the first reads, mark progress in text; name the only Python"
```

---

### Task 5: A real-project benchmark task, with a hidden test

**Files:**
- Create: `bench/real_bug/task.md`, `bench/real_bug/hidden.rs`, `bench/real_bug/run.py`

**Interfaces:**
- Produces: `python3 bench/real_bug/run.py --model M --agents rak-base,rak,rak-notodo,pi --attempts N --rak PATH --rak-base PATH --pi PATH` printing one line per run and a summary, writing `bench/results/real-bug-<time>/results.json`.

The bug: rak `v0.1.0-alpha.47` (about 30,000 lines of Rust). A diff that removes a line starting with `-- ` (an SQL comment) reads as a `--- ` file header and is dropped, so `apply_patch` reports success but leaves the comment. Fixed in commit `87f2002`.

- [ ] **Step 1: Write the task text**

`bench/real_bug/task.md`:

```markdown
A user reports: applying this diff with rak's `apply_patch` tool says it succeeded, but the SQL comment is
still in the file afterwards. The statement change did apply.

The file `schema.sql` before:

    -- drop the old table first
    DROP TABLE users;
    CREATE TABLE users (id INTEGER);

The diff (made with `diff -u`):

    --- a/schema.sql
    +++ b/schema.sql
    @@ -1,3 +1,2 @@
    --- drop the old table first
    -DROP TABLE users;
    +DROP TABLE IF EXISTS users;
     CREATE TABLE users (id INTEGER);

Expected afterwards:

    DROP TABLE IF EXISTS users;
    CREATE TABLE users (id INTEGER);

Find the cause in this codebase and fix it. Keep the existing tests passing; add a test for the bug.
```

- [ ] **Step 2: Write the hidden test**

`bench/real_bug/hidden.rs` (appended to `src/tools/patch.rs` after the agent finishes; it uses only the tool's public behaviour, so it doesn't depend on how the agent fixed it):

```rust

#[cfg(test)]
mod hidden_real_bug {
    use super::*;
    use serde_json::json;

    fn run(source: &str, patch: &str) -> (bool, String, String) {
        let dir = crate::tools::testing::temp_dir("hidden-real-bug");
        std::fs::write(dir.join("f.txt"), source).unwrap();
        let ctx = Ctx::new(&dir, false);
        let r = ApplyPatch(ctx).run(&json!({ "path": "f.txt", "patch": patch }));
        (r.ok, r.text, std::fs::read_to_string(dir.join("f.txt")).unwrap())
    }

    #[test]
    fn hidden_a_removed_sql_comment_is_removed() {
        let (ok, text, after) = run(
            "-- drop the old table first\nDROP TABLE users;\nCREATE TABLE users (id INTEGER);\n",
            "--- a/f.txt\n+++ b/f.txt\n@@ -1,3 +1,2 @@\n--- drop the old table first\n-DROP TABLE users;\n+DROP TABLE IF EXISTS users;\n CREATE TABLE users (id INTEGER);\n",
        );
        assert!(ok, "{text}");
        assert_eq!(after, "DROP TABLE IF EXISTS users;\nCREATE TABLE users (id INTEGER);\n");
    }

    #[test]
    fn hidden_an_added_double_plus_line_is_added() {
        let (ok, text, after) = run("a\nb\n", "--- a/f.txt\n+++ b/f.txt\n@@ -1,2 +1,3 @@\n a\n+++ counter\n b\n");
        assert!(ok, "{text}");
        assert_eq!(after, "a\n++ counter\nb\n");
    }

    #[test]
    fn hidden_header_lookalikes_at_both_ends_of_a_body() {
        let (ok, text, after) = run("-- a\n-- b\nc\n", "@@ -1,2 +1,2 @@\n--- a\n+++ A\n--- b\n+++ B\n");
        assert!(ok, "{text}");
        assert_eq!(after, "++ A\n++ B\nc\n");
    }

    #[test]
    fn hidden_ordinary_patches_still_apply() {
        let (ok, text, after) = run("one\ntwo\nthree\n", "--- a/f.txt\n+++ b/f.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n");
        assert!(ok, "{text}");
        assert_eq!(after, "one\nTWO\nthree\n");
    }
}
```

- [ ] **Step 3: Check the benchmark itself**

The hidden tests must fail on `v0.1.0-alpha.47` (except `hidden_ordinary_patches_still_apply`) and all pass on `87f2002`:

```bash
cd /Users/aymanmoustafa/projects/my_repos/packages/swift/rak
for rev in v0.1.0-alpha.47 87f2002; do
  D=$(mktemp -d); git worktree add -q --detach $D $rev
  cat bench/real_bug/hidden.rs >> $D/src/tools/patch.rs
  (cd $D && CARGO_TARGET_DIR=/tmp/rak-real-bug-target cargo test -q --lib hidden_real_bug 2>&1 | grep -E "test result|FAILED|panicked" | head -8)
  git worktree remove --force $D
done
```

Expected: at `v0.1.0-alpha.47`, 3 failed and 1 passed; at `87f2002`, 4 passed. If `ApplyPatch`'s arguments differ at alpha.47 (check `git show v0.1.0-alpha.47:src/tools/patch.rs | sed -n 294,330p`), adapt `hidden.rs` so both runs give the expected result, and say so in the commit. Use the scratchpad or `/tmp` for `CARGO_TARGET_DIR`; reuse it across runs, so later builds are incremental.

- [ ] **Step 4: Write the runner**

`bench/real_bug/run.py`:

```python
#!/usr/bin/env python3
"""A real bug in a medium project: rak v0.1.0-alpha.47 (about 30,000 lines of Rust), where apply_patch drops
a removed "-- comment" line. Each agent gets a clean copy, the symptom and a reproducer (no file names),
and its own defaults. Afterwards a hidden test (bench/real_bug/hidden.rs) goes into src/tools/patch.rs and
the library's tests run.

  python3 bench/real_bug/run.py --model kimi-k2.6:cloud --attempts 3 --agents rak-base,rak,rak-notodo,pi \
      --rak target/release/rak --rak-base /path/to/main/rak --pi /path/to/pi
"""
import argparse, json, os, pathlib, re, shutil, statistics, subprocess, sys, tempfile, threading, time

HERE = pathlib.Path(__file__).resolve().parent
REPO = HERE.parent.parent
REV = "v0.1.0-alpha.47"
NO_TODO = "list_dir,search_files,code_map,read_file,fetch_url,write_file,edit_file,apply_patch,run_shell,use_skill,use_engine,view_image,delegate"


def peak_rss(pid, stop, box):
    while not stop.is_set():
        r = subprocess.run(["ps", "-o", "rss=", "-p", str(pid)], capture_output=True, text=True)
        try:
            box[0] = max(box[0], int(r.stdout.strip() or 0))
        except ValueError:
            pass
        time.sleep(0.25)


def run(command, cwd, env, timeout):
    started = time.time()
    p = subprocess.Popen(command, cwd=cwd, env=env, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
                         stdin=subprocess.DEVNULL, text=True, start_new_session=True)
    stop, box = threading.Event(), [0]
    t = threading.Thread(target=peak_rss, args=(p.pid, stop, box), daemon=True)
    t.start()
    timed_out = False
    try:
        out, err = p.communicate(timeout=timeout)
    except subprocess.TimeoutExpired:
        timed_out = True
        try:
            os.killpg(p.pid, 9)  # the agent and every command it started
        except ProcessLookupError:
            pass
        try:
            out, err = p.communicate(timeout=10)
        except subprocess.TimeoutExpired:
            out, err = "", ""
    stop.set()
    t.join()
    return out, err, time.time() - started, box[0] / 1024, timed_out


def rak_numbers(out, log):
    start = out.find("{")
    d = json.loads(out[start:]) if start >= 0 else {}
    todo_alone = 0
    if log.exists():
        calls_per_step, current = [], []
        for line in log.read_text().splitlines():
            e = json.loads(line)
            if e.get("event") == "model_call":
                if current:
                    calls_per_step.append(current)
                current = []
            elif e.get("event") == "tool_call":
                current.append(e.get("tool"))
        if current:
            calls_per_step.append(current)
        todo_alone = sum(1 for step in calls_per_step if step == ["todo"])
    return {"calls": d.get("turns", 0), "input": d.get("input_tokens", 0), "cached": d.get("cached_tokens", 0),
            "output": d.get("output_tokens", 0), "todo_alone": todo_alone}


def pi_numbers(out):
    calls = inp = cached = output = 0
    for line in out.split("\n"):
        try:
            e = json.loads(line)
        except ValueError:
            continue
        if e.get("type") == "message_end" and e.get("message", {}).get("role") == "assistant":
            u = e["message"].get("usage") or {}
            calls += 1
            inp += (u.get("input") or 0) + (u.get("cacheRead") or 0)
            cached += u.get("cacheRead") or 0
            output += u.get("output") or 0
    return {"calls": calls, "input": inp, "cached": cached, "output": output, "todo_alone": 0}


def grade(work, target):
    with open(work / "src/tools/patch.rs", "a") as f:
        f.write((HERE / "hidden.rs").read_text())
    env = dict(os.environ, CARGO_TARGET_DIR=str(target))
    hidden = subprocess.run(["cargo", "test", "-q", "--lib", "hidden_real_bug"], cwd=work, env=env, capture_output=True, text=True, timeout=1800)
    passed = len(re.findall(r"test tools::patch::hidden_real_bug::\S+ \.\.\. ok", hidden.stdout))
    m = re.search(r"test result: \w+\. (\d+) passed; (\d+) failed", hidden.stdout)
    hidden_passed, hidden_total = (int(m.group(1)), int(m.group(1)) + int(m.group(2))) if m else (passed, 4)
    suite = subprocess.run(["cargo", "test", "-q", "--lib"], cwd=work, env=env, capture_output=True, text=True, timeout=3600)
    s = re.search(r"test result: \w+\. (\d+) passed; (\d+) failed", suite.stdout)
    suite_failed = int(s.group(2)) if s else -1  # -1: didn't build
    return hidden_passed, hidden_total, suite_failed


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--model", required=True)
    ap.add_argument("--window", type=int, default=262144, help="context window told to Pi")
    ap.add_argument("--agents", default="rak,pi")
    ap.add_argument("--attempts", type=int, default=3)
    ap.add_argument("--timeout", type=int, default=1800)
    ap.add_argument("--rak", default=str(REPO / "target/release/rak"))
    ap.add_argument("--rak-base", default="")
    ap.add_argument("--pi", default="")
    a = ap.parse_args()
    out_dir = REPO / "bench" / "results" / f"real-bug-{time.strftime('%Y%m%d-%H%M%S')}"
    out_dir.mkdir(parents=True)
    target = pathlib.Path(tempfile.gettempdir()) / "rak-real-bug-target"
    task = (HERE / "task.md").read_text().strip()
    agents = a.agents.split(",")
    rows = []
    for attempt in range(1, a.attempts + 1):
        shift = attempt % len(agents)
        for agent in agents[shift:] + agents[:shift]:
            tmp = pathlib.Path(tempfile.mkdtemp(prefix=f"real-{agent}-"))
            work, home = tmp / "work", tmp / "home"
            home.mkdir()
            subprocess.run(["git", "worktree", "add", "-q", "--detach", str(work), REV], cwd=REPO, check=True)
            shutil.rmtree(work / ".git", ignore_errors=True)  # the agent sees a plain folder, no history to read the fix from
            (work / ".git").unlink(missing_ok=True)
            subprocess.run(["git", "init", "-q"], cwd=work)
            subprocess.run(["git", "add", "-A"], cwd=work)
            subprocess.run(["git", "-c", "user.name=bench", "-c", "user.email=bench@example.invalid", "commit", "-q", "-m", "start"], cwd=work)
            node = os.path.dirname(shutil.which("node") or "/usr/bin/node")
            env = {"PATH": f"{node}:{os.environ['PATH']}", "HOME": str(home), "NO_COLOR": "1", "TERM": "dumb",
                   "CARGO_TARGET_DIR": str(target), "RUSTUP_HOME": os.environ.get("RUSTUP_HOME", str(pathlib.Path.home() / ".rustup")),
                   "CARGO_HOME": os.environ.get("CARGO_HOME", str(pathlib.Path.home() / ".cargo"))}
            log = out_dir / f"{attempt}-{agent}.jsonl"
            if agent in ("rak", "rak-base", "rak-notodo"):
                binary = a.rak_base if agent == "rak-base" else a.rak
                cmd = [binary, "-y", "--json", "--log", str(log), "--provider", "ollama", "-m", a.model]
                if agent == "rak-notodo":
                    cmd += ["--tools", NO_TODO]
                cmd.append(task)
            else:
                agent_dir = home / ".pi" / "agent"
                agent_dir.mkdir(parents=True)
                (agent_dir / "models.json").write_text(json.dumps({"providers": {"ollama": {
                    "baseUrl": "http://localhost:11434/v1", "api": "openai-completions", "apiKey": "ollama",
                    "models": [{"id": a.model, "contextWindow": a.window}]}}}))
                cmd = [a.pi, "--mode", "json", "--no-session", "--agent-dir", str(agent_dir), "--model", f"ollama/{a.model}", task]
            out, err, seconds, rss, timed_out = run(cmd, work, env, a.timeout)
            numbers = pi_numbers(out) if agent == "pi" else rak_numbers(out, log)
            tests_changed = subprocess.run(["git", "diff", "--stat", "HEAD", "--", "tests", "src/**/tests*"], cwd=work, capture_output=True, text=True).stdout.strip()
            diff = subprocess.run(["git", "diff", "HEAD"], cwd=work, capture_output=True, text=True).stdout
            hidden_passed, hidden_total, suite_failed = grade(work, target)
            row = {"agent": agent, "attempt": attempt, "hidden_passed": hidden_passed, "hidden_total": hidden_total,
                   "suite_failed": suite_failed, "seconds": round(seconds, 1), "rss_mb": round(rss, 1), "timed_out": timed_out,
                   "diff_lines": diff.count("\n"), "tests_changed": tests_changed, **numbers}
            rows.append(row)
            (out_dir / f"{attempt}-{agent}.out").write_text(out)
            (out_dir / f"{attempt}-{agent}.diff").write_text(diff)
            print(f"{agent:<11} #{attempt} hidden {hidden_passed}/{hidden_total} suite-failed {suite_failed:>3}  {numbers['calls']:>3} calls "
                  f"{numbers['input']:>9} in ({numbers['input'] - numbers['cached']} uncached)  todo-alone {numbers['todo_alone']}  "
                  f"{seconds:7.1f} s  {rss:6.1f} MB{'  TIMEOUT' if timed_out else ''}", flush=True)
            subprocess.run(["git", "worktree", "prune"], cwd=REPO)
            shutil.rmtree(tmp, ignore_errors=True)
    (out_dir / "results.json").write_text(json.dumps(rows, indent=2))
    print()
    for agent in agents:
        mine = [r for r in rows if r["agent"] == agent]
        med = lambda k: statistics.median(r[k] for r in mine)
        print(f"{agent:<11} hidden {sum(r['hidden_passed'] for r in mine)}/{sum(r['hidden_total'] for r in mine)} · "
              f"suite clean in {sum(1 for r in mine if r['suite_failed'] == 0)}/{len(mine)} · median {med('calls')} calls · "
              f"median input {med('input')} (uncached {statistics.median(r['input'] - r['cached'] for r in mine)}) · "
              f"todo alone {sum(r['todo_alone'] for r in mine)} · median {med('seconds')} s")
    print(out_dir / "results.json")


if __name__ == "__main__":
    main()
```

- [ ] **Step 5: Smoke-test the runner on one agent**

```bash
cd /Users/aymanmoustafa/projects/my_repos/packages/swift/rak
cargo build --release
python3 bench/real_bug/run.py --model kimi-k2.6:cloud --agents rak --attempts 1
```

Expected: one line, hidden tests 4/4 or fewer, a suite count, calls and tokens; `git worktree list` shows no leftover worktree afterwards. If the agent can't build (no Rust in the stripped PATH), fix the runner's PATH/env, not the task. Don't commit `bench/results/`.

- [ ] **Step 6: Commit**

```bash
git add bench/real_bug
git commit -m "Benchmark: a real bug in rak's own code (alpha.47), hidden test, runner for rak and Pi"
```

---

### Task 6: Small tasks against Pi, as a script in the repo

**Files:**
- Create: `bench/against_pi.py` (from `/private/tmp/claude-501/-Users-aymanmoustafa-projects-my-repos-packages-swift-rak/e8eb7226-9d28-4eb1-a808-5ee46a013783/scratchpad/pi/bench_pi.py`)

- [ ] **Step 1: Copy and adapt**

```bash
cp /private/tmp/claude-501/-Users-aymanmoustafa-projects-my-repos-packages-swift-rak/e8eb7226-9d28-4eb1-a808-5ee46a013783/scratchpad/pi/bench_pi.py bench/against_pi.py
```

Then edit `bench/against_pi.py`:

- `REPO = pathlib.Path(__file__).resolve().parent.parent` (not a fixed path); `TASKS = REPO / "bench" / "tasks"`.
- Remove the fixed `RAK`, `RAK_RELEASED`, `PI` constants; add arguments `--rak` (default `REPO / "target/release/rak"`), `--rak-base` (default empty), `--pi` (required when `pi` is in `--agents`).
- Agents: `rak`, `rak-base` (uses `--rak-base`), `rak-notodo` (uses `--rak` with `--tools` set to `list_dir,search_files,code_map,read_file,fetch_url,write_file,edit_file,apply_patch,run_shell,use_skill,use_engine,view_image,delegate`), `pi`. Replace every `"rak71"` with `"rak-base"`.
- For rak agents add `--log <out_dir>/<task>-<attempt>-<agent>.jsonl` and count `todo_alone` the same way as `bench/real_bug/run.py`'s `rak_numbers` (copy that function in; the two scripts are separate tools, a shared module isn't worth it).
- Results go to `REPO / "bench" / "results" / f"against-pi-{label}-{time}"`.
- The summary line also prints `uncached` (input − cached) and `todo alone`.

- [ ] **Step 2: Smoke-test**

```bash
python3 bench/against_pi.py --model kimi-k2.6:cloud --window 262144 --only 2-top --agents rak,pi --pi /private/tmp/claude-501/-Users-aymanmoustafa-projects-my-repos-packages-swift-rak/e8eb7226-9d28-4eb1-a808-5ee46a013783/scratchpad/pi/node_modules/.bin/pi --label smoke
```

Expected: two lines, both 8/8 checks or close, then the summary.

- [ ] **Step 3: Commit**

```bash
git add bench/against_pi.py
git commit -m "Benchmark: rak variants against Pi on the small tasks"
```

---

### Task 7: Run the three comparisons and write down what they show

**Files:**
- Modify: `docs/benchmarks.md`, `docs/tools.md`

- [ ] **Step 1: Build both binaries**

```bash
cd /Users/aymanmoustafa/projects/my_repos/packages/swift/rak
cargo build --release
B=$(mktemp -d); git worktree add -q --detach $B main
(cd $B && CARGO_TARGET_DIR=$B/target cargo build --release -q)
cp $B/target/release/rak /tmp/rak-base && git worktree remove --force $B
PI=/private/tmp/claude-501/-Users-aymanmoustafa-projects-my-repos-packages-swift-rak/e8eb7226-9d28-4eb1-a808-5ee46a013783/scratchpad/pi/node_modules/.bin/pi
```

- [ ] **Step 2: Small tasks, kimi**

```bash
python3 bench/against_pi.py --model kimi-k2.6:cloud --window 262144 --attempts 2 --agents rak-base,rak,pi --rak-base /tmp/rak-base --pi $PI --label kimi
```

- [ ] **Step 3: Small tasks, a second model**

```bash
python3 bench/against_pi.py --model deepseek-v4.1-flash:cloud --window 1048576 --attempts 2 --agents rak-base,rak,pi --rak-base /tmp/rak-base --pi $PI --label deepseek
```

- [ ] **Step 4: The real-project bug, with and without the task list**

```bash
python3 bench/real_bug/run.py --model kimi-k2.6:cloud --attempts 3 --agents rak-base,rak,rak-notodo,pi --rak-base /tmp/rak-base --pi $PI
```

This takes a while (a Rust build per grade). Run it in the background if needed.

- [ ] **Step 5: Judge each item**

From the three runs: did calls and uncached tokens go down for `rak` against `rak-base`, without fewer checks passed or hidden tests? Count `todo alone` for both. Look in the `rak` logs for `[done:` markers in the model's text and for `edit_file` calls with `edits`, to see whether the model used them. Write down, per item (markers, `edits`, read-named-files, Python line), whether the data supports keeping it. If an item clearly doesn't pay off, say so; don't remove it in this task. Removing is the owner's decision.

- [ ] **Step 6: Write it down**

In `docs/benchmarks.md`, add a section "Fewer wasted calls (2026-12-11)" with: the setup (models, attempts, agents, commands from steps 2-4), the three result tables (checks or hidden tests, suite clean, median calls, median input, median uncached, `todo alone`, median time, memory), what they show in a few plain sentences, and the "is the task list worth it" finding from `rak-notodo` against `rak`. Say plainly where the numbers are too few to conclude.

In `docs/tools.md`, under `edit_file`, add the `edits` form, and under `todo`, the `[done: n]` markers.

- [ ] **Step 7: Commit**

```bash
git add docs/benchmarks.md docs/tools.md
git commit -m "Benchmarks: fewer wasted calls, against the base and Pi; docs for edits and [done: n]"
```

- [ ] **Step 8: Report**

A short report for the owner: the tables, per item keep or doubt, the task-list finding, and anything surprising. Don't merge, release or tag.
