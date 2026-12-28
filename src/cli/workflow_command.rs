//! `rak workflow FILE`: runs a workflow file (src/workflow.rs) the way Naseem
//! runs it — every step in one conversation, each on its own model, named
//! results passed on by name, a loop checked against its finish line after
//! each round, and "(ask me first)" steps waiting for the person's OK.
//!
//! The file is checked before anything runs: a typo, a model rak can't
//! reach or a missing folder stops it at the start, not halfway.

use super::args::{parse_args, usage_error, Options};
use super::session::{backend, make_provider, run_one, Session};
use super::settings::{config_dir, key};
use super::style::{paint, Style};
use rak::agent::Outcome;
use rak::interrupt::Stop;
use rak::workflow::{self, Place, Problem, Step, Workflow};
use serde_json::{json, Value};
use std::io::{BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

const HELP: &str = "\
rak workflow FILE [OPTIONS]    run a workflow file, as Naseem writes it
rak workflow list              the workflows here and everywhere, and their schedules

A workflow is a Markdown file: a name (# …), header lines (Model:, Folder:,
Send to:, Quiet:, …) and numbered steps. Each step runs in turn in one
conversation, on its own model when it names one ((model: …)); `→ name`
passes its result on to the steps that name it; \"Repeat until … (at most
3 rounds, 1 hours)\" repeats its a., b. steps until the finish line is true;
\"(ask me first)\" shows the step's draft and waits for your OK.

      --check           check the file and its models, run nothing
      --dry-run         also print each step's model and message, run nothing
      --continue        go on with the last run that stopped, from its step
      --step LABEL      run one step alone (a test: no run is recorded)
      --use MODEL=PROVIDER   run MODEL on PROVIDER (repeatable), when rak
                        can't tell which provider has it
      --schedule        start it by itself at its When: time (a launchd job on
                        macOS, crontab elsewhere), with -y; again to update it
      --unschedule      take that schedule away
  Any other rak option applies to every step: -y, --max-calls, --time-limit,
  --log FILE, -q, --no-mcp, …  Without -y, a step asks before each change as
  a one-off run does; a run nobody watches needs -y.

When: is used by --schedule: \"every day 08:00 and 18:00\", \"weekdays 07:30\",
\"every Monday 09:00\", \"every hour\", \"on launch\", \"when a file appears in DIR\",
in this computer's time. A scheduled run approves its steps' changes (-y);
\"(ask me first)\" steps still wait for you. Loop costs ($) are not counted.
In a chat, ask rak to make, change, schedule or remove a workflow: it writes
the file with you and asks before saving. Runs are kept in
~/.config/rak/workflow-runs/.";

/// What `rak workflow` hands the session to run.
pub struct Plan {
    pub file: PathBuf,
    pub wf: Workflow,
    /// Each model name in the file: (provider, model id).
    pub models: Vec<(String, (String, String))>,
    /// Continue: the step to start at, and the results so far.
    pub start_at: Option<String>,
    pub carry: Vec<(String, String)>,
    /// A test of one step.
    pub only_step: Option<String>,
    /// Started by its schedule: a run that stops says so on the Mac even
    /// without `Send to: Mac`.
    pub scheduled: bool,
}

impl Plan {
    fn model_of(&self, s: &Step) -> Option<&(String, String)> {
        let name = s.model.as_ref().or(self.wf.model.as_ref())?;
        self.models.iter().find(|(n, _)| n == name).map(|(_, m)| m)
    }
}

fn expand(path: &str) -> PathBuf {
    match path.strip_prefix("~/") {
        Some(rest) => PathBuf::from(super::settings::home()).join(rest),
        None if path == "~" => PathBuf::from(super::settings::home()),
        None => PathBuf::from(path),
    }
}

fn fail(message: &str) -> ! {
    eprintln!("rak: {message}");
    std::process::exit(2);
}

/// `rak workflow …`: checks the file, finds its models, then runs it in a
/// session (`execute`).
pub fn run(args: &[String]) -> ! {
    if matches!(args.first().map(String::as_str), Some("list" | "--list")) {
        list_command();
    }
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help" | "help") {
        println!("{HELP}");
        std::process::exit(if args.is_empty() { 2 } else { 0 });
    }
    let file = PathBuf::from(&args[0]);
    let (mut check_only, mut dry_run, mut cont) = (false, false, false);
    let (mut schedule_it, mut unschedule_it, mut scheduled) = (false, false, false);
    let (mut only_step, mut uses, mut rest) = (None, Vec::new(), Vec::new());
    let mut i = 1;
    while i < args.len() {
        let value = |i: usize| args.get(i + 1).cloned().unwrap_or_else(|| usage_error(&format!("{} needs a value", args[i])));
        match args[i].as_str() {
            "--check" => check_only = true,
            "--dry-run" => dry_run = true,
            "--continue" => cont = true,
            "--schedule" => schedule_it = true,
            "--scheduled" => scheduled = true,
            "--unschedule" => unschedule_it = true,
            "--step" => {
                only_step = Some(value(i));
                i += 1;
            }
            "--use" => {
                let v = value(i);
                let Some((model, provider)) = v.split_once('=') else { usage_error("--use takes MODEL=PROVIDER") };
                if rak::providers::find(provider.trim()).is_none() {
                    usage_error(&format!("--use: no provider named {}; known: {}", provider.trim(), rak::providers::names()));
                }
                uses.push((model.trim().to_string(), provider.trim().to_string()));
                i += 1;
            }
            _ => rest.push(args[i].clone()),
        }
        i += 1;
    }
    let text = std::fs::read_to_string(&file).unwrap_or_else(|e| fail(&format!("can't read {}: {e}", file.display())));
    let file = std::fs::canonicalize(&file).unwrap_or(file);
    if unschedule_it {
        match unschedule(&file) {
            Ok(true) => println!("{} is no longer scheduled.", file.display()),
            Ok(false) => println!("{} wasn't scheduled.", file.display()),
            Err(why) => fail(&format!("can't unschedule {}: {why}", file.display())),
        }
        std::process::exit(0);
    }
    let (wf, parsed) = workflow::parse(&text);
    let folder_ok = |f: &str| expand(f).is_dir();
    let problems = workflow::check(&wf, parsed.clone(), &|_| true, &folder_ok);
    if !problems.is_empty() {
        report_problems(&file, &problems);
    }
    if let Some(label) = &only_step {
        if !wf.all_steps().iter().any(|s| &s.label == label) {
            fail(&format!("no step {label} in {}", file.display()));
        }
    }

    let mut o = parse_args(rest);
    if o.task.is_some() {
        usage_error("rak workflow takes the file, then options; the steps are the requests");
    }
    if o.cwd.is_none() {
        o.cwd = wf.folders.first().map(|f| expand(f));
    }
    let cwd = o.cwd.clone().unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    o.add_dirs.extend(wf.folders.iter().skip(1).map(|f| expand(f).to_string_lossy().into_owned()));
    // A step's chat is lean, as Naseem's: no notes, no remembered facts, no guesses.
    o.no_notes = true;
    o.no_memory = true;
    o.no_suggest = true;
    o.task = Some(format!("workflow {}", wf.name));
    // The global key file and the environment; the folder's own .env only
    // in a folder rak was told to trust (as in any one-off run).
    super::settings::load_keys(&cwd, o.trust);

    let color = std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    let names: Vec<String> = {
        let mut names: Vec<String> = wf.all_steps().iter().filter_map(|s| s.model.clone()).collect();
        names.extend(wf.model.clone());
        names.sort();
        names.dedup();
        names
    };
    let models = find_models(&o, &names, &uses, color);
    let model_ok = |m: &str| models.iter().any(|(n, _)| n == m);
    let problems = workflow::check(&wf, parsed, &model_ok, &folder_ok);
    if !problems.is_empty() {
        report_problems(&file, &problems);
    }

    let (mut start_at, mut carry) = (None, Vec::new());
    if cont {
        let runs = load_runs(&file);
        let Some(last) = runs.first().filter(|r| matches!(r["status"].as_str(), Some("stopped" | "failed" | "waiting"))) else {
            fail("no stopped run of this workflow to continue (its last run finished)");
        };
        start_at = last["stopped_at"].as_str().map(str::to_string);
        if let Some(results) = last["results"].as_object() {
            carry = results.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect();
        }
    }
    if schedule_it {
        match schedule(&file, &wf) {
            Ok(said) => {
                println!("{said}");
                std::process::exit(0);
            }
            Err(why) => fail(&format!("can't schedule {}: {why}", file.display())),
        }
    }
    let plan = Plan { file, wf, models, start_at, carry, only_step, scheduled };

    if check_only || dry_run {
        print_plan(&plan, dry_run, color);
        std::process::exit(0);
    }
    // The session starts on the first step's model.
    let first = plan.wf.steps.iter().find(|s| plan.start_at.as_ref().is_none_or(|l| &s.label == l)).and_then(|s| {
        let s = s.substeps.first().filter(|_| s.repeat.is_some()).unwrap_or(s);
        plan.model_of(s).cloned()
    });
    if let Some((provider, model)) = first {
        (o.provider, o.model, o.provider_flag, o.model_flag) = (Some(provider), Some(model), true, true);
        o.base_url = None;
    }
    o.workflow = Some(Arc::new(plan));
    std::process::exit(super::session::run(o));
}

