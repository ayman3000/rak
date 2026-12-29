//! `/goal` in a chat: the model works out how rak will know the goal is
//! reached, the person agrees once, and the work goes on until rak's own run
//! of the checks says so (the texts and the reading are in rak::goal).

use super::output::{self, Ui};
use super::session::{run_one, Session};
use super::style::{paint, Style};
use rak::agent::{Outcome, Progress};
use rak::goal::{self, Goal, Mode, Stage};
use rak::text::{grouped, one_line};
use rak::tools::{shell::RunShell, todo::TodoList, Ctx, Tool};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::io::{BufRead, Write};
use std::rc::Rc;
use std::sync::Arc;

/// Seconds a check's command may take.
const CHECK_SECONDS: u64 = 600;

/// The chat's goal, shared with the agent's hooks and the approval step.
#[derive(Clone, Default)]
pub struct Shared {
    pub goal: Rc<RefCell<Option<Goal>>>,
    pub mode: Rc<Cell<Mode>>,
}

impl Shared {
    /// Each reply's text: it may hand the work back to the person.
    pub fn read_reply(&self, text: &str) {
        if let Some(goal) = self.goal.borrow_mut().as_mut() {
            match self.mode.get() {
                Mode::Off => {}
                Mode::Planning => goal.read_draft(text),
                Mode::Asking | Mode::Unasked => goal.read_answer(text),
            }
        }
    }

    /// The checks are being worked out: a thin list goes back once, and
    /// nothing else sends the model back.
    pub fn planning(&self) -> Option<Option<String>> {
        (self.mode.get() == Mode::Planning).then(|| self.goal.borrow_mut().as_mut().and_then(Goal::draft_note))
    }

    /// Where the goal stands for the turn limit (`Agent::goal_running`): the
    /// agreed work carries on past the chat's limit instead of pausing for a
    /// "go on", and so, for a few spans, does working out the checks. A goal
    /// waiting for the person's answer does neither.
    pub fn stage(&self) -> Stage {
        if self.mode.get() == Mode::Planning {
            return Stage::Planning;
        }
        if self.mode.get().working() && self.goal.borrow().as_ref().is_some_and(|g| !g.waiting) {
            return Stage::Working;
        }
        Stage::No
    }

    /// The agreed work is running.
    pub fn running(&self) -> bool {
        self.stage() == Stage::Working
    }

    /// The model waits for the person: nothing sends it back.
    pub fn waiting(&self) -> bool {
        self.mode.get().working() && self.goal.borrow().as_ref().is_some_and(|g| g.waiting)
    }

    /// Checks that pass count as finished steps, those still open as open ones.
    pub fn progress(&self, todo: &TodoList) -> Progress {
        let mut progress = todo.progress();
        if self.mode.get().working() {
            if let Some(goal) = self.goal.borrow().as_ref() {
                progress.finished += goal.best;
                progress.open += goal.open();
            }
        }
        progress
    }

    /// What a summary of the conversation keeps.
    pub fn kept(&self) -> Option<String> {
        self.mode.get().working().then(|| self.goal.borrow().as_ref().map(Goal::kept)).flatten()
    }

    /// The model says it is done: runs the checks' commands. A note sends it
    /// back; None lets the answer stand.
    pub fn check(&self, shell: &RunShell, fenced: bool, ui: &Rc<RefCell<Ui>>, stop: &rak::interrupt::Stop) -> Option<String> {
        if !self.mode.get().working() {
            return None;
        }
        let commands = self.goal.borrow().as_ref()?.commands();
        let mut results = Vec::new();
        for (i, command) in commands {
            ui.borrow_mut().end_line();
            ui.borrow_mut().progress(Some(Style::Dim), &format!("  goal check {} · {}", i + 1, one_line(&command, 100)));
            // In the foreground whatever it looks like: a check has to end.
            let args = json!({ "command": command, "background": false, "timeout_seconds": CHECK_SECONDS });
            let result = if fenced { shell.run_unasked(&args) } else { shell.run(&args) };
            if stop.requested() {
                return Some("[goal] The person stopped the checks.".to_string());
            }
            let passed = result.ok && goal::exited_well(&result.text);
            let (style, word) = if passed { (Style::Green, "✓ passes") } else { (Style::Yellow, "✗ fails") };
            ui.borrow_mut().progress(Some(style), &format!("  {word}"));
            results.push((i, passed, result.text));
        }
        self.goal.borrow_mut().as_mut()?.round(&results)
    }
}

