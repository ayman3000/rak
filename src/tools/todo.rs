//! todo: the agent's task list for work with several steps. The model keeps
//! the plan here instead of in its head, the person sees it update, and when
//! the model says it is done with steps still open, rak asks it once to finish
//! them or say why not (`open_note`, used by the agent's finish check).

use super::{Tool, ToolResult};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, PartialEq)]
pub struct Step {
    pub text: String,
    /// "pending", "in_progress" or "done".
    pub status: String,
}

#[derive(Default)]
struct State {
    steps: Vec<Step>,
    /// Updated during the current request.
    touched: bool,
    /// The model was told this request which step numbers exist.
    told_numbers: bool,
}

/// The list, shared by the tool and whoever checks it.
#[derive(Clone, Default)]
pub struct TodoList(Arc<Mutex<State>>);

impl TodoList {
    pub fn steps(&self) -> Vec<Step> {
        self.0.lock().unwrap().steps.clone()
    }

    /// The list as it stands now, ticks from markers included; None when empty.
    pub fn current(&self) -> Option<String> {
        let steps = self.steps();
        (!steps.is_empty()).then(|| render(&steps))
    }

    /// A new request starts: the finish check only looks at a list it updates.
    pub fn begin_request(&self) {
        let mut state = self.0.lock().unwrap();
        state.touched = false;
        state.told_numbers = false;
    }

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

    /// Pure given the state — unit-tested. What to tell a model that finished
    /// with steps open, once per request; None when there is nothing to say.
    pub fn open_note(&self) -> Option<String> {
        let mut state = self.0.lock().unwrap();
        if !state.touched {
            return None;
        }
        state.touched = false; // once
        let open: Vec<String> =
            state.steps.iter().enumerate().filter(|(_, s)| s.status != "done").map(|(i, s)| format!("{}. {}", i + 1, s.text)).collect();
        (!open.is_empty()).then(|| {
            format!(
                "[task list] These steps are not marked done:\n{}\nFinish what is really left. For steps that are \
                 done, write [done: n] in your answer (no todo call needed). Say plainly which you are leaving and \
                 why. Then give your final summary.",
                open.join("\n")
            )
        })
    }
}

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

/// Text without its `[done: 2]` markers: they are for the task list, not for
/// the person. Pure — unit-tested.
pub fn without_markers(text: &str) -> String {
    let mut filter = MarkerFilter::default();
    let mut out = filter.push(text);
    out.push_str(&filter.finish());
    out
}

/// Takes the markers out of text that arrives in pieces. What may still turn
/// out to be a marker is held back until that is known.
#[derive(Default)]
pub struct MarkerFilter {
    held: String,
    /// The last character let through.
    last: Option<char>,
    /// A marker was just taken out: the space around it goes too.
    after: bool,
}

impl MarkerFilter {
    pub fn push(&mut self, piece: &str) -> String {
        let mut out = String::new();
        for c in piece.chars() {
            if self.held.is_empty() {
                // A marker in backticks is text about markers.
                if c == '[' && self.last != Some('`') {
                    self.held.push(c);
                } else {
                    self.pass(c, &mut out);
                }
                continue;
            }
            self.held.push(c);
            if c == ']' && !done_markers(&self.held).is_empty() {
                self.held.clear();
                self.after = true;
            } else if !may_be_marker(&self.held) {
                let held = std::mem::take(&mut self.held);
                // The last character may itself open a marker: `[[done: 1]`.
                let again = c == '[';
                let upto = if again { held.len() - 1 } else { held.len() };
                held[..upto].chars().for_each(|h| self.pass(h, &mut out));
                if again {
                    self.held.push(c);
                }
            }
        }
        out
    }

    /// The text ended: what was held back was not a marker.
    pub fn finish(&mut self) -> String {
        let mut out = String::new();
        std::mem::take(&mut self.held).chars().for_each(|c| self.pass(c, &mut out));
        out
    }

    fn pass(&mut self, c: char, out: &mut String) {
        if self.after {
            // Between words one space stays; a line that held only a marker goes.
            let drop = match self.last {
                None | Some('\n') => c == ' ' || c == '\n',
                Some(' ') => c == ' ',
                _ => false,
            };
            if drop {
                return;
            }
            self.after = false;
        }
        self.last = Some(c);
        out.push(c);
    }
}

/// Whether text that starts with `[` can still become `[done: 1, 2]`.
fn may_be_marker(held: &str) -> bool {
    let inside = held[1..].trim_start().to_ascii_lowercase();
    match inside.split_once(':') {
        Some((word, numbers)) => word.trim_end() == "done" && numbers.chars().all(|c| c.is_ascii_digit() || c == ',' || c == ' '),
        None => "done".starts_with(inside.trim_end()) && held.len() < 20,
    }
}

/// Pure — unit-tested. The list as the model and the person see it.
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

pub struct Todo(pub TodoList);