fn report_problems(file: &Path, problems: &[Problem]) -> ! {
    eprintln!("rak: {} can't run yet:", file.display());
    for p in problems {
        eprintln!("  {p}");
    }
    std::process::exit(2);
}

/// Each model name: (provider, model id). `--use` first; then the model
/// picked last for a provider (no server asked); then each provider that is
/// set up, the default one first and a signed-in plan before a paid key, by
/// the models its server lists.
fn find_models(o: &Options, names: &[String], uses: &[(String, String)], color: bool) -> Vec<(String, (String, String))> {
    let mut found: Vec<(String, (String, String))> = Vec::new();
    let mut left: Vec<&String> = Vec::new();
    for name in names {
        if let Some((_, provider)) = uses.iter().find(|(m, _)| m == name) {
            found.push((name.clone(), (provider.clone(), name.clone())));
        } else if let Some(provider) = rak::providers::all()
            .iter()
            .filter(|p| super::settings::last_model(&p.name).as_deref() == Some(name.as_str()))
            .min_by_key(|p| !p.chatgpt)
        {
            found.push((name.clone(), (provider.name.clone(), name.clone())));
        } else {
            left.push(name);
        }
    }
    if left.is_empty() {
        return found;
    }
    let default = key("RAK_PROVIDER");
    let mut providers: Vec<&rak::providers::Provider> = rak::providers::all()
        .iter()
        .filter(|p| match (&p.key, p.chatgpt) {
            (_, true) => rak::chatgpt::auth::status().is_some(),
            (Some(k), _) => key(k).is_some(),
            // A local server: asked only when it is the default one.
            (None, _) => default.as_deref() == Some(p.name.as_str()),
        })
        .collect();
    // The default provider first; then a plan you're signed in to before a
    // key that is paid per token, for a model both have.
    providers.sort_by_key(|p| (default.as_deref() != Some(p.name.as_str()), !p.chatgpt));
    let stop = Stop::new();
    let mut lists: Vec<(String, Vec<String>)> = Vec::new();
    for p in providers {
        if left.iter().all(|n| workflow::resolve(n, &lists).is_some()) {
            break;
        }
        let mut po = o.clone();
        (po.provider, po.model, po.base_url) = (Some(p.name.clone()), None, None);
        let Ok(b) = backend(&po, None) else { continue };
        eprintln!("{}", paint(color, Style::Dim, &format!("rak: looking for the workflow's models at {}…", p.label)));
        if let Ok(models) = make_provider(&po, &b, "", &stop).list_models_quickly() {
            lists.push((p.name.clone(), models));
        }
    }
    for name in left {
        if let Some(m) = workflow::resolve(name, &lists) {
            found.push((name.clone(), m));
        }
    }
    found
}

fn print_plan(plan: &Plan, messages: bool, color: bool) {
    let wf = &plan.wf;
    println!("{}", paint(color, Style::Bold, &format!("{} — {}, ready to run", wf.name, super::output::plural(wf.steps.len(), "step"))));
    if let Some(when) = &wf.when {
        println!("{}", paint(color, Style::Dim, &format!("When: {when} (--schedule has the computer start it then)")));
    }
    for s in wf.all_steps() {
        let (title, _) = s.title_and_details();
        let model = plan.model_of(s).map(|(p, m)| format!("{m} at {p}")).unwrap_or_else(|| "-".into());
        let mut marks = Vec::new();
        if let Some(lp) = &s.repeat {
            let mut limits = Vec::new();
            limits.extend(lp.rounds.map(|r| format!("{r} rounds")));
            limits.extend(lp.hours.map(|h| format!("{h} hours")));
            marks.push(format!("repeats until: {} (at most {})", lp.finish, limits.join(", ")));
        }
        if s.ask_first {
            marks.push("asks you first".into());
        }
        if let Some(r) = &s.result {
            marks.push(format!("→ {r}"));
        }
        let indent = if s.label.chars().last().is_some_and(char::is_alphabetic) { "    " } else { "  " };
        let head = if s.repeat.is_some() { String::new() } else { format!("  ·  {model}") };
        println!("{indent}{}. {title}{head}", s.label);
        if !marks.is_empty() {
            println!("{indent}   {}", paint(color, Style::Dim, &marks.join(" · ")));
        }
        if messages && s.repeat.is_none() {
            let place = Place { round: None, fresh_run: None, new_files: &[] };
            let names: Vec<(String, String)> =
                plan.wf.all_steps().iter().filter_map(|s| s.result.clone()).map(|r| (r.clone(), format!("({r} from its step)"))).collect();
            for line in workflow::message(wf, s, &names, &place).lines() {
                println!("{indent}   {}", paint(color, Style::Dim, &format!("| {line}")));
            }
        }
    }
}