/// The shell the checks run in.
pub fn shell(ctx: &Arc<Ctx>) -> RunShell {
    RunShell::new(ctx.clone())
}

/// Pure — unit-tested. What was typed at the start question.
#[derive(Debug, PartialEq)]
enum Start {
    Unasked,
    Asking,
    No,
    /// Show the commands whole.
    Commands,
    /// A slash command, which is not a change to the checks.
    Slash,
    Change(String),
}

fn start_answer(typed: &str) -> Start {
    // An Esc or arrow key at a plain question leaves its code in the line.
    let typed = typed.trim_start_matches(|c: char| c.is_control() || c.is_whitespace()).trim_end();
    match typed.to_lowercase().as_str() {
        "y" | "yes" => Start::Unasked,
        "s" => Start::Asking,
        "c" => Start::Commands,
        "" | "n" | "no" => Start::No,
        _ if typed.starts_with('/') => Start::Slash,
        _ => Start::Change(typed.to_string()),
    }
}

/// `/goal TEXT` starts one; alone it shows the one there is; `go on` and `stop`.
pub fn command(s: &mut Session, args: &str) {
    let args = args.trim();
    if args.is_empty() {
        return show(s);
    }
    if matches!(args.to_lowercase().as_str(), "stop" | "off" | "drop" | "clear") {
        let was = s.goal.goal.borrow_mut().take();
        return say(s, Style::Dim, if was.is_some() { "Goal dropped. What was done stays." } else { "No goal to drop." });
    }
    if goal::says_go_on(args) {
        if s.goal.goal.borrow().is_none() {
            return say(s, Style::Dim, "No goal to go on with. /goal and what you want starts one.");
        }
        return resume(s, args, false);
    }
    if s.o.read_only || s.talk.is_some() || !s.agent.tool_names().contains(&"run_shell") {
        return say(s, Style::Yellow, "/goal needs a chat that can edit and run commands, and it doesn't work in a --talk room.");
    }
    if s.goal.goal.borrow().is_some() {
        say(s, Style::Dim, "This replaces the goal that was paused.");
    }
    start(s, args);
}

fn say(s: &Session, style: Style, text: &str) {
    println!("{}", paint(s.ui.borrow().out_color, style, text));
}

fn show(s: &Session) {
    match s.goal.goal.borrow().as_ref() {
        None => say(
            s,
            Style::Dim,
            "No goal. /goal and what you want, for example: /goal build what PLAN.md describes. rak first shows how it will \
             know the goal is reached, you agree once, and it works until its own checks pass.",
        ),
        Some(goal) => {
            println!("Goal: {}", goal.text);
            for (i, check) in goal.checks.iter().enumerate() {
                let mark = match (check.passed, &check.command, goal.ran) {
                    (true, ..) => "✓",
                    (_, Some(_), true) => "✗",
                    _ => "·",
                };
                println!("  {mark} {}. {}", i + 1, check.what);
            }
            say(
                s,
                Style::Dim,
                &format!("Paused, {} input tokens so far. /goal go on continues it, /goal stop drops it.", grouped(goal.tokens)),
            );
        }
    }
}

