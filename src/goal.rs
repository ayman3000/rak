//! `/goal`: work held to a finish line. The model first says what must be
//! true for the goal to be reached, with a command that proves each check
//! where one can; the person agrees; and when the model says it is done, rak
//! runs those commands itself and sends back what fails. Here: the texts, the
//! reading of the checks, and what a round of them means. The chat's side is
//! in cli/goal_command.rs.

/// What a tool that would change something answers while the checks are not
/// agreed yet (`Agent::hold`).
pub const HOLD: &str = "Not run: the person has not agreed to the goal's checks yet, so nothing may change. Read what you \
                        need with the reading tools, then answer with GOAL CHECKS.";

/// How an answer starts when the work can't go on without the person.
pub const NEEDS_YOU: &str = "NEEDS YOU:";

/// Rounds of checks in a row with no more of them passing before rak stops
/// sending the model back.
pub const MAX_STUCK: usize = 3;

/// Where a goal stands when a request reaches its turn limit
/// (`Agent::goal_running`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Stage {
    /// No goal, or one nobody has agreed to run.
    #[default]
    No,
    /// The checks are being worked out. Nothing may change, so there is no
    /// work to measure: a few spans of reading, then the person is asked.
    Planning,
    /// Agreed and running: it carries on while the work moves.
    Working,
}

/// Spans of turns the checks may take before the person is asked (3 × 30 = 90
/// model calls in a chat). Reading a big project takes more than one span.
pub const PLANNING_SPANS: usize = 3;

/// Most checks kept from the model's list.
const MAX_CHECKS: usize = 24;

/// How much of a failing command's output the model gets back: its end.
const OUTPUT_CHARS: usize = 1_500;

/// Goes with the goal when its checks are to be worked out.
pub const PLANNING_NOTE: &str =
    "(From rak, not typed by the person:) This is a goal to be held to. Don't start on it yet: nothing may change \
     until the person agrees to how rak will know it is reached. Read what the goal names, and enough of the project, \
     without a todo list, then answer with only a line or two and this list:\n\nGOAL CHECKS\n1. What must be true, in \
     plain words — run: `a command that exits 0 only when it is true`\n2. …\n\nTogether the checks cover all the goal \
     asks for and nothing it doesn't. When it has phases or parts, each has a check of its own, and every command or \
     feature it names is tried by one. rak runs each command itself from the project folder, on one line, a few \
     minutes at most. The best one uses the thing as a person would and looks at what comes out: it gives the program \
     input in a temporary folder and fails when the output is wrong. What does not exist yet (a command's arguments, \
     a file's name) you decide now, in the check, and the work follows it. `--help`, a file being there, or a test \
     suite not yet written proves little. The commands must not change the project or leave files in it. Leave out \
     `run:` only where no command can tell. Don't ask the person to confirm the goal: the list is where they do. Only \
     when it could mean different things and nothing here tells which, ask one question instead, with no list.";

/// Goes back once with a list of checks, before the person sees it: a wrong
/// expected value stops the goal later, when nobody may be there to agree.
const REVIEW_NOTE: &str =
    "[goal] Before the person sees these, go through every command as if you ran it, step by step, from the goal's own \
     rules (read them again), and work out what it really prints: the order of rows, every count and total, every item of \
     each list, the exact text. A value you guessed stops the goal later, when the correct work fails your check. Then \
     answer with the whole GOAL CHECKS list again, in the same form, with what you corrected — the whole list even when \
     nothing changed.";

#[derive(Debug, Clone, PartialEq)]
pub struct Check {
    /// What must be true.
    pub what: String,
    /// The command that proves it: exit 0 means it holds. None: nothing but
    /// the model's word.
    pub command: Option<String>,
    pub passed: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Mode {
    /// No goal, or one that is paused.
    #[default]
    Off,
    /// The model works out the checks; nothing may change.
    Planning,
    /// Under way; edits and commands are asked about as usual.
    Asking,
    /// Under way; the person said yes to its edits and commands at the start.
    Unasked,
}

impl Mode {
    pub fn working(self) -> bool {
        matches!(self, Mode::Asking | Mode::Unasked)
    }
}

#[derive(Debug, Default)]
pub struct Goal {
    pub text: String,
    pub checks: Vec<Check>,
    /// The person said its edits and commands may run without asking.
    pub unasked: bool,
    /// The model's last answer asked the person something.
    pub waiting: bool,
    /// Input tokens spent on it so far.
    pub tokens: u64,
    /// The most checks that passed at once: with finished steps, the progress
    /// that lets a request go on past its limit.
    pub best: usize,
    stuck: usize,
    /// The model was asked about the checks no command can prove.
    asked_words: bool,
    /// The commands have run since the work last started.
    pub ran: bool,
    /// The model's latest answer while the checks are worked out.
    draft: String,
    /// Checks the model says are wrong, as it wants them: (place, new check).
    pub changes: Vec<(usize, Check)>,
    /// The model's answer talks of changing a check but gives none as
    /// `CHECK n:`, so nothing was recorded: the person is told the checks
    /// stand, and the model is asked for the corrected check in that form.
    pub unrecorded: bool,
    /// Its list was sent back once for being thin.
    sent_back: bool,
    /// Its list was sent back once to have each expected value worked out again.
    reviewed: bool,
    /// The last list of checks it gave, kept in case its next answer has none.
    listed: String,
    /// Times in a row the model asked for the same change to the checks.
    pub asked_again: usize,
    asked_for: Vec<(usize, Option<String>)>,
}

impl Goal {
    pub fn new(text: &str) -> Self {
        Goal { text: text.to_string(), ..Goal::default() }
    }