// MARK: - The run

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Runs the plan's steps in this session. The exit code: 0 done, 1 stopped
/// or waiting for an OK.
pub fn execute(s: &mut Session, plan: &Plan) -> i32 {
    let wf = &plan.wf;
    let test = plan.only_step.is_some();
    let mut record = json!({
        "id": format!("{:x}", now_secs()), "file": plan.file.to_string_lossy(), "started": rak::routines::iso_now(),
        "status": "running", "steps": [], "results": {},
    });
    let mut results: Vec<(String, String)> = plan.carry.clone();
    let mut last_reply: Option<String> = None;
    let started = Instant::now();

    // `New files in:`: the files added since the last finished run. None: no run.
    let mut seen_after: Option<(PathBuf, Vec<String>)> = None;
    let mut new_files: Vec<String> = Vec::new();
    // A workflow that starts when a file appears works on the new files there.
    let watched = match wf.when.as_deref().map(workflow::schedule_of) {
        Some(Ok(workflow::Schedule::Folder(f))) => Some(f),
        _ => None,
    };
    if let (Some(dir), false) = (wf.new_files_in.as_deref().or(watched.as_deref()), test) {
        let folder = expand(dir);
        let mut now: Vec<String> = std::fs::read_dir(&folder)
            .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        now.sort();
        let seen_file = runs_file(&plan.file).map(|f| f.with_extension("seen.json"));
        let saved: Option<Vec<String>> = seen_file.as_ref().and_then(|f| serde_json::from_str(&std::fs::read_to_string(f).ok()?).ok());
        if saved.is_none() {
            if let Some(f) = &seen_file {
                let _ = std::fs::write(f, json!(now).to_string());
            }
        }
        let names = workflow::new_files(saved.as_deref(), &now);
        if names.is_empty() {
            say(s, Style::Dim, &format!("{}: no new files in {dir} since the last run — nothing to do.", wf.name));
            return 0;
        }
        new_files = names.iter().map(|n| folder.join(n).to_string_lossy().into_owned()).collect();
        if let Some(f) = seen_file {
            seen_after = Some((f, now));
        }
    }
    if !test {
        save_run(&plan.file, &record);
    }

    let first = plan.start_at.as_ref().and_then(|l| wf.steps.iter().position(|s| &s.label == l)).unwrap_or(0);
    let stamp = rak::notes::now_local();
    let mut runner = Runner { s: &mut *s, plan, record: &mut record, results: &mut results, last_reply: &mut last_reply, test };
    'steps: for (i, step) in wf.steps.iter().enumerate().skip(first) {
        if let Some(only) = &plan.only_step {
            if &step.label != only && !step.substeps.iter().any(|s| &s.label == only) {
                continue;
            }
        }
        let Some(lp) = &step.repeat else {
            let place =
                Place { round: None, fresh_run: (i == first && plan.start_at.is_none()).then_some(stamp.as_str()), new_files: &new_files };
            let mut msg = workflow::message(wf, step, runner.results, &place);
            if wf.quiet && i == wf.steps.len() - 1 {
                msg = format!("{msg}\n{}", workflow::QUIET_LINE);
            }
            if !runner.step(step, &step.label, &msg) {
                break 'steps;
            }
            continue;
        };
        // A loop: its sub-steps each round, then a check of the finish line on
        // disk; rounds and hours are hard limits.
        let loop_start = Instant::now();
        let mut round = 0;
        loop {
            if let Some(why) = workflow::stop_reason(round, lp, loop_start.elapsed()) {
                runner.stop("stopped", &step.label, &format!("Step {}: {why} --continue picks up where it stopped.", step.label));
                break 'steps;
            }
            round += 1;
            for sub in step.substeps.iter().filter(|sub| plan.only_step.as_ref().is_none_or(|o| o == &step.label || o == &sub.label)) {
                let place = Place { round: Some((round, lp.rounds.unwrap_or(0))), fresh_run: None, new_files: &new_files };
                let msg = workflow::message(wf, sub, runner.results, &place);
                if !runner.step(sub, &format!("{}·{round}", sub.label), &msg) {
                    break 'steps;
                }
            }
            let check = Step { label: step.label.clone(), text: lp.finish.clone(), model: None, line: step.line, ..Step::default() };
            let Some(verdict) = runner.one(&check, &format!("{}✓{round}", step.label), &workflow::finish_check(wf, lp, round), false)
            else {
                break 'steps;
            };
            if workflow::is_done(&verdict) {
                break;
            }
        }
    }

    if record["status"] == "running" {
        record["status"] = json!("done");
        if let Some(r) = record.as_object_mut() {
            r.remove("stopped_at");
        }
    }
    record["ended"] = json!(rak::routines::iso_now());
    record["results"] = Value::Object(results.iter().map(|(k, v)| (k.clone(), json!(v))).collect());
    let status = record["status"].as_str().unwrap_or("").to_string();
    if !test {
        save_run(&plan.file, &record);
        if status == "done" {
            if let Some((f, names)) = seen_after {
                let _ = std::fs::write(f, json!(names).to_string());
            }
        }
    }
    let secs = started.elapsed().as_secs();
    let took = if secs < 60 { format!("{secs} s") } else { format!("{} min", secs / 60) };
    let tokens: u64 = record["steps"].as_array().map(|steps| steps.iter().filter_map(|s| s["tokens"].as_u64()).sum()).unwrap_or(0);
    let note = record["note"].as_str().unwrap_or("").to_string();
    let file = plan.file.display().to_string();
    match status.as_str() {
        "done" => say(s, Style::Green, &format!("{} finished: {took}, {} tokens.", wf.name, rak::text::grouped(tokens))),
        _ => {
            say(s, Style::Yellow, &format!("{} {status}: {note}", wf.name));
            if !test {
                say(s, Style::Dim, &format!("To go on from there: rak workflow \"{file}\" --continue"));
            }
        }
    }
    if !test && !wf.send_to.is_empty() {
        deliver(s, wf, &status, &note, last_reply.as_deref());
    }
    // A scheduled run that stopped is said on the Mac, Send to or not.
    if plan.scheduled && status != "done" && !wf.send_to.iter().any(|c| c == "mac") && cfg!(target_os = "macos") {
        let _ = notify_mac(&wf.name, &delivery(&wf.name, &status, &note, None, false).unwrap_or_default());
    }
    i32::from(status != "done")
}