/// A line typed at a question; None when the input is closed.
fn typed_line(s: &Session, question: &str) -> Option<String> {
    let _paused = super::esc::pause();
    super::term::discard_typed_ahead();
    eprint!("{}", paint(s.ui.borrow().err_color, Style::Yellow, question));
    let _ = std::io::stderr().flush();
    let mut typed = String::new();
    matches!(std::io::stdin().lock().read_line(&mut typed), Ok(n) if n > 0).then(|| typed.trim().to_string())
}

fn start(s: &mut Session, text: &str) {
    *s.goal.goal.borrow_mut() = Some(Goal::new(text));
    say(s, Style::Dim, "First: how rak will know the goal is reached. Nothing changes until you agree.");
    let mut note = goal::PLANNING_NOTE.to_string();
    let mut task = format!("Goal: {text}");
    loop {
        let outcome = run(s, Mode::Planning, &task, note, false);
        if outcome != Outcome::Done {
            s.goal.goal.borrow_mut().take();
            return say(s, Style::Yellow, "The goal was not started.");
        }
        note = "(From rak, not typed by the person:) Still nothing may change. Answer with the whole GOAL CHECKS list, in the same \
                form as before, or with one question if you can't tell."
            .to_string();
        let checks = s.goal.goal.borrow().as_ref().map(|g| g.drafted(&s.last_answer)).unwrap_or_default();
        if checks.is_empty() {
            s.ui.borrow_mut().answer(s.last_answer.trim());
            match typed_line(s, "Your answer (Enter alone drops the goal) › ").filter(|t| !t.is_empty()) {
                Some(answer) => task = answer,
                None => {
                    s.goal.goal.borrow_mut().take();
                    return say(s, Style::Dim, "The goal was not started.");
                }
            }
            continue;
        }
        println!("rak will call the goal reached when:");
        checks.iter().enumerate().for_each(|(i, check)| println!("{}", check_lines(i, check, COMMAND_CHARS)));
        let commands = checks.iter().filter(|c| c.command.is_some()).count();
        if commands == 0 {
            say(s, Style::Yellow, "None of these has a command, so rak can't prove them: it will rest on the model's word.");
        } else {
            let these = if commands == 1 { "the command".to_string() } else { format!("the {commands} commands") };
            say(
                s,
                Style::Dim,
                &format!("When the model says it is done, rak runs {these} itself, and sends it back if one fails. c shows them whole."),
            );
        }
        let thin = goal::thin(&checks);
        if !thin.is_empty() {
            say(
                s,
                Style::Yellow,
                &format!("Careful, these could pass with the goal not reached: {}. Type what to change, or start anyway.", thin.join("; ")),
            );
        }
        if let Some(goal) = s.goal.goal.borrow_mut().as_mut() {
            goal.checks = checks.clone();
        }
        // Nobody is asked in auto mode, and the phone's rule holds: while it follows, rak asks.
        let already = s.auto.get() || s.granted.borrow().everything;
        let followed = super::remote::live(s).is_some();
        let unasked = if already {
            false
        } else {
            let question = if followed {
                "Start?\n  y  yes, asking before each change (your phone follows this chat)\n  c  show the commands whole\n  n  no\n  or type what to change\n› "
                    .to_string()
            } else {
                format!(
                    "Start?\n  y  yes: edits and commands run without asking until the goal ends{}{}\n  s  yes, but ask before \
                     each\n  c  show the commands whole\n  n  no\n  or type what to change\n› ",
                    if fenced(s) { "\n     (commands can write only in this project)" } else { "" },
                    long_run(s.o.max_turns)
                )
            };
            let answer = loop {
                match typed_line(s, &question).as_deref().map_or(Start::No, start_answer) {
                    Start::Commands => checks.iter().enumerate().for_each(|(i, check)| println!("{}", check_lines(i, check, usize::MAX))),
                    Start::Slash => say(s, Style::Yellow, "Commands work again once this is answered; n drops the goal."),
                    other => break other,
                }
            };
            match answer {
                Start::Commands | Start::Slash => unreachable!("answered in the loop above"),
                Start::Unasked => !followed,
                Start::Asking => false,
                Start::No => {
                    s.goal.goal.borrow_mut().take();
                    return say(s, Style::Dim, "The goal was not started.");
                }
                Start::Change(change) => {
                    task = change;
                    continue;
                }
            }
        };
        if let Some(goal) = s.goal.goal.borrow_mut().as_mut() {
            goal.unasked = unasked;
        }
        return work(s, &format!("Start on the goal: {text}"), false, None);
    }
}