    /// The work starts, or goes on after a pause.
    pub fn begin(&mut self) {
        self.waiting = false;
        self.stuck = 0;
        self.asked_words = false;
        self.ran = false;
    }

    /// The checks with a command, numbered as the person sees them.
    pub fn commands(&self) -> Vec<(usize, String)> {
        self.checks.iter().enumerate().filter_map(|(i, c)| Some((i, c.command.clone()?))).collect()
    }

    pub fn passed(&self) -> usize {
        self.checks.iter().filter(|c| c.passed).count()
    }

    /// Checks with a command that have not passed.
    pub fn open(&self) -> usize {
        self.checks.iter().filter(|c| c.command.is_some() && !c.passed).count()
    }

    /// Whether an answer hands the work back to the person.
    pub fn read_answer(&mut self, text: &str) {
        self.waiting = text.lines().any(|l| l.trim_start_matches(['*', '#', '_', ' ']).to_uppercase().starts_with(NEEDS_YOU));
        self.changes = if self.waiting { parse_changes(text) } else { Vec::new() };
        self.changes.retain(|(i, new)| self.checks.get(*i).is_some_and(|old| old.command != new.command));
        self.unrecorded = self.waiting && self.changes.is_empty() && wants_check_change(text);
        let asks: Vec<(usize, Option<String>)> = self.changes.iter().map(|(i, c)| (*i, c.command.clone())).collect();
        self.asked_again = if !asks.is_empty() && asks == self.asked_for { self.asked_again + 1 } else { 0 };
        self.asked_for = asks;
    }

    /// A change to the checks waits for the person's yes.
    pub fn change_waits(&self) -> bool {
        self.waiting && !self.changes.is_empty()
    }

    /// The person agreed to the checks as the model corrected them.
    pub fn accept_changes(&mut self) {
        for (i, mut new) in std::mem::take(&mut self.changes) {
            if new.what.is_empty() {
                new.what = self.checks[i].what.clone();
            }
            self.checks[i] = new;
        }
        self.best = self.best.min(self.passed());
    }

    /// While the checks are worked out: the latest text of the model's.
    pub fn read_draft(&mut self, text: &str) {
        self.draft = text.to_string();
        if !parse_checks(text).is_empty() {
            self.listed = text.to_string();
        }
    }

    /// The checks in the model's answer; when it gave a list before and this
    /// answer has none ("they are all right"), the list it gave.
    pub fn drafted(&self, answer: &str) -> Vec<Check> {
        let checks = parse_checks(answer);
        if checks.is_empty() && self.reviewed {
            return parse_checks(&self.listed);
        }
        checks
    }

    /// Sends a thin list back, once; and a list with commands once more, to
    /// have what each one expects worked out again before the person agrees.
    pub fn draft_note(&mut self) -> Option<String> {
        let checks = parse_checks(&self.draft);
        let why = thin(&checks);
        if why.is_empty() || self.sent_back {
            if checks.iter().any(|c| c.command.is_some()) && !std::mem::replace(&mut self.reviewed, true) {
                return Some(REVIEW_NOTE.to_string());
            }
            return None;
        }
        self.sent_back = true;
        Some(format!(
            "[goal] These checks could pass with the goal not reached:\n- {}\nAnswer with the whole GOAL CHECKS list again, \
             stronger: a check for each phase or part, whose own command uses that part (every command and feature the goal \
             names) in a temporary folder and fails when what comes out is wrong.",
            why.join("\n- ")
        ))
    }