struct Runner<'a> {
    s: &'a mut Session,
    plan: &'a Plan,
    record: &'a mut Value,
    results: &'a mut Vec<(String, String)>,
    last_reply: &'a mut Option<String>,
    test: bool,
}

impl Runner<'_> {
    fn save(&self) {
        if !self.test {
            save_run(&self.plan.file, self.record);
        }
    }

    fn push_step(&mut self, entry: Value) {
        if let Some(steps) = self.record["steps"].as_array_mut() {
            steps.push(entry);
        }
    }

    fn stop(&mut self, status: &str, at: &str, note: &str) {
        self.record["status"] = json!(status);
        self.record["note"] = json!(note);
        // A loop's sub-step goes on from its loop.
        let top =
            self.plan.wf.steps.iter().find(|s| s.label == at || s.substeps.iter().any(|sub| sub.label == at)).map(|s| s.label.clone());
        self.record["stopped_at"] = json!(top.unwrap_or_else(|| at.to_string()));
        self.save();
    }

    /// One step (or a loop's sub-step, or a finish check) on its model.
    /// The reply, or None after recording why the run stops.
    fn one(&mut self, step: &Step, label: &str, message: &str, expect_result: bool) -> Option<String> {
        let model = self.plan.model_of(step).cloned();
        if let Some((provider, id)) = &model {
            if &self.s.model != id || self.s.backend.provider.as_deref() != Some(provider.as_str()) {
                let mut o = self.s.o.clone();
                (o.provider, o.model, o.base_url, o.provider_flag, o.model_flag) =
                    (Some(provider.clone()), Some(id.clone()), None, true, true);
                match backend(&o, Some(id)) {
                    Ok(b) => super::chat::put_backend(self.s, o, b, id),
                    Err(why) => {
                        self.stop("failed", label, &format!("Stopped at step {label}: can't use {id} at {provider}: {why}"));
                        return None;
                    }
                }
            }
        }
        let (title, _) = step.title_and_details();
        let short: String = title.chars().take(70).collect();
        let at = model.as_ref().map(|(p, m)| format!(" · {m} at {p}")).unwrap_or_default();
        say(self.s, Style::Bold, &format!("── step {label}: {short}{at}"));
        let started = rak::routines::iso_now();
        let before = self.s.agent.usage;
        let outcome = run_one(self.s, message);
        let usage = self.s.agent.usage;
        let tokens = (usage.input - before.input) + (usage.output - before.output);
        let mut entry = json!({ "label": label, "model": model.as_ref().map(|m| &m.1), "started": started,
            "ended": rak::routines::iso_now(), "tokens": tokens, "status": "done" });
        let reply = self.s.last_answer.clone();
        let failed = match &outcome {
            Outcome::Done => None,
            Outcome::MaxTurns => Some("it reached the turn limit".to_string()),
            Outcome::OverBudget => Some("it reached its token budget".to_string()),
            Outcome::Refused { tool } => Some(format!("{tool} was not approved")),
            Outcome::Loop => Some("the model kept repeating the same call".to_string()),
            Outcome::Stopped => Some("it was stopped".to_string()),
            Outcome::Failed(why) => Some(why.clone()),
        };
        if let Some(why) = failed {
            entry["status"] = json!("failed");
            entry["note"] = json!(why);
            self.push_step(entry);
            let status = if matches!(outcome, Outcome::Stopped) { "stopped" } else { "failed" };
            self.stop(status, label, &format!("Stopped at step {label}: {why}."));
            return None;
        }
        if expect_result {
            if let Some(name) = &step.result {
                let Some(value) = workflow::result_in(&reply) else {
                    entry["status"] = json!("failed");
                    entry["note"] = json!(format!("No result named “{name}” — the next steps would have nothing to use."));
                    self.push_step(entry);
                    self.stop("stopped", label, &format!("Stopped at step {label}: its result “{name}” was missing."));
                    return None;
                };
                self.results.retain(|(k, _)| k != name);
                self.results.push((name.clone(), value.clone()));
                self.record["results"][name] = json!(value);
            }
        }
        self.push_step(entry);
        self.save();
        *self.last_reply = Some(reply.clone());
        Some(reply)
    }

    /// A step; at "ask me first", its draft is shown and the run waits for
    /// approve (as is or edited) or reject (up to three drafts). With nobody
    /// at the terminal, the run stops before the step, waiting.
    fn step(&mut self, step: &Step, label: &str, message: &str) -> bool {
        if !step.ask_first {
            return self.one(step, label, message, true).is_some();
        }
        if !(std::io::stdin().is_terminal() && std::io::stderr().is_terminal()) {
            self.stop("waiting", label, &format!("Waiting for your OK at step {label}: continue in a terminal to see its draft."));
            return false;
        }
        let mut msg = message.to_string();
        for attempt in 1..=3 {
            let draft_label = if attempt == 1 { format!("{label}·draft") } else { format!("{label}·draft{attempt}") };
            let Some(draft) = self.one(step, &draft_label, &msg, false) else { return false };
            match ask_ok(self.s, &draft) {
                Decision::Approve(text) => {
                    return self.one(step, label, &workflow::approved(&text, step.result.as_deref()), true).is_some()
                }
                Decision::Reject(reason) => msg = workflow::rejected(&reason),
                Decision::Stop => {
                    self.stop("stopped", label, &format!("Stopped at step {label}: you stopped it at its draft."));
                    return false;
                }
            }
        }
        self.stop("stopped", label, &format!("Stopped at step {label}: three drafts were rejected."));
        false
    }
}

enum Decision {
    Approve(String),
    Reject(String),
    Stop,
}

/// The draft is on screen (the step's answer); asks what to do with it.
fn ask_ok(s: &Session, draft: &str) -> Decision {
    let color = s.ui.borrow().err_color;
    let paused = super::esc::pause();
    super::term::discard_typed_ahead();
    let read = |prompt: &str| -> String {
        eprint!("{}", paint(color, Style::Yellow, prompt));
        let _ = std::io::stderr().flush();
        let mut typed = String::new();
        let _ = std::io::stdin().lock().read_line(&mut typed);
        typed.trim().to_string()
    };
    let decision = loop {
        let typed = read("Your OK is needed. Approve this draft? [y]es, [e]dit, [n]o, [s]top › ");
        match typed.to_lowercase().as_str() {
            "y" | "yes" => break Decision::Approve(draft.to_string()),
            "e" | "edit" => match edit(draft) {
                Some(text) if text.trim() != draft.trim() => {
                    eprintln!("{}", paint(color, Style::Dim, "Approved with your edits."));
                    break Decision::Approve(text);
                }
                Some(_) => eprintln!("{}", paint(color, Style::Dim, "No change made; approve, edit, reject or stop.")),
                None => eprintln!("{}", paint(color, Style::Yellow, "Couldn't open an editor (set EDITOR).")),
            },
            "n" | "no" => break Decision::Reject(read("What should change? › ")),
            "s" | "stop" => break Decision::Stop,
            _ => {}
        }
    };
    drop(paused);
    decision
}