/// Characters of a check's command shown until the person asks for all.
const COMMAND_CHARS: usize = 100;

/// Pure — unit-tested. A check as the person reads it: what must be true, and
/// under it the command, cut at `max`. Control characters are made visible.
fn check_lines(i: usize, check: &goal::Check, max: usize) -> String {
    let clean = |text: &str| -> String {
        text.chars().flat_map(|c| if c.is_control() { c.escape_debug().collect::<Vec<_>>() } else { vec![c] }).collect()
    };
    let under = match &check.command {
        Some(command) => {
            let command = clean(command);
            let cut: String = command.chars().take(max).collect();
            let more = if cut.len() < command.len() { "…" } else { "" };
            format!("$ {cut}{more}")
        }
        None => "(no command can prove it)".to_string(),
    };
    format!("  {}. {}\n     {under}", i + 1, clean(&check.what))
}

fn fenced(s: &Session) -> bool {
    let setting = super::settings::own_key("RAK_FENCE");
    (cfg!(target_os = "macos") || (cfg!(target_os = "linux") && rak::tools::fence::works()))
        && super::approval::fence_on(s.o.no_fence || s.o.any_path, setting.as_deref())
}

/// Whether what the person typed belongs to the paused goal: "go on", or the
/// answer it waits for.
pub fn takes(s: &Session, input: &str) -> bool {
    s.goal.goal.borrow().as_ref().is_some_and(|goal| goal.waiting || goal::says_go_on(input))
}

/// How a change to the checks is answered.
const CHANGE_WAITS: &str = "y changes it and the work goes on; anything else you type is your answer";

/// The checks as the model wants them changed.
fn change_lines(goal: &Goal) -> String {
    goal.changes.iter().map(|(i, check)| check_lines(*i, check, usize::MAX)).collect::<Vec<_>>().join("\n")
}

/// The work goes on, with what the person typed.
pub fn resume(s: &mut Session, input: &str, from_phone: bool) {
    // "go on" decides nothing about a check the model wants changed, so the
    // model is not asked again (it would only ask the same): the person is.
    let undecided = s.goal.goal.borrow().as_ref().filter(|g| g.change_waits() && goal::says_go_on(input)).map(|g| {
        format!("Nothing ran: \"go on\" doesn't say whether the check may change. The model wants:\n{}\n{CHANGE_WAITS}.", change_lines(g))
    });
    if let Some(text) = undecided {
        say(s, Style::Yellow, &text);
        if let Some(link) = super::remote::live(s).filter(|_| from_phone) {
            link.say(&text);
        }
        return;
    }
    // A corrected check waits for a yes, and only that changes it.
    let agreed = {
        let mut goal = s.goal.goal.borrow_mut();
        goal.as_mut().filter(|g| g.waiting && !g.changes.is_empty() && start_answer(input) == Start::Unasked).map(Goal::accept_changes)
    };
    let task = if agreed.is_some() {
        "Yes, change the check as you wrote it, and go on with the goal.".to_string()
    } else if goal::says_go_on(input) {
        let text = s.goal.goal.borrow().as_ref().map(|g| g.text.clone()).unwrap_or_default();
        format!("Go on with the goal: {text}")
    } else {
        input.to_string()
    };
    // Its question talked of changing a check that rak could not record.
    let unrecorded = s.goal.goal.borrow().as_ref().is_some_and(|g| g.waiting && g.unrecorded);
    work(s, &task, from_phone, unrecorded.then_some(goal::UNRECORDED_NOTE));
}