    /// One round of the commands: `results` holds, per command run, its check's
    /// place, whether it passed, and its output. What to tell the model; None
    /// when all pass, or when sending it back has stopped helping.
    pub fn round(&mut self, results: &[(usize, bool, String)]) -> Option<String> {
        for (i, passed, _) in results {
            self.checks[*i].passed = *passed;
        }
        self.ran = true;
        let passed = self.passed();
        if passed > self.best {
            (self.best, self.stuck) = (passed, 0);
        } else {
            self.stuck += 1;
        }
        let failing: Vec<&(usize, bool, String)> = results.iter().filter(|(_, ok, _)| !ok).collect();
        if failing.is_empty() {
            let words: Vec<String> = self.checks.iter().enumerate().filter(|(_, c)| c.command.is_none()).map(line_of).collect();
            if words.is_empty() || std::mem::replace(&mut self.asked_words, true) {
                return None;
            }
            return Some(format!(
                "[goal] rak can't prove these checks with a command:\n{}\nLook at each one now, not from memory. Fix what does \
                 not hold, then give your final answer and say for each what you saw.",
                words.join("\n")
            ));
        }
        if self.stuck >= MAX_STUCK {
            return None;
        }
        let failed: Vec<String> = failing
            .iter()
            .map(|(i, _, output)| {
                let check = &self.checks[*i];
                format!("{}. {}\n$ {}\n{}", i + 1, check.what, check.command.as_deref().unwrap_or(""), end_of(output, OUTPUT_CHARS))
            })
            .collect();
        Some(format!(
            "[goal] Not reached yet: rak ran the checks and {} of {} failed.\n\n{}\n\nFind the cause and fix the work, not the \
             check. {WRONG_CHECK}",
            failing.len(),
            results.len(),
            failed.join("\n\n")
        ))
    }

    /// The goal and its checks, for a summary of a long conversation to keep.
    pub fn kept(&self) -> String {
        format!("Goal: {}\nIts checks (rak runs the commands when you say it is done):\n{}", self.text, self.list())
    }

    fn list(&self) -> String {
        self.checks.iter().enumerate().map(line_of).collect::<Vec<_>>().join("\n")
    }