/// The draft in $VISUAL / $EDITOR (vi without either); the edited text.
fn edit(draft: &str) -> Option<String> {
    let file = std::env::temp_dir().join(format!("rak-workflow-draft-{}.md", std::process::id()));
    std::fs::write(&file, draft).ok()?;
    let editor = std::env::var("VISUAL").or_else(|_| std::env::var("EDITOR")).unwrap_or_else(|_| "vi".to_string());
    let ok =
        std::process::Command::new("sh").arg("-c").arg(format!("{editor} \"$1\"")).arg("sh").arg(&file).status().is_ok_and(|s| s.success());
    let text = std::fs::read_to_string(&file).ok();
    let _ = std::fs::remove_file(&file);
    text.filter(|_| ok)
}

fn say(s: &Session, style: Style, text: &str) {
    s.ui.borrow_mut().progress(Some(style), text);
}

// MARK: - Send to

/// Pure — unit-tested. What to send for a finished run, or None: a quiet
/// run that found nothing says nothing; a stopped one always says so.
pub fn delivery(name: &str, status: &str, note: &str, last_reply: Option<&str>, quiet: bool) -> Option<String> {
    match status {
        "done" => {
            if !workflow::needs_attention(last_reply, quiet) {
                return None;
            }
            let body = workflow::strip_marker(last_reply.unwrap_or(""));
            let head = if quiet { format!("Workflow “{name}” needs attention:") } else { format!("Workflow “{name}” finished:") };
            Some(if body.is_empty() { head } else { format!("{head}\n{}", body.chars().take(3500).collect::<String>()) })
        }
        "waiting" => Some(format!("Workflow “{name}” is waiting for your OK: {note}")),
        _ => Some(format!("Workflow “{name}” stopped:\n{}", if note.is_empty() { "It didn't finish." } else { note })),
    }
}

fn deliver(s: &Session, wf: &Workflow, status: &str, note: &str, last_reply: Option<&str>) {
    let Some(text) = delivery(&wf.name, status, note, last_reply, wf.quiet) else {
        say(s, Style::Dim, "Quiet: all clear, nothing sent.");
        return;
    };
    for channel in &wf.send_to {
        let result = match channel.as_str() {
            "mac" => notify_mac(&wf.name, &text),
            "telegram" => send_telegram(&text),
            _ => continue,
        };
        match result {
            Ok(()) => say(s, Style::Dim, &format!("Sent to {channel}.")),
            Err(why) => say(s, Style::Yellow, &format!("Couldn't send to {channel}: {why}")),
        }
    }
}

fn notify_mac(title: &str, text: &str) -> Result<(), String> {
    if !cfg!(target_os = "macos") {
        return Err("a Mac notification needs macOS".to_string());
    }
    // The text goes in as arguments, never into the script itself.
    let body: String = text.lines().skip(1).collect::<Vec<_>>().join(" ").chars().take(240).collect();
    let script = "on run argv\ndisplay notification (item 2 of argv) with title (item 1 of argv)\nend run";
    let status =
        std::process::Command::new("osascript").arg("-e").arg(script).arg(title).arg(if body.is_empty() { text } else { &body }).status();
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err("osascript refused the notification".to_string()),
        Err(e) => Err(format!("can't run osascript: {e}")),
    }
}

fn send_telegram(text: &str) -> Result<(), String> {
    let token = super::remote::token().ok_or("no Telegram bot is set up (rak telegram setup)")?;
    let pairing = super::remote::pairing_file()
        .and_then(|f| rak::remote::Pairing::load(&f))
        .ok_or("Telegram isn't paired yet (rak telegram setup)")?;
    let bot = super::remote::telegram(&token);
    bot.send(pairing.user_id, &rak::remote::format::to_html(text), &[]).map(|_| ()).map_err(|e| bot.redact(&e.to_string()))
}

// MARK: - The record of runs

/// The runs of one workflow file, newest first, by the file's path.
/// A short name for a workflow file, from its path.
fn fingerprint(file: &Path) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, file.to_string_lossy().as_bytes());
    digest.as_ref().iter().take(8).map(|b| format!("{b:02x}")).collect()
}

fn runs_file(file: &Path) -> Option<PathBuf> {
    config_dir().map(|d| d.join("workflow-runs").join(format!("{}.json", fingerprint(file))))
}

fn load_runs(file: &Path) -> Vec<Value> {
    runs_file(file).and_then(|f| serde_json::from_str::<Vec<Value>>(&std::fs::read_to_string(f).ok()?).ok()).unwrap_or_default()
}

/// Inserts or replaces a run; the newest 50 are kept.
fn save_run(file: &Path, run: &Value) {
    let Some(path) = runs_file(file) else { return };
    let mut all: Vec<Value> = load_runs(file).into_iter().filter(|r| r["id"] != run["id"]).collect();
    all.insert(0, run.clone());
    all.truncate(50);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(&path, serde_json::to_string_pretty(&all).unwrap_or_default());
}

// MARK: - Schedules

/// The time zone this computer's clock is in ("Africa/Cairo"), if known.
fn local_zone() -> Option<String> {
    if let Some(tz) = std::env::var("TZ").ok().filter(|t| !t.is_empty()) {
        return Some(tz.trim_start_matches(':').to_string());
    }
    let link = std::fs::read_link("/etc/localtime").ok()?;
    let text = link.to_string_lossy();
    text.split("zoneinfo/").nth(1).map(str::to_string)
}

fn schedules_file() -> Option<PathBuf> {
    config_dir().map(|d| d.join("workflow-runs").join("schedules.json"))
}

/// Every scheduled workflow: its key, file and When: line.
fn scheduled_list() -> Vec<(String, String, String)> {
    let Some(text) = schedules_file().and_then(|f| std::fs::read_to_string(f).ok()) else { return Vec::new() };
    let value: Value = serde_json::from_str(&text).unwrap_or_default();
    let mut out: Vec<(String, String, String)> = value
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v["file"].as_str().unwrap_or("").to_string(), v["when"].as_str().unwrap_or("").to_string()))
        .collect();
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}