impl Tool for Todo {
    fn name(&self) -> &str {
        "todo"
    }
    fn description(&self) -> &str {
        "Your plan for work with three or more steps: 3-7 steps, each something the request asks for that can be \
         checked (\"output sorted newest first\", not \"write the code\"). Send it with your first reads. Mark steps \
         done by writing [done: n] in your reply; call todo again only to change the plan."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "steps": {
                    "type": "array",
                    "items": {
                        "type": "object",
                        "properties": {
                            "text": { "type": "string" },
                            "status": { "type": "string", "enum": ["pending", "in_progress", "done"] }
                        },
                        "required": ["text", "status"]
                    }
                }
            },
            "required": ["steps"]
        })
    }
    fn run(&self, args: &Value) -> ToolResult {
        let Some(items) = args.get("steps").and_then(Value::as_array) else {
            return ToolResult::err("todo requires `steps`: the whole list, each with `text` and `status`.");
        };
        let mut steps = Vec::new();
        for item in items {
            // Models name the field differently now and then; the meaning is clear.
            let text = ["text", "name", "step", "content", "title", "description"]
                .iter()
                .find_map(|key| item.get(*key).and_then(Value::as_str))
                .or_else(|| item.as_str())
                .map(str::trim)
                .unwrap_or("");
            if text.is_empty() {
                continue;
            }
            let status = match item.get("status").and_then(Value::as_str).unwrap_or("pending") {
                "done" | "completed" => "done",
                "in_progress" | "doing" | "active" => "in_progress",
                _ => "pending",
            };
            steps.push(Step { text: text.to_string(), status: status.to_string() });
        }
        if steps.is_empty() {
            return ToolResult::err("The list is empty: send each step with `text` and `status`.");
        }
        let shown = render(&steps);
        let mut state = self.0 .0.lock().unwrap();
        state.steps = steps;
        state.touched = true;
        ToolResult::ok(format!("{shown}\nMark progress with [done: n] in your reply text; call todo again only to change the plan."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_shows_the_list_with_ticks_from_markers() {
        let list = TodoList::default();
        assert!(list.current().is_none());
        Todo(list.clone()).run(&json!({ "steps": [{ "text": "Fix it", "status": "pending" }] }));
        list.mark_from_text("[done: 1]");
        assert!(list.current().unwrap().contains("1. [x] Fix it"));
    }

    #[test]
    fn the_list_is_kept_shown_and_checked_once_per_request() {
        let list = TodoList::default();
        let tool = Todo(list.clone());
        assert!(!tool.needs_approval());
        let shown = tool.run(&json!({ "steps": [
            { "text": "Read the code", "status": "completed" },
            { "text": "Fix the bug", "status": "in_progress" },
            { "text": "Run the tests", "status": "pending" },
            { "text": "  ", "status": "pending" }
        ] }));
        assert!(shown.ok);
        assert!(
            shown.text.starts_with("Task list (1/3 done):\n1. [x] Read the code\n2. [>] Fix the bug\n3. [ ] Run the tests\n"),
            "{}",
            shown.text
        );
        assert!(shown.text.contains("[done: n]"));
        assert_eq!(list.steps().len(), 3);

        let note = list.open_note().unwrap();
        assert!(note.contains("2. Fix the bug\n3. Run the tests") && !note.contains("Read the code"), "{note}");
        assert!(note.contains("[done: n]"), "{note}");
        assert!(list.open_note().is_none(), "only once");

        // A new request that never touches the list is not checked.
        list.begin_request();
        assert!(list.open_note().is_none());
        // All done: nothing to say.
        tool.run(&json!({ "steps": [{ "text": "Fix the bug", "status": "done" }] }));
        assert!(list.open_note().is_none());
        assert!(!tool.run(&json!({ "steps": [] })).ok);
        // Other names for the text, and plain strings, are taken as they are meant.
        let other = tool.run(&json!({ "steps": [{ "name": "Explore", "status": "not_started" }, "Write tests"] }));
        assert!(other.text.starts_with("Task list (0/2 done):\n1. [ ] Explore\n2. [ ] Write tests\n"), "{}", other.text);
    }

    #[test]
    fn markers_are_read_in_any_case_and_spacing() {
        assert_eq!(done_markers("ok [done: 2] then"), [2]);
        assert_eq!(done_markers("[DONE:1, 3] and [Done : 4]"), [1, 3, 4]);
        assert_eq!(done_markers("[done:2,2]"), [2], "each number once");
        assert!(done_markers("done: 2, [don: 3], [done: x], [done:]").is_empty());
    }

    #[test]
    fn markers_are_taken_out_of_what_the_person_reads() {
        for (text, shown) in [
            ("Joins work. [done: 3] The run passed.", "Joins work. The run passed."),
            ("[done: 1] Reading.", "Reading."),
            ("[done: 1]\n\nAll fixed.", "All fixed."),
            ("Fixed.\n[DONE: 1, 2]\n- one", "Fixed.\n- one"),
            ("One.[done: 1]\nTwo.", "One.\nTwo."),
            ("a [link](x), [done: n], [x], xs[done], [[done: 1]", "a [link](x), [done: n], [x], xs[done], ["),
            ("Write `[done: 1]` to tick it.", "Write `[done: 1]` to tick it."),
            ("cut off [done: 1", "cut off [done: 1"),
            ("مرحبا [done: 2] بك", "مرحبا بك"),
            ("  let x = 1;\n    y", "  let x = 1;\n    y"),
        ] {
            assert_eq!(without_markers(text), shown);
            // The same in one-character pieces, as streamed text can arrive.
            let mut filter = MarkerFilter::default();
            let mut out: String = text.chars().map(|c| filter.push(&c.to_string())).collect();
            out.push_str(&filter.finish());
            assert_eq!(out, shown, "in pieces");
        }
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
}