    /// Goes with the request that starts the work, or goes on with it.
    pub fn working_note(&self) -> String {
        format!(
            "(From rak, not typed by the person:) The person agreed to these checks:\n{}\nReach the goal: plan it with todo, \
             and carry on until every check holds, without stopping to report. When you give your final answer rak runs the \
             commands itself and sends back what fails, so run them yourself first. Never make a check pass without what it \
             stands for being true. {WRONG_CHECK} Don't push, publish, deploy, or send anything unless the goal says so. When you can't go on \
             without the person, answer starting with \"{NEEDS_YOU}\" and your question.",
            self.list()
        )
    }
}

fn line_of((i, check): (usize, &Check)) -> String {
    match &check.command {
        Some(command) => format!("{}. {} — run: `{command}`", i + 1, check.what),
        None => format!("{}. {}", i + 1, check.what),
    }
}

/// What the model does about a check that is itself wrong.
const WRONG_CHECK: &str = "When a check itself is wrong (its quoting, say), don't bend the work to fit it: answer starting with \
                           \"NEEDS YOU:\", say why in a sentence, and give the corrected check on its own line as `CHECK n: what \
                           must be true — run: ` and its command in backticks. The person decides.";

/// Goes to the model with the person's answer when its question talked of
/// changing a check without giving one rak could record (`Goal::unrecorded`).
pub const UNRECORDED_NOTE: &str = "(From rak, not typed by the person:) The checks are unchanged: rak still runs them as the                                    person agreed them. If the person's answer means a check must change, do no other work                                    first: answer starting with \"NEEDS YOU:\" and give each corrected check on its own line as                                    `CHECK n: what must be true — run: ` and its command in backticks. Only the person's yes                                    changes a check.";

/// Pure — unit-tested. Whether an answer that needs the person talks of
/// changing the checks themselves: a line that names a check and a word for
/// altering it. It reads the wording seen in testing, not every phrasing.
pub fn wants_check_change(answer: &str) -> bool {
    const ALTER: [&str; 20] = [
        "change",
        "changed",
        "changing",
        "amend",
        "amended",
        "corrected",
        "rewrite",
        "rewritten",
        "replace",
        "replaced",
        "adjust",
        "adjusted",
        "modify",
        "modified",
        "drop",
        "dropped",
        "relax",
        "relaxed",
        "loosen",
        "loosened",
    ];
    // Near each other, in either order: "amend the two checks", "check 2 must be changed".
    const NEAR: usize = 4;
    answer.lines().map(str::to_lowercase).any(|line| {
        let words: Vec<&str> = line.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
        let checks = words.iter().enumerate().filter(|(_, w)| matches!(**w, "check" | "checks")).map(|(i, _)| i);
        let alters: Vec<usize> = words.iter().enumerate().filter(|(_, w)| ALTER.contains(*w)).map(|(i, _)| i).collect();
        checks.into_iter().any(|c| alters.iter().any(|a| a.abs_diff(c) <= NEAR))
    })
}

/// `CHECK 5: what — run: ` and a command in backticks, in an answer that needs the person.
fn parse_changes(answer: &str) -> Vec<(usize, Check)> {
    let mut out: Vec<(usize, Check)> = Vec::new();
    for part in answer.split('\n') {
        let line = part.trim_start_matches(['*', '#', '-', '`', ' ']);
        let Some(rest) = line.get(..6).filter(|w| w.eq_ignore_ascii_case("check ")).map(|_| &line[6..]) else { continue };
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        let Ok(n) = rest[..digits].parse::<usize>() else { continue };
        let check = check_from(rest[digits..].trim_start_matches(['*', ':', '.', ' ']));
        if n > 0 && check.command.is_some() && !out.iter().any(|(i, _)| *i == n - 1) {
            out.push((n - 1, check));
        }
    }
    out
}

/// The last `max` characters, from the start of a line where there is one.
fn end_of(text: &str, max: usize) -> String {
    let text = text.trim();
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    let tail: String = text.chars().skip(count - max).collect();
    let from = tail.find('\n').map_or(0, |at| at + 1);
    format!("[…]\n{}", &tail[from..])
}

/// Whether a run_shell result is a command that ended well by itself.
pub fn exited_well(result: &str) -> bool {
    result.strip_prefix("exit 0").is_some_and(|rest| rest.is_empty() || rest.starts_with('\n') || rest.starts_with(". Processes"))
}

/// Why a list of checks proves less than it says, in plain words; empty when
/// nothing is seen. It knows the shapes seen in testing, not every weak check.
pub fn thin(checks: &[Check]) -> Vec<String> {
    let numbers = |test: &dyn Fn(&Check) -> bool| -> Vec<String> {
        checks.iter().enumerate().filter(|(_, c)| test(c)).map(|(i, _)| (i + 1).to_string()).collect()
    };
    let mut why = Vec::new();
    let mut say = |found: Vec<String>, one: &str, many: &str| match found.len() {
        0 => {}
        1 => why.push(format!("check {} {one}", found[0])),
        _ => why.push(format!("checks {} {many}", found.join(", "))),
    };
    let command = |c: &Check| c.command.clone().unwrap_or_default();
    let shared = |c: &Check| c.command.is_some() && checks.iter().filter(|other| other.command == c.command).count() > 1;
    say(numbers(&shared), "", "share one command, so it can't tell which of them holds");
    say(numbers(&|c| only_help(&command(c))), "only asks for --help", "only ask for --help");
    let only_there = |c: &Check| {
        let command = command(c);
        ["test -f ", "test -s ", "test -e ", "[ -f ", "[ -s ", "st_size", "is_file()", "os.path.exists"].iter().any(|s| command.contains(s))
            && !["subprocess", "&&", "|", "import json"].iter().any(|s| command.contains(s))
    };
    say(numbers(&only_there), "only looks whether a file is there", "only look whether a file is there");
    say(numbers(&|c| cannot_fail(&command(c))), "has nothing in it that can fail", "have nothing in them that can fail");
    say(
        numbers(&|c| doubled(&command(c))),
        "has doubled backslashes inside single quotes, where one is meant",
        "have doubled backslashes inside single quotes, where one is meant",
    );
    if checks.len() < 3 {
        say(numbers(&|c| c.what.matches(',').count() >= 4), "covers many things at once", "cover many things at once");
    }
    let suite = |c: &Check| ["unittest", "pytest", "npm test", "cargo test", "go test"].iter().any(|s| command(c).contains(s));
    let with_command = checks.iter().filter(|c| c.command.is_some()).count();
    if with_command == 1 && checks.iter().any(suite) {
        why.push("the only command runs a test suite, which proves no more than the tests in it".to_string());
    }
    why
}

/// A command whose every run of a program asks for `--help`. One that also
/// uses the program some other way (`add`, then `list`) is not this.
fn only_help(command: &str) -> bool {
    const BESIDE: [&str; 24] = [
        "grep", "egrep", "test", "[", "[[", "wc", "head", "tail", "echo", "printf", "exit", "true", "false", "for", "if", "while", "done",
        "fi", "awk", "sed", "sort", "tr", "cut", "mktemp",
    ];
    let mut runs = command.split([';', '|', '&', '\n']).filter_map(|part| {
        let mut part = part.trim();
        while let Some(rest) = ["do ", "then ", "else ", "{ ", "! ", "( "].iter().find_map(|w| part.strip_prefix(w)) {
            part = rest.trim_start();
        }
        // `h=$(prog --help)` and `[ "$(prog --version)" = … ]` run what is inside; `o=${s#*:}` runs nothing.
        let first = part.split_whitespace().next()?;
        let holds = first.contains('=') || matches!(first, "[" | "[[" | "test");
        match part.split_once("$(").filter(|_| holds) {
            Some((_, inside)) => part = inside.trim_start(),
            None if first.contains('=') => return None,
            None => {}
        }
        let first = part.split_whitespace().next()?;
        (!BESIDE.contains(&first)).then_some(part)
    });
    command.contains("--help") && runs.all(|part| part.contains("--help"))
}

/// `python3 -c '… "a\\\\nb" …'`: in single quotes the shell keeps both, so the
/// script looks for a backslash (the usual reason a check could never pass).
fn doubled(command: &str) -> bool {
    command.contains(" -c '") && ["\\\\n", "\\\\s", "\\\\\"", "\\\\w", "\\\\d", "\\\\t", "\\\\b"].iter().any(|s| command.contains(s))
}

/// A script that prints and never compares (`print("write this check later")`).
fn cannot_fail(command: &str) -> bool {
    let has = |words: &[&str]| words.iter().any(|w| command.contains(w));
    let command = command.trim();
    let script = has(&["python3 -c", "python -c", "node -e"]) || has(&["python3 -B -c", "python3 -"]) && command.contains(" -c ");
    let compares =
        has(&["assert", "exit(", "raise ", "SystemExit", "check=True", "check_call", "check_output", "throw", "unittest", "&&", "|"]);
    script && !compares || ["true", "...", "…"].contains(&command) || command.starts_with("echo ") && !has(&["|", "&&", ";"])
}

/// The checks in the model's answer: the numbered lines after the last
/// `GOAL CHECKS`, each up to the next number or an empty line.
pub fn parse_checks(answer: &str) -> Vec<Check> {
    let lines: Vec<&str> = answer.lines().collect();
    let Some(start) = lines.iter().rposition(|l| l.to_uppercase().contains("GOAL CHECKS")) else { return Vec::new() };
    let mut items: Vec<String> = Vec::new();
    let mut inside = false;
    for line in &lines[start + 1..] {
        let line = line.trim();
        if let Some(text) = numbered(line) {
            items.push(text.to_string());
            inside = true;
        } else if line.is_empty() {
            inside = false;
        } else if inside {
            let item = items.last_mut().unwrap();
            item.push('\n');
            item.push_str(line);
        }
    }
    items.truncate(MAX_CHECKS);
    items.iter().map(|item| check_from(item)).filter(|c| !c.what.is_empty()).collect()
}

/// `2. text` or `2) text`: the text.
fn numbered(line: &str) -> Option<&str> {
    let line = line.trim_start_matches(['*', '-', ' ']);
    let digits = line.chars().take_while(char::is_ascii_digit).count();
    let rest = line.get(digits..)?;
    (digits > 0 && digits < 3).then_some(())?;
    rest.strip_prefix(['.', ')']).map(str::trim)
}

fn check_from(item: &str) -> Check {
    // ASCII lowercase keeps every byte where it was.
    let lower = item.to_ascii_lowercase();
    // The first `run:` with a command in backticks after it. The letters can
    // also sit inside a command ("recur run:--until"), where they mean nothing.
    let marked = lower.match_indices("run:").find_map(|(at, _)| {
        let rest = &item[at + 4..];
        let open = rest.find('`')?;
        rest[..open].chars().all(|c| c == '*' || c == '_' || c.is_whitespace()).then_some(())?;
        let command = rest.get(open..rest.rfind('`')?)?.trim_matches('`').trim();
        (!command.is_empty()).then(|| (at, command.to_string()))
    });
    // Some models leave the word out: "… — `python3 -c …`".
    let (at, command) = match marked.or_else(|| command_at_end(item)) {
        Some((at, command)) => (Some(at), Some(command)),
        // "… — run: no command can tell": the words end where `run:` starts.
        None => (lower.find("run:"), None),
    };
    // "… — run: no command can tell" is a check without a command.
    let what = match at {
        Some(at) if at > 0 => &item[..at],
        _ => item,
    };
    let what = what.replace("**", "").split_whitespace().collect::<Vec<_>>().join(" ");
    let what = what.strip_prefix("What must be true:").unwrap_or(&what);
    Check { what: what.trim_matches(['*', '—', '–', '-', ' ', '(', ':']).to_string(), command, passed: false }
}

/// A command in backticks that ends a check after a dash or colon, without
/// `run:` before it; one word there (`README.md`) is a name, not a command.
fn command_at_end(item: &str) -> Option<(usize, String)> {
    let body = item.trim_end_matches(['.', ' ', '\n']).strip_suffix('`')?;
    let open = body.rfind('`')?;
    let command = body[open + 1..].trim();
    let before = body[..open].trim_end();
    (command.contains(' ') && before.ends_with(['—', '–', '-', ':'])).then(|| (open, command.to_string()))
}

/// "go on", "continue": what a person types to pick a paused goal up again.
pub fn says_go_on(text: &str) -> bool {
    let text = text.trim().trim_end_matches(['.', '!']).to_lowercase();
    matches!(text.as_str(), "go on" | "continue" | "carry on" | "keep going" | "go" | "resume")
}

#[cfg(test)]
mod tests {
    use super::*;