fn set_scheduled(key: &str, entry: Option<Value>) {
    let Some(file) = schedules_file() else { return };
    if entry.is_none() && !file.exists() {
        return;
    }
    let mut all: Value = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}));
    if !all.is_object() {
        all = json!({});
    }
    match entry {
        Some(e) => all[key] = e,
        None => {
            all.as_object_mut().map(|o| o.remove(key));
        }
    }
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, serde_json::to_string_pretty(&all).unwrap_or_default());
}

fn label_for(key: &str) -> String {
    format!("com.rak.workflow.{key}")
}

fn launch_agent(key: &str) -> PathBuf {
    PathBuf::from(super::settings::home()).join("Library/LaunchAgents").join(format!("{}.plist", label_for(key)))
}

fn run_quietly(program: &str, args: &[&str], input: Option<&str>) -> Result<String, String> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(program)
        .args(args)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't run {program}: {e}"))?;
    if let (Some(text), Some(mut stdin)) = (input, child.stdin.take()) {
        let _ = stdin.write_all(text.as_bytes());
    }
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

/// Schedules a workflow by its When: line: a launchd job on macOS, crontab
/// lines elsewhere. Each start runs it with -y, quietly. What was done, in
/// a sentence.
pub fn schedule(file: &Path, wf: &Workflow) -> Result<String, String> {
    let when = wf.when.as_deref().ok_or("it has no When: line. Add one, e.g. “When: every day 08:00”.")?;
    let mut plan = workflow::schedule_of(when)?;
    if let Some(zone) = workflow::zone_in(when) {
        let here = local_zone();
        let same = here.as_deref() == Some(zone.as_str())
            || (matches!(zone.as_str(), "UTC" | "GMT") && matches!(here.as_deref(), Some("UTC" | "GMT" | "Etc/UTC")));
        if !same {
            return Err(format!(
                "its times are for {zone}, but this computer's clock is on {}. Write the times in this computer's time (and take {zone} out of the When: line).",
                here.as_deref().unwrap_or("another time zone")
            ));
        }
    }
    if let workflow::Schedule::Folder(f) = &plan {
        let folder = expand(f);
        if !folder.is_dir() {
            return Err(format!("the folder to watch, {f}, doesn't exist."));
        }
        plan = workflow::Schedule::Folder(folder.to_string_lossy().into_owned());
    }
    let exe = std::env::current_exe().and_then(std::fs::canonicalize).map_err(|e| format!("can't find rak itself: {e}"))?;
    let args: Vec<String> = [exe.to_string_lossy().as_ref(), "workflow", file.to_string_lossy().as_ref(), "-y", "-q", "--scheduled"]
        .iter()
        .map(|s| s.to_string())
        .collect();
    let folder = wf.folders.first().map(|f| expand(f)).filter(|f| f.is_dir()).unwrap_or_else(|| PathBuf::from(super::settings::home()));
    let path = std::env::var("PATH").unwrap_or_else(|_| "/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin".to_string());
    let key = fingerprint(file);
    let log_dir = config_dir().ok_or("no config folder")?.join("workflow-runs");
    let _ = std::fs::create_dir_all(&log_dir);
    let log = log_dir.join(format!("{key}.log")).to_string_lossy().into_owned();
    let folder = folder.to_string_lossy().into_owned();
    let how = if cfg!(target_os = "macos") {
        let extra: Vec<(String, String)> = ["XDG_CONFIG_HOME", "XDG_DATA_HOME", "OLLAMA_HOST"]
            .iter()
            .filter_map(|k| Some((k.to_string(), std::env::var(k).ok().filter(|v| !v.is_empty())?)))
            .collect();
        let plist = workflow::launchd_plist(&label_for(&key), &args, &folder, &path, &extra, &plan, &log);
        let file_path = launch_agent(&key);
        if let Some(dir) = file_path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let domain = format!("gui/{}", unsafe { libc::getuid() });
        let _ = run_quietly("launchctl", &["bootout", &format!("{domain}/{}", label_for(&key))], None);
        std::fs::write(&file_path, plist).map_err(|e| format!("can't write {}: {e}", file_path.display()))?;
        run_quietly("launchctl", &["bootstrap", &domain, &file_path.to_string_lossy()], None)
            .map_err(|e| format!("launchctl refused it: {e}"))?;
        format!("a launchd job ({})", label_for(&key))
    } else {
        let tag = format!("rak-workflow:{key}");
        let lines = workflow::cron_lines(&tag, &args, &folder, &path, &plan, &log)?;
        let old = run_quietly("crontab", &["-l"], None).unwrap_or_default();
        let mut kept: Vec<&str> = old.lines().filter(|l| !l.ends_with(&format!("# {tag}"))).collect();
        kept.extend(lines.iter().map(String::as_str));
        run_quietly("crontab", &["-"], Some(&(kept.join("\n") + "\n"))).map_err(|e| format!("crontab refused it: {e}"))?;
        "your crontab".to_string()
    };
    set_scheduled(&key, Some(json!({ "file": file.to_string_lossy(), "when": when })));
    Ok(format!(
        "Scheduled “{}”: {}, with {how}. Each run approves its steps' changes itself (-y); \"ask me first\" steps still wait for you. Its output goes to {log}.",
        wf.name,
        workflow::describe_schedule(&plan)
    ))
}

/// Takes a workflow's schedule away. Whether it had one.
pub fn unschedule(file: &Path) -> Result<bool, String> {
    let key = fingerprint(file);
    let listed = scheduled_list().iter().any(|(k, _, _)| k == &key);
    let mut found = listed;
    if cfg!(target_os = "macos") {
        let plist = launch_agent(&key);
        if plist.exists() {
            found = true;
            let domain = format!("gui/{}", unsafe { libc::getuid() });
            let _ = run_quietly("launchctl", &["bootout", &format!("{domain}/{}", label_for(&key))], None);
            std::fs::remove_file(&plist).map_err(|e| format!("can't remove {}: {e}", plist.display()))?;
        }
    } else {
        let tag = format!("# rak-workflow:{key}");
        let old = run_quietly("crontab", &["-l"], None).unwrap_or_default();
        if old.lines().any(|l| l.ends_with(&tag)) {
            found = true;
            let kept: Vec<&str> = old.lines().filter(|l| !l.ends_with(&tag)).collect();
            run_quietly("crontab", &["-"], Some(&(kept.join("\n") + "\n"))).map_err(|e| format!("crontab refused it: {e}"))?;
        }
    }
    set_scheduled(&key, None);
    Ok(found)
}

/// Where workflow files are kept: the project's (rak's own folder, and
/// Naseem's when the project has one), then every project's.
fn workflow_folders(project: &Path) -> Vec<(PathBuf, &'static str)> {
    let mut out = vec![(project.join(".rak/workflows"), "this project"), (project.join("naseem/workflows"), "this project (Naseem)")];
    if let Some(dir) = config_dir() {
        out.push((dir.join("workflows"), "every project"));
    }
    out.push((PathBuf::from(super::settings::home()).join("Naseem/Workflows"), "every project (Naseem)"));
    out
}