fn work(s: &mut Session, task: &str, from_phone: bool, more: Option<&str>) {
    let (mode, note) = {
        let mut goal = s.goal.goal.borrow_mut();
        let Some(goal) = goal.as_mut() else { return };
        goal.begin();
        let note = goal.working_note();
        (if goal.unasked { Mode::Unasked } else { Mode::Asking }, more.map_or(note.clone(), |more| format!("{note}\n\n{more}")))
    };
    let outcome = run(s, mode, task, note, from_phone);
    let Some(goal) = s.goal.goal.borrow_mut().take() else { return };
    let (ended, style, text) = report(&goal, &outcome);
    s.log.write(json!({ "event": "goal", "reached": ended, "waiting": goal.waiting, "ran": goal.ran, "tokens": goal.tokens,
        "checks": goal.checks.iter().map(|c| json!({ "what": c.what, "command": c.command, "passed": c.passed })).collect::<Vec<_>>() }));
    say(s, style, &text);
    if let Some(link) = super::remote::live(s) {
        link.say(&text);
    }
    if !ended {
        *s.goal.goal.borrow_mut() = Some(goal);
    }
}

/// One request of the goal's, with the approvals its mode stands for.
fn run(s: &mut Session, mode: Mode, task: &str, note: String, from_phone: bool) -> Outcome {
    println!();
    let link = super::remote::live(s);
    if let Some(link) = &link {
        link.set_busy(true);
        link.begin(task, from_phone);
    }
    let more = super::chat::extras(s);
    s.extra = super::chat::join_extra(super::chat::join_extra(s.extra.take(), more), Some(note));
    let before = s.agent.usage.input;
    s.goal.mode.set(mode);
    // The model's list is not shown as it comes: rak shows the checks it read from it.
    let planning = mode == Mode::Planning;
    let (stream, live) = (s.agent.stream, s.ui.borrow().live);
    if planning {
        (s.agent.stream, s.agent.hold) = (false, true);
        s.ui.borrow_mut().live = false;
    }
    let outcome = run_one(s, task);
    (s.agent.stream, s.agent.hold) = (stream, false);
    s.ui.borrow_mut().live = live;
    s.goal.mode.set(Mode::Off);
    if let Some(goal) = s.goal.goal.borrow_mut().as_mut() {
        goal.tokens += s.agent.usage.input.saturating_sub(before);
    }
    if let Some(link) = &link {
        link.set_busy(false);
    }
    outcome
}

/// Pure — unit-tested. What the `y` line adds about how far this will run: a
/// goal carries on by itself, so say what that costs and how to stop it — and
/// when the person gave `--max-calls`, that it is their number that ends it.
fn long_run(max_turns: Option<usize>) -> String {
    match max_turns {
        Some(n) => format!("\n     it pauses at the {n} model calls you asked for (--max-calls)"),
        None => "\n     it can run for hours and use a lot of tokens — Esc stops it".to_string(),
    }
}