    const ANSWER: &str = "I read PLAN.md.\n\n**GOAL CHECKS**\n1. The tests pass — run: `python3 -m unittest`\n2. `list` shows what was \
                          added — **run:** `test \"$(python3 cli.py list | wc -l)\" -gt 0`\n3) The README explains every command\n\nShall I \
                          start? Say `yes`.";

    fn goal() -> Goal {
        Goal { checks: parse_checks(ANSWER), ..Goal::new("build it") }
    }

    #[test]
    fn talk_of_changing_a_check_without_one_given_is_noticed() {
        // The answer seen on a real run: the change offered in prose.
        let prose = "NEEDS YOU: Your call.\n(A) Code, which I have already built.\n(B) Change the checks: add 'starttls=false' \
                     to check 2 and check 4.";
        assert!(wants_check_change(prose));
        assert!(wants_check_change("or leave it out and amend the two checks with starttls = false"));
        assert!(wants_check_change("Check 2 must be changed: its sink speaks no TLS."));
        assert!(!wants_check_change("NEEDS YOU: check 3 fails because the port is taken. Which port may I use?"));
        assert!(!wants_check_change("I checked the README and changed nothing else."));

        let mut goal = Goal::new("mail");
        goal.checks = vec![Check { what: "a".into(), command: Some("true".into()), passed: false }];
        goal.read_answer(prose);
        assert!(goal.waiting && goal.unrecorded && goal.changes.is_empty());
        goal.read_answer("NEEDS YOU: the check is wrong.\nCHECK 1: a — run: `false`");
        assert!(!goal.unrecorded && goal.changes.len() == 1, "a check given in the form is recorded, so nothing to say");
        goal.read_answer("All done.");
        assert!(!goal.unrecorded);
    }