/// Every workflow file found, with where it is kept, its name, and its schedule if any.
fn known_workflows(project: &Path) -> Vec<(PathBuf, &'static str, String, Option<String>)> {
    let scheduled = scheduled_list();
    let mut out = Vec::new();
    for (dir, place) in workflow_folders(project) {
        let Ok(entries) = std::fs::read_dir(&dir) else { continue };
        let mut files: Vec<PathBuf> =
            entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x.eq_ignore_ascii_case("md"))).collect();
        files.sort();
        for f in files {
            let f = std::fs::canonicalize(&f).unwrap_or(f);
            let name = std::fs::read_to_string(&f).map(|t| workflow::parse(&t).0.name).unwrap_or_default();
            let when = scheduled.iter().find(|(k, _, _)| k == &fingerprint(&f)).map(|(_, _, w)| w.clone());
            out.push((f, place, name, when));
        }
    }
    // Scheduled ones kept somewhere else.
    for (_, file, when) in scheduled {
        let path = PathBuf::from(&file);
        if !out.iter().any(|(f, ..)| f == &path) {
            let name = std::fs::read_to_string(&path).map(|t| workflow::parse(&t).0.name).unwrap_or_else(|_| "(file missing)".to_string());
            out.push((path, "elsewhere", name, Some(when)));
        }
    }
    out
}

fn list_text(project: &Path) -> String {
    let all = known_workflows(project);
    if all.is_empty() {
        return "No workflows yet.".to_string();
    }
    all.iter()
        .map(|(f, place, name, when)| {
            let schedule = when.as_ref().map(|w| format!(" — scheduled: {w}")).unwrap_or_else(|| " — not scheduled".to_string());
            format!("- {name} ({place}){schedule}\n  {}", f.display())
        })
        .collect::<Vec<_>>()
        .join("\n")
}

fn list_command() -> ! {
    let here = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    println!("{}", list_text(&here));
    std::process::exit(0);
}

/// A workflow by its name, its file name or its path.
fn find_workflow(project: &Path, wanted: &str) -> Option<PathBuf> {
    let path = expand(wanted);
    if path.is_file() {
        return std::fs::canonicalize(&path).ok();
    }
    let w = wanted.trim().to_lowercase();
    known_workflows(project)
        .into_iter()
        .find(|(f, _, name, _)| name.to_lowercase() == w || f.file_stem().is_some_and(|s| s.to_string_lossy().to_lowercase() == w))
        .map(|(f, ..)| f)
}

// MARK: - The agent's tool

const GUIDE: &str = "Make a workflow with the user: a routine rak runs on its own (on a schedule, or with `rak workflow FILE`), kept as one Markdown file they can read and edit. Naseem reads the same file.

How to talk:
- Use the user's language for everything, the file's header words and steps included (English or Arabic).
- If their words already say what to do, when, and where results go, ask nothing: go straight to the summary.
- Fill in safe defaults and show them in the summary: the model (the cheapest one set up; a strong one only for steps that judge, analyse or write for others), the folder, and \"(ask me first)\" before anything that sends, deletes, moves, posts or pays.
- Ask only about real gaps you can't safely guess (who receives something, which files, a loop's finish line, a time they didn't give), ONE question at a time.

The summary, before saving: when it runs; each step in plain words with its model; where it stops to ask; the folder it works in; a loop's finish line and limits. Ask \"Is this right?\" Only when the user clearly agrees, call this tool with action \"save\" (it asks the user to approve the file).

The file:
```
# <name>
Summary: <one sentence on what it does>
When: <on request | every day 08:00 | every day 08:00 and 18:00 | weekdays 07:30 | every Monday 09:00 | every hour | on launch | when a file appears in ~/Downloads>
Model: <default model>
Folder: <the folder it works in>
New files in: <folder>   (optional: each run gets only the files added there since its last finished run)
Send to: <Mac, Telegram — only if they want the result as a notification or on their phone>
Quiet: yes   (with Send to: send only when something needs them)

1. **<short title, 2–5 words>** — <the step in plain words>. → <result_name, one word, if a later step uses it>
2. **<title>** — <step that uses result_name> (model: <stronger model>) → <name>
3. **<title>** — <step with a side effect> (ask me first)
4. Repeat until <a finish line checkable on disk> (at most <N> rounds, <H> hours):
   a. <sub-step>
   b. <sub-step>
```
Arabic header words: الوصف: · متى: · النموذج: · المجلد: · الملفات الجديدة في: · أرسل إلى: · بهدوء: · (النموذج: …) · (اسألني أولًا) · كرّر حتى … (بحد أقصى 3 جولة، 1 ساعة). Times: عند الطلب · كل يوم 08:00 · أيام العمل 07:30 · كل الاثنين 09:00 · كل ساعة.

Rules for the file:
- Use only models set up here (below). A result name has no spaces; pass results by name, never \"everything above\".
- Times are in this computer's local time; don't name a time zone.
- A loop needs a finish line checkable on disk and a limit (rounds and hours).
- Scheduled runs approve their own changes, so put \"(ask me first)\" before anything the user should see first.
- If \"save\" returns problems, fix them (ask the user only if you must) and save again.";

/// The agent's `workflow` tool: how to write one, the list, and saving,
/// removing and scheduling them (each of those asks the person first).
pub struct WorkflowTool {
    pub project: PathBuf,
    pub options: Options,
}

impl WorkflowTool {
    fn set_up_here(&self) -> String {
        let mut lines = vec!["Set up here (provider: the model last used there):".to_string()];
        for p in rak::providers::all() {
            let ready = match (&p.key, p.chatgpt) {
                (_, true) => rak::chatgpt::auth::status().is_some(),
                (Some(k), _) => key(k).is_some(),
                (None, _) => key("RAK_PROVIDER").as_deref() == Some(p.name.as_str()),
            };
            if ready {
                let last = super::settings::last_model(&p.name).unwrap_or_else(|| "(any of its models)".to_string());
                lines.push(format!("- {}: {last}", p.name));
            }
        }
        if let Some(zone) = local_zone() {
            lines.push(format!("This computer's clock: {zone}, now {}.", rak::notes::now_local()));
        }
        lines.join("\n")
    }