/// Pure — unit-tested. How the work ended: whether the goal is over, and what
/// the person reads. "Reached" is only said when rak ran the checks itself.
fn report(goal: &Goal, outcome: &Outcome) -> (bool, Style, String) {
    let spent = format!("{} input tokens so far", grouped(goal.tokens));
    let commands = goal.commands().len();
    let words: Vec<String> =
        goal.checks.iter().enumerate().filter(|(_, c)| c.command.is_none()).map(|(i, c)| format!("{}. {}", i + 1, c.what)).collect();
    let done = *outcome == Outcome::Done;
    if done && goal.waiting {
        if !goal.changes.is_empty() {
            let again = match goal.asked_again {
                0 => String::new(),
                n => format!(" It has asked this {} times now, and only your y changes a check.", n + 1),
            };
            let text = format!(
                "The model says a check is wrong and wants this instead:\n{}\n{CHANGE_WAITS} ({spent}).{again}",
                change_lines(goal)
            );
            return (false, Style::Yellow, text);
        }
        let stand = if goal.unrecorded {
            " The model talks of changing a check but gave no corrected one, so the checks stay as you agreed them: after your \
             answer rak asks it for the corrected check, and shows it to you before anything changes."
        } else {
            ""
        };
        return (false, Style::Yellow, format!("The goal waits for your answer: type it and the work goes on ({spent}).{stand}"));
    }
    if done && goal.ran && goal.open() == 0 {
        if commands == 0 {
            let text =
                format!("The model says the goal is reached. rak had no command to prove it, so look yourself: {}", words.join(" · "));
            return (true, Style::Yellow, text);
        }
        let mut text = format!(
            "✓ Goal reached: rak ran {} and {} ({}).",
            output::plural(commands, "check"),
            if commands == 1 { "it passes" } else { "all pass" },
            spent.replace(" so far", "")
        );
        let thin = goal::thin(&goal.checks);
        if !thin.is_empty() {
            text.push_str(&format!("\nThose checks prove little ({}), so try it yourself.", thin.join("; ")));
        }
        if !words.is_empty() {
            text.push_str(&format!("\nNo command could prove this, so look yourself: {}", words.join(" · ")));
        }
        return (true, Style::Green, text);
    }
    let state = if goal.ran {
        let failing: Vec<String> = goal
            .checks
            .iter()
            .enumerate()
            .filter(|(_, c)| c.command.is_some() && !c.passed)
            .map(|(i, c)| format!("{}. {}", i + 1, one_line(&c.what, 70)))
            .collect();
        format!("Goal not reached: {} of {commands} checks failed when rak last ran them: {}.", failing.len(), failing.join(" · "))
    } else {
        "Goal not reached: the work stopped before its checks were run.".to_string()
    };
    (false, Style::Yellow, format!("{state} Say \"go on\" to continue, /goal stop to drop it ({spent})."))
}

/// For the footer, while a goal is paused.
pub fn label(s: &Session) -> &'static str {
    match s.goal.goal.borrow().as_ref() {
        Some(goal) if goal.waiting => " · goal waits for your answer",
        Some(_) => " · goal paused (say go on)",
        None => "",
    }
}