    #[test]
    fn the_checks_are_read_with_their_commands_and_what_follows_is_left_out() {
        let checks = parse_checks(ANSWER);
        assert_eq!(checks.len(), 3);
        assert_eq!((checks[0].what.as_str(), checks[0].command.as_deref()), ("The tests pass", Some("python3 -m unittest")));
        assert_eq!(checks[1].what, "`list` shows what was added");
        assert_eq!(checks[1].command.as_deref(), Some("test \"$(python3 cli.py list | wc -l)\" -gt 0"));
        assert_eq!((checks[2].what.as_str(), checks[2].command.as_deref()), ("The README explains every command", None));
    }

    #[test]
    fn a_command_on_the_next_line_belongs_to_its_check_and_no_list_means_no_checks() {
        let checks = parse_checks("GOAL CHECKS\n1. It builds\n   run: `cargo build`\n\n2. It runs — run: ``echo `date` ``");
        assert_eq!(checks[0].command.as_deref(), Some("cargo build"));
        assert_eq!(checks[1].command.as_deref(), Some("echo `date`"));
        assert!(parse_checks("Which database do you want?\n1. SQLite\n2. Postgres").is_empty());
        assert_eq!(parse_checks("GOAL CHECKS\n1. Run: the marathon is documented")[0].command, None, "no backticks, no command");
        let none = &parse_checks("GOAL CHECKS\n1. It reads well — run: no command can tell")[0];
        assert_eq!((none.what.as_str(), none.command.as_deref()), ("It reads well", None));
    }

    #[test]
    fn a_command_is_read_without_the_word_run() {
        let checks = parse_checks(
            "GOAL CHECKS\n1. The `report` command works — `python3 cli.py report`\n2. All of it is in — `README.md`\n3. Say `a b` twice",
        );
        assert_eq!((checks[0].what.as_str(), checks[0].command.as_deref()), ("The `report` command works", Some("python3 cli.py report")));
        assert_eq!(checks[1].command, None, "a name");
        assert_eq!(checks[2].command, None, "in the middle of the words");
    }