    fn save(&self, args: &Value) -> Result<String, String> {
        let md = args["markdown"].as_str().filter(|m| !m.trim().is_empty()).ok_or("markdown is required: the whole workflow file.")?;
        let (wf, parsed) = workflow::parse(md);
        let names: Vec<String> = {
            let mut n: Vec<String> = wf.all_steps().iter().filter_map(|s| s.model.clone()).chain(wf.model.clone()).collect();
            n.sort();
            n.dedup();
            n
        };
        let models = find_models(&self.options, &names, &[], false);
        let problems = workflow::check(&wf, parsed, &|m| models.iter().any(|(n, _)| n == m), &|f| expand(f).is_dir());
        if !problems.is_empty() {
            let list: Vec<String> = problems.iter().map(|p| format!("- {p}")).collect();
            return Err(format!("The file has problems — fix them (ask the user if you need to), then save again:\n{}", list.join("\n")));
        }
        let folder = if args["in_project"].as_bool() == Some(false) {
            config_dir().ok_or("no config folder")?.join("workflows")
        } else if self.project.join("naseem/workflows").is_dir() {
            self.project.join("naseem/workflows")
        } else {
            self.project.join(".rak/workflows")
        };
        let stem = rak::routines::file_safe(&wf.name);
        let stem = if stem.is_empty() { "workflow".to_string() } else { stem };
        let file = match args["replaces"].as_str().and_then(|r| find_workflow(&self.project, r)) {
            Some(existing) => existing,
            None => folder.join(format!("{stem}.md")),
        };
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|e| format!("can't make {}: {e}", dir.display()))?;
        }
        std::fs::write(&file, md).map_err(|e| format!("can't write {}: {e}", file.display()))?;
        let file = std::fs::canonicalize(&file).unwrap_or(file);
        let mut said = format!("Saved “{}” ({}) to {}.", wf.name, super::output::plural(wf.all_steps().len(), "step"), file.display());
        let wants_schedule = args["schedule"].as_bool() != Some(false);
        let has_time = wf.when.as_deref().is_some_and(|w| workflow::schedule_of(w).is_ok());
        if wants_schedule && has_time {
            match schedule(&file, &wf) {
                Ok(s) => said = format!("{said} {s}"),
                Err(why) => said = format!("{said} Not scheduled: {why}"),
            }
        } else if unschedule(&file).unwrap_or(false) {
            said = format!("{said} Its schedule was taken away.");
        } else {
            said = format!("{said} It runs when started: rak workflow \"{}\"", file.display());
        }
        Ok(said)
    }

    fn remove(&self, args: &Value) -> Result<String, String> {
        let wanted = args["name"].as_str().ok_or("name is required: the workflow's name, file name or path.")?;
        let file = find_workflow(&self.project, wanted)
            .ok_or_else(|| format!("No workflow named “{wanted}”. The list:\n{}", list_text(&self.project)))?;
        let was = unschedule(&file)?;
        // To the Trash when there is one: a removed workflow can come back.
        let trash = PathBuf::from(super::settings::home()).join(".Trash");
        let gone = if trash.is_dir() {
            let to = trash.join(file.file_name().unwrap_or_default());
            let to = if to.exists() {
                trash.join(format!("{}-{}", now_secs(), file.file_name().unwrap_or_default().to_string_lossy()))
            } else {
                to
            };
            std::fs::rename(&file, &to).map(|_| "moved to the Trash".to_string())
        } else {
            std::fs::remove_file(&file).map(|_| "deleted".to_string())
        }
        .map_err(|e| format!("can't remove {}: {e}", file.display()))?;
        Ok(format!("{} {gone}{}.", file.display(), if was { ", and its schedule taken away" } else { "" }))
    }
}

impl rak::tools::Tool for WorkflowTool {
    fn name(&self) -> &str {
        "workflow"
    }

    fn description(&self) -> &str {
        "Workflows: routines kept in a Markdown file that rak (and Naseem) run step by step, each step on its own model, on a schedule or when started. Use when the user wants something done on its own, on a schedule, when a file arrives, or as a repeatable multi-step job (\"every Monday…\", \"each morning…\", \"make a workflow/automation\"), or asks to list, change, schedule or remove workflows. action \"guide\" (call it first when making one) returns how to write the file and the models set up here; \"list\" shows the workflows and their schedules; \"save\" checks and saves `markdown` and schedules it by its When: line (schedule: false to only save; replaces: the name of the one it changes); \"remove\" takes `name` off its schedule and moves its file to the Trash; \"schedule\" / \"unschedule\" turn `name`'s schedule on or off. save, remove, schedule and unschedule ask the user first."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "action": { "type": "string", "enum": ["guide", "list", "save", "remove", "schedule", "unschedule"] },
                "markdown": { "type": "string", "description": "save: the whole workflow file." },
                "name": { "type": "string", "description": "remove, schedule, unschedule: the workflow's name, file name or path." },
                "replaces": { "type": "string", "description": "save: the name of the workflow this changes (its file is rewritten)." },
                "in_project": { "type": "boolean", "description": "save: keep it with this project (default) or, false, for every project." },
                "schedule": { "type": "boolean", "description": "save: schedule it by its When: line (default true)." }
            },
            "required": ["action"]
        })
    }

    fn needs_approval_for(&self, args: &Value) -> bool {
        !matches!(args["action"].as_str(), Some("guide" | "list"))
    }

    fn run(&self, args: &Value) -> rak::tools::ToolResult {
        let result = match args["action"].as_str().unwrap_or("") {
            "guide" => Ok(format!("{GUIDE}\n\n{}", self.set_up_here())),
            "list" => Ok(list_text(&self.project)),
            "save" => self.save(args),
            "remove" => self.remove(args),
            action @ ("schedule" | "unschedule") => (|| {
                let wanted = args["name"].as_str().ok_or("name is required")?;
                let file = find_workflow(&self.project, wanted).ok_or_else(|| format!("No workflow named “{wanted}”."))?;
                if action == "unschedule" {
                    return Ok(if unschedule(&file)? {
                        format!("“{wanted}” is no longer scheduled.")
                    } else {
                        format!("“{wanted}” wasn't scheduled.")
                    });
                }
                let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
                schedule(&file, &workflow::parse(&text).0)
            })(),
            other => Err(format!("Unknown action “{other}”: use guide, list, save, remove, schedule or unschedule.")),
        };
        match result {
            Ok(text) => rak::tools::ToolResult::ok(text),
            Err(why) => rak::tools::ToolResult::err(why),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quiet_run_tells_only_what_needs_attention_and_always_a_stop() {
        assert_eq!(delivery("W", "done", "", Some("fine\nALL CLEAR"), true), None);
        assert_eq!(delivery("W", "done", "", Some("bad file\nATTENTION"), true).unwrap(), "Workflow “W” needs attention:\nbad file");
        assert_eq!(delivery("W", "done", "", Some("report"), false).unwrap(), "Workflow “W” finished:\nreport");
        assert!(delivery("W", "stopped", "Stopped at step 2.", None, true).unwrap().contains("Stopped at step 2."));
        assert!(delivery("W", "waiting", "step 4", None, true).unwrap().contains("waiting for your OK"));
    }
}