/// A goal belongs to a conversation: a new or resumed one starts without it.
pub fn off_for_new_chat(s: &Session) {
    if s.goal.goal.borrow_mut().take().is_some() {
        say(s, Style::Dim, "The paused goal was dropped with its conversation.");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn goal(answer: &str) -> Goal {
        let mut goal = Goal::new("build it");
        (goal.checks, goal.tokens) = (goal::parse_checks(answer), 120_000);
        goal
    }

    #[test]
    fn the_start_question_says_how_far_it_will_run() {
        assert_eq!(long_run(None), "\n     it can run for hours and use a lot of tokens — Esc stops it");
        assert_eq!(long_run(Some(50)), "\n     it pauses at the 50 model calls you asked for (--max-calls)");
    }

    #[test]
    fn the_start_question_takes_yes_no_and_a_change() {
        assert_eq!(start_answer("y"), Start::Unasked);
        assert_eq!(start_answer(" S "), Start::Asking);
        assert_eq!(start_answer(""), Start::No);
        assert_eq!(start_answer("c"), Start::Commands);
        assert_eq!(start_answer("\u{1b}/goal"), Start::Slash);
        assert_eq!(start_answer("also check the README"), Start::Change("also check the README".into()));
    }

    #[test]
    fn a_long_command_is_cut_until_asked_for() {
        let check = goal::Check { what: "It runs".into(), command: Some(format!("echo {}\x1b[2J", "x".repeat(200))), passed: false };
        let cut = check_lines(0, &check, COMMAND_CHARS);
        assert!(cut.starts_with("  1. It runs\n     $ echo xxx") && cut.ends_with('…'), "{cut}");
        let whole = check_lines(0, &check, usize::MAX);
        assert!(whole.ends_with("\\u{1b}[2J") && !whole.contains('\x1b'), "{whole}");
    }

    #[test]
    fn reached_is_said_only_when_rak_ran_the_checks() {
        let mut g = goal("GOAL CHECKS\n1. Tests pass — run: `make test`\n2. It reads well");
        g.begin();
        let (over, _, text) = report(&g, &Outcome::Done);
        assert!(!over && text.contains("before its checks were run"), "{text}");
        g.round(&[(0, false, "exit 1".into())]);
        let (over, _, text) = report(&g, &Outcome::Done);
        assert!(!over && text.contains("1 of 1 checks failed") && text.contains("1. Tests pass") && text.contains("go on"), "{text}");
        g.round(&[(0, true, "exit 0".into())]);
        let (over, _, text) = report(&g, &Outcome::Done);
        assert!(over && text.starts_with("✓ Goal reached: rak ran 1 check") && text.contains("look yourself: 2. It reads well"), "{text}");
        assert!(!report(&g, &Outcome::MaxTurns).0, "a pause is not the end, whatever passed before");
    }

    #[test]
    fn a_goal_without_commands_is_never_called_proven() {
        let mut g = goal("GOAL CHECKS\n1. It reads well");
        g.begin();
        g.round(&[]);
        let (over, _, text) = report(&g, &Outcome::Done);
        assert!(over && text.starts_with("The model says"), "{text}");
    }

    #[test]
    fn a_question_keeps_the_goal_and_waits() {
        let mut g = goal("GOAL CHECKS\n1. Tests pass — run: `make test`");
        g.begin();
        g.read_answer("NEEDS YOU: which port?");
        let (over, _, text) = report(&g, &Outcome::Done);
        assert!(!over && text.contains("waits for your answer") && !text.contains("stay as you agreed"), "{text}");
        // A change offered in prose is not recorded, and the person is told so.
        g.read_answer("NEEDS YOU: your call.\n(B) Change the checks: add 'starttls=false' to check 1.");
        let (over, _, text) = report(&g, &Outcome::Done);
        assert!(!over && text.contains("the checks stay as you agreed them"), "{text}");
        g.read_answer("NEEDS YOU: the Makefile has no test.\nCHECK 1: Tests pass — run: `python3 -m unittest`");
        let (over, _, text) = report(&g, &Outcome::Done);
        assert!(!over && text.contains("$ python3 -m unittest") && text.contains("y changes it"), "{text}");
    }

    #[test]
    fn checks_are_run_for_real_and_the_count_moves_the_limit() {
        let dir = std::env::temp_dir().join(format!("rak-goal-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let ctx = Ctx::new(&dir, false);
        let shared = Shared::default();
        *shared.goal.borrow_mut() = Some(goal("GOAL CHECKS\n1. a is there — run: `test -f a`\n2. true — run: `true`"));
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
        let (sh, stop) = (shell(&ctx), rak::interrupt::Stop::new());
        assert_eq!(shared.check(&sh, false, &ui, &stop), None, "no goal under way: nothing runs");
        shared.mode.set(Mode::Asking);
        let todo = TodoList::default();
        assert_eq!(shared.progress(&todo), Progress { finished: 0, open: 2 });
        let note = shared.check(&sh, false, &ui, &stop).unwrap();
        assert!(note.contains("1 of 2 failed") && note.contains("$ test -f a"), "{note}");
        assert_eq!(shared.progress(&todo), Progress { finished: 1, open: 1 });
        std::fs::write(dir.join("a"), "").unwrap();
        assert_eq!(shared.check(&sh, false, &ui, &stop), None);
        assert_eq!(shared.progress(&todo), Progress { finished: 2, open: 0 });
        let _ = std::fs::remove_dir_all(dir);
    }
}