    #[test]
    fn the_same_change_asked_again_is_counted() {
        let mut goal = goal();
        let ask = "NEEDS YOU: check 1 expects the wrong count.\nCHECK 1: five rows — run: `test 5 -eq 5`";
        goal.read_answer(ask);
        assert!(goal.change_waits());
        assert_eq!(goal.asked_again, 0);
        goal.read_answer(ask);
        goal.read_answer(ask);
        assert_eq!(goal.asked_again, 2);
        goal.read_answer("NEEDS YOU: check 1 expects the wrong count.\nCHECK 1: six rows — run: `test 6 -eq 6`");
        assert_eq!(goal.asked_again, 0, "another change is a new question");
    }

    #[test]
    fn run_inside_a_command_is_not_the_word_that_starts_one() {
        let checks = parse_checks(
            "GOAL CHECKS\n1. Help names every option **with a description**:\n`for s in \"recur run:--until\" \"balance:--at\"; do \
             python3 -m ledger ${s%%:*} --help | grep -q -- \"${s#*:}\" || exit 1; done`\n\n2. Sums — run: `python3 -m ledger run: x`",
        );
        assert_eq!(checks[0].what, "Help names every option with a description");
        assert!(checks[0].command.as_deref().is_some_and(|c| c.starts_with("for s in") && c.ends_with("done")), "{:?}", checks[0]);
        assert_eq!(checks[1].command.as_deref(), Some("python3 -m ledger run: x"));
    }

    #[test]
    fn only_a_command_that_does_nothing_but_ask_for_help_is_called_that() {
        assert!(only_help("python3 cli.py budget --help"));
        assert!(only_help("python3 cli.py --help | grep -q usage && python3 cli.py add --help >/dev/null"));
        assert!(only_help("for c in add list; do h=$(python3 cli.py $c --help) || exit 1; echo \"$h\" | grep -qi usage; done"));
        let uses = "d=$(mktemp -d); python3 cli.py --db $d/l.db add 2026-03-01 5 food && python3 cli.py --help | grep -q add";
        assert!(!only_help(uses), "it also adds a row");
        assert!(!only_help("[ \"$(python3 cli.py --version)\" = \"cli 1.0.0\" ] && python3 cli.py --help >/dev/null"), "the version too");
        assert!(!only_help("python3 cli.py list"));
    }

    #[test]
    fn a_thin_list_is_sent_back_once_and_a_good_one_never() {
        let mut goal = Goal::new("build it");
        goal.read_draft("GOAL CHECKS\n1. Storage — run: `python3 -m unittest`\n2. Reports — run: `python3 -m unittest`\n3. Budgets — run: `python3 cli.py budget --help`");
        let note = goal.draft_note().unwrap();
        assert!(note.contains("checks 1, 2 share one command") && note.contains("check 3 only asks for --help"), "{note}");
        goal.read_draft("GOAL CHECKS\n1. Storage — run: `python3 -m unittest`\n2. Budgets — run: `python3 cli.py budget --help`");
        assert!(goal.draft_note().is_some_and(|n| n.contains("as if you ran it")), "then gone through once, thin or not");
        assert_eq!(goal.draft_note(), None, "once");
        let mut fine = Goal::new("build it");
        let list = "GOAL CHECKS\n1. Sums — run: `python3 -c 'import s; assert s.f(1) == 2'`";
        fine.read_draft(list);
        assert!(fine.draft_note().is_some_and(|n| n.contains("as if you ran it")), "a good list is gone through once");
        fine.read_draft("I went through it: nothing to correct.");
        assert_eq!(fine.draft_note(), None, "once");
        assert_eq!(fine.drafted("I went through it: nothing to correct.").len(), 1, "the list it gave stands");
        let one = parse_checks("GOAL CHECKS\n1. All 12 features — run: `python3 -m unittest discover`\n2. The README is good");
        assert_eq!(thin(&one).len(), 1);
        let later = parse_checks("GOAL CHECKS\n1. Budgets — run: `python3 -c 'import budget; print(\"define a check later\")'`\n2. Sums — run: `python3 -c 'import s; assert s.f(1) == 2'`");
        assert_eq!(thin(&later), ["check 1 has nothing in it that can fail"]);
        let there = parse_checks("GOAL CHECKS\n1. README — run: `test -s README.md`");
        assert_eq!(thin(&there), ["check 1 only looks whether a file is there"]);
        let good = parse_checks(ANSWER);
        assert!(thin(&good).is_empty(), "{:?}", thin(&good));
        let mut asks = Goal::new("better");
        asks.read_draft("Which part?");
        assert_eq!(asks.draft_note(), None);
    }

    #[test]
    fn failing_checks_go_back_with_their_output_and_passing_ones_end_it() {
        let mut goal = goal();
        goal.begin();
        assert_eq!(goal.open(), 2);
        let note = goal.round(&[(0, false, "exit 1\nImportError: cli".into()), (1, true, "exit 0".into())]).unwrap();
        assert!(note.contains("1 of 2 failed") && note.contains("1. The tests pass") && note.contains("ImportError"), "{note}");
        assert!(!note.contains("`list` shows"), "a passing check is not repeated: {note}");
        assert_eq!((goal.best, goal.open()), (1, 1));
        // All commands pass: the one without a command is asked about once.
        let all = [(0, true, "exit 0".to_string()), (1, true, "exit 0".to_string())];
        let note = goal.round(&all).unwrap();
        assert!(note.contains("3. The README explains") && !note.contains("The tests pass"), "{note}");
        assert_eq!(goal.round(&all), None);
        assert_eq!(goal.open(), 0);
    }

    #[test]
    fn it_stops_sending_the_model_back_when_no_more_checks_pass() {
        let mut goal = goal();
        goal.begin();
        let fail = [(0, false, "exit 1".to_string()), (1, false, "exit 1".to_string())];
        let one = [(0, false, "exit 1".to_string()), (1, true, "exit 0".to_string())];
        assert!(goal.round(&fail).is_some());
        assert!(goal.round(&fail).is_some());
        assert!(goal.round(&one).is_some(), "one more passes: the count starts again");
        assert!(goal.round(&one).is_some());
        assert!(goal.round(&one).is_some());
        assert_eq!(goal.round(&one), None);
        // Picked up again by the person, it gets its rounds back.
        goal.begin();
        assert!(goal.round(&one).is_some());
    }

    #[test]
    fn an_answer_that_needs_the_person_is_seen() {
        let mut goal = goal();
        goal.read_answer("Phase 1 works.\n**NEEDS YOU:** which currency?");
        assert!(goal.waiting);
        goal.read_answer("All done, it needs you: nothing.");
        assert!(!goal.waiting);
    }

    #[test]
    fn a_wrong_check_is_changed_only_when_the_person_agrees() {
        let mut goal = goal();
        goal.begin();
        goal.round(&[(0, true, "exit 0".into()), (1, false, "exit 1".into())]);
        goal.read_answer(
            "NEEDS YOU: check 2 looks for a backslash.\n**CHECK 2:** `list` shows it — run: `python3 cli.py list | grep -q food`",
        );
        assert_eq!(goal.changes.len(), 1);
        assert!(goal.checks[1].command.as_deref().unwrap().contains("wc -l"), "not before the person agrees");
        goal.accept_changes();
        assert_eq!(goal.checks[1].command.as_deref(), Some("python3 cli.py list | grep -q food"));
        assert!(goal.changes.is_empty() && !goal.checks[1].passed && goal.checks[0].passed);
        goal.read_answer("NEEDS YOU: CHECK 9: x — run: `true`\nCHECK 9: x — run: `true`");
        assert!(goal.changes.is_empty(), "no such check");
        goal.read_answer("CHECK 1: easier — run: `true`");
        assert!(goal.changes.is_empty(), "only in an answer that asks the person");
    }

    #[test]
    fn doubled_backslashes_in_single_quotes_are_seen() {
        let bad = parse_checks(
            r#"GOAL CHECKS
1. **Import:** bad rows are reported — run: `python3 -c 'p.write_text("a\\nb"); assert x'`
2. What must be true: it runs — run: `python3 -c 'print("a\nb"); assert x'`"#,
        );
        assert_eq!((bad[0].what.as_str(), bad[1].what.as_str()), ("Import: bad rows are reported", "it runs"));
        assert_eq!(thin(&bad), ["check 1 has doubled backslashes inside single quotes, where one is meant"]);
    }

    #[test]
    fn only_a_clean_exit_counts() {
        assert!(exited_well("exit 0") && exited_well("exit 0\nok"));
        assert!(!exited_well("exit 1\nexit 0") && !exited_well("exit 0. Killed after 600 s") && !exited_well("Stopped by the user"));
    }

    #[test]
    fn a_long_output_keeps_its_end() {
        let text = (0..1000).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
        let end = end_of(&text, 100);
        assert!(end.starts_with("[…]\nline 9") && end.ends_with("line 999") && end.len() < 120, "{end}");
        assert_eq!(end_of("short", 100), "short");
    }

    #[test]
    fn go_on_is_only_go_on() {
        assert!(says_go_on("Go on.") && says_go_on("continue"));
        assert!(!says_go_on("go on with the README instead"));
    }
}
