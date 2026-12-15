# Background Helpers Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** helpers that run in the background while the person keeps chatting, and a setting that puts helpers on their own model.

**Spec:** `docs/superpowers/specs/2026-12-15-background-helpers-design.md` (read it first; this plan implements it).

**Architecture:** `delegate` (src/delegate.rs) gains a `background` option. A background call starts a detached thread running the existing `run_helper` and returns at once. A new library type `HelperJobs` (src/helper_jobs.rs) records each job and its end. The chat loop (src/cli/chat.rs) learns about ended jobs through a new line-editor hook. It then hands their answers to the model as a request of their own, or adds them to the next request the person sends. Helpers get their own model through `RAK_HELPER_PROVIDER` / `RAK_HELPER_MODEL`. These are resolved the same way as the vision model and kept in the existing `helper_model` cell.

**Tech Stack:** Rust (std threads, mpsc, `Arc<Mutex>`), no new crates. Python 3 stdlib for the end-to-end check (bench/terminal/ptycheck.py).

## Global Constraints

- With `RAK_BACKGROUND_HELPERS=off` and no helper model, every request to the model is byte-identical to today's. With the option not offered, `delegate`'s schema and description are byte-identical to today's.
- One-off runs (`rak "task"`) and piped input never offer `background`.
- Background helpers are read-only: built with `make(None, …)`, `falls_back: false`. They never ask the person anything.
- Esc / Ctrl-C stop the current reply only; a background helper stops only through `/helpers stop` or quitting.
- The command is `/helpers`, not `/jobs`. `/jobs` already lists the servers run_shell started.
- Text the model receives, exactly:
  - `delivery_text`, one block per job, joined by `\n\n---\n\n`:
    - `Background helper N ("<label>") finished. Its answer:\n\n<answer>`
    - `Background helper N ("<label>") failed: <why>`
    - `Background helper N ("<label>") was stopped by the person before it finished.`
  - Then `\n\n(This message is from rak, not typed by the person. Tell them briefly what came back and anything they need to decide. Don't redo the work.)`
  - If any are still running, `\n` and the running note:
    `(Background helpers still running: 2 "<label>", 3 "<label>". Their answers arrive on their own; don't wait for them.)`
  - When the result goes with a typed request: `(Also, from rak, not typed by the person:)\n<delivery_text>`
- Tool result when started: `Started helper N in the background ("<label>"). Its answer will arrive as a message of its own; don't wait or check on it. Tell the person it has started.`
- Plain words in every message; each one says what to do next.
- TDD: every behaviour change gets a test written first and seen failing.
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test` must be clean before each commit. No new crates.
- Commit messages end with `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## File Structure

| File | Change |
|---|---|
| `src/helper_jobs.rs` | **new**: `HelperJobs`, `Ended`, `JobOutcome`, `JobView`; pure texts `delivery_text`, `running_note`, `finished_line`, `delivery_title` |
| `src/lib.rs` | `pub mod helper_jobs;` |
| `src/delegate.rs` | `Host::make` takes `stop: Option<&Stop>`; `Host::offers_background`; `background` param and description; `start_background`; `flag`; `Delegate.jobs` |
| `src/cli/args.rs` | `--helper-provider`, `--helper-model`; fields `helper_provider`, `helper_model`, `background_helpers` |
| `src/cli/session.rs` | `helper_options`, `make_helper_backend`, `helper_target`, `sync_helper_model`; `Helpers` (stop, offering, debug limit); `Session.jobs`, `Session.extra`, `Session.helper_fixed`; `run_one` appends `extra` |
| `src/cli/settings_command.rs`, `src/cli/settings.rs`, `.env.example` | `RAK_HELPER_PROVIDER`, `RAK_HELPER_MODEL`, `RAK_BACKGROUND_HELPERS` |
| `src/cli/editor.rs` | `News`, `set_news`, `take_deliver`, `note_above` |
| `src/cli/welcome.rs` | `input_footer(…, working)` |
| `src/cli/chat.rs` | banner row, `/model` note, news hook, delivery, extra on requests, `/helpers`, quit question |
| `src/cli/commands.rs` | `/helpers` in `HELP`, details, `KNOWN` |
| `bench/background/e2e.py`, `bench/background/fake_model.py` | **new**: end-to-end check in a pseudo-terminal |

---

### Task 1: A model for helpers

**Files:**
- Modify: `src/cli/args.rs`: help text after the `--vision-model` lines (~108), fields next to `vision_provider` (~201), defaults (~291), parsing next to `--vision-provider` (~361), tests module.
- Modify: `src/cli/session.rs`: resolution after `o.vision_provider = …` (~541); new functions next to `make_vision` (~418); `helper_model` init (~753); `Session` struct (~99) and literal (~1020); `keep_learned_window` (~1373); fallback settle (~1350).
- Modify: `src/cli/chat.rs`: `/model` switch sites (~673, ~746); `settings_command` (~815); banner (`vision_note` row, ~109).
- Modify: `src/cli/settings_command.rs`: rows after `RAK_VISION_MODEL` (~136).
- Modify: `src/cli/settings.rs`: the described list (~235) and the KNOWN match (~259).
- Modify: `.env.example`.

**Interfaces:**
- Produces:
  - `Options.helper_provider: Option<String>`, `Options.helper_model: Option<String>`.
  - `pub fn helper_options(o: &Options) -> Options`.
  - `pub fn make_helper_backend(o: &Options, stop: &Stop) -> Result<Option<(Backend, String, usize)>, String>`.
  - `pub fn helper_target<T: Clone>(fixed: Option<&T>, chat: T) -> T`.
  - `pub fn sync_helper_model(s: &Session)`.
  - `Session.helper_fixed: Option<(Backend, String, usize)>`.

- [ ] **Step 1: Write the failing tests**

In `src/cli/args.rs` tests (next to the `--vision-provider` test, ~444):
```rust
#[test]
fn helper_model_flags_are_read() {
    let o = parse(&["--helper-provider", "ollama-cloud", "--helper-model", "glm-4.6"]);
    assert_eq!((o.helper_provider.as_deref(), o.helper_model.as_deref()), (Some("ollama-cloud"), Some("glm-4.6")));
}
```
(Use the same parse helper the vision test at ~444 uses; match its name.)

In `src/cli/session.rs` tests:
```rust
#[test]
fn a_helper_provider_of_its_own_drops_the_chat_s_address_and_window() {
    let mut o = Options::default();
    o.provider = Some("openai".into());
    o.base_url = Some("http://example.test/v1".into());
    o.context = Some(8_000);
    o.helper_provider = Some("ollama-cloud".into());
    let h = helper_options(&o);
    assert_eq!(h.provider.as_deref(), Some("ollama-cloud"));
    assert_eq!(h.base_url, None);
    assert!(!h.base_url_flag);
    assert_eq!(h.api_key_env, None);
    assert_eq!(h.context, None, "--context is the chat model's window");
    // Same provider: the address stays.
    o.helper_provider = Some("openai".into());
    assert_eq!(helper_options(&o).base_url.as_deref(), Some("http://example.test/v1"));
}

#[test]
fn helpers_follow_the_chat_unless_a_helper_model_is_set() {
    assert_eq!(helper_target(None, ("chat", 1)), ("chat", 1));
    assert_eq!(helper_target(Some(&("helper", 2)), ("chat", 1)), ("helper", 2));
}

#[test]
fn no_helper_model_means_none() {
    assert!(make_helper_backend(&Options::default(), &Stop::new()).unwrap().is_none());
}
```
(If `Options` has no `Default`, build it the way other session.rs tests do; check the tests module first.)

In `src/cli/settings_command.rs` tests (next to ~567):
```rust
assert_eq!(shown_value(setting("RAK_HELPER_MODEL"), None), "none: the chat's model (default)");
assert_eq!(shown_value(setting("RAK_HELPER_PROVIDER"), None), "the chat's provider (default)");
```

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test helper_model_flags_are_read a_helper_provider no_helper_model helpers_follow 2>&1 | tail -20`
Expected: compile errors (no `helper_provider` field, no `helper_options`).

- [ ] **Step 3: Implement**

`src/cli/args.rs`:
- Help lines after `--vision-model`:
  ```
      --helper-provider P the provider of the model delegate's helpers use
                          (default RAK_HELPER_PROVIDER, else the chat's provider)
      --helper-model M    that model (default RAK_HELPER_MODEL; none: the chat's model)
  ```
- Fields, with a doc comment like the vision ones: `pub helper_model: Option<String>, pub helper_provider: Option<String>,`. Defaults `None`.
- Parsing: `"--helper-model" => o.helper_model = Some(value("--helper-model")),` and `"--helper-provider" => o.helper_provider = Some(value("--helper-provider")),`.

`src/cli/session.rs`, after the vision lines (~541):
```rust
o.helper_model = o.helper_model.or_else(|| key("RAK_HELPER_MODEL")).filter(|m| !m.trim().is_empty());
o.helper_provider = o.helper_provider.or_else(|| key("RAK_HELPER_PROVIDER")).filter(|p| !p.trim().is_empty());
```

Next to `make_vision`:
```rust
/// Pure — unit-tested. The options a helper on the helper model is made
/// with: on its own provider (the chat's address and key setting don't go
/// with it, as chain::offer does for a fallback), and never the chat
/// model's --context.
pub fn helper_options(o: &Options) -> Options {
    let mut h = o.clone();
    h.context = None;
    if let Some(provider) = o.helper_provider.as_ref().filter(|p| o.provider.as_deref() != Some(p.as_str())) {
        h.provider = Some(provider.clone());
        h.provider_flag = true;
        (h.base_url, h.base_url_flag, h.api_key_env) = (None, false, None);
    }
    h
}

/// The helper model from --helper-model / RAK_HELPER_MODEL, on
/// --helper-provider / RAK_HELPER_PROVIDER, else on the chat's provider.
/// None when none is named; an error when it can't be reached (no key).
pub fn make_helper_backend(o: &Options, stop: &Stop) -> Result<Option<(Backend, String, usize)>, String> {
    let Some(model) = o.helper_model.clone() else { return Ok(None) };
    let h = helper_options(o);
    let backend = backend(&h, Some(&model))?;
    let provider = make_provider(&h, &backend, &model, stop);
    let (window, _) = window_for(&h, provider.as_ref());
    Ok(Some((backend, model, window)))
}

/// Pure — unit-tested. The model helpers use: the helper model when one is
/// set, else the chat's.
pub fn helper_target<T: Clone>(fixed: Option<&T>, chat: T) -> T {
    fixed.cloned().unwrap_or(chat)
}

/// After the chat's model, window or helper settings change: helpers follow
/// the chat unless a helper model is set.
pub fn sync_helper_model(s: &Session) {
    *s.helper_model.borrow_mut() = helper_target(s.helper_fixed.as_ref(), (s.backend.clone(), s.model.clone(), s.window));
}
```
(If `provider_flag` doesn't exist on `Options`, drop that line; chain.rs:159 shows the fields a provider switch sets.)

At the `helper_model` init (~753):
```rust
let helper_fixed = match make_helper_backend(&o, &stop) {
    Ok(fixed) => fixed,
    Err(why) => {
        eprintln!("{}", paint(err_color, Style::Yellow, &format!("The helper model can't be used: {why}; helpers use the chat's model.")));
        None
    }
};
let helper_model = Rc::new(RefCell::new(helper_target(helper_fixed.as_ref(), (backend.clone(), model_name.clone(), window))));
```
Add `pub helper_fixed: Option<(Backend, String, usize)>` to `Session`, and `helper_fixed,` to the literal.

Replace every `*s.helper_model.borrow_mut() = (s.backend.clone(), s.model.clone(), s.window);` with `sync_helper_model(s);`. There are three in chat.rs (~673, ~746) and session.rs (~1350); check with `grep -n "helper_model.borrow_mut" src/cli`. In `keep_learned_window` (~1373), replace `s.helper_model.borrow_mut().2 = window;` with `sync_helper_model(s);`.

`/model` switch in chat.rs (~679, after `println!("Now using …")`):
```rust
if let Some((_, helper, _)) = &s.helper_fixed {
    println!("{}", paint(color, Style::Dim, &format!("Helpers stay on {helper} (the helper model).")));
}
```

Banner (chat.rs ~109), after the vision row:
```rust
.chain(s.helper_fixed.as_ref().map(|(b, m, _)| ("helpers".to_string(), short_name(&format!("{}/{m}", b.provider.as_deref().unwrap_or(b.base_url.as_str()))))))
```

`settings_command` (chat.rs ~815) gets new arms:
```rust
"RAK_HELPER_MODEL" | "RAK_HELPER_PROVIDER" => {
    s.o.helper_model = key("RAK_HELPER_MODEL").filter(|m| !m.trim().is_empty());
    s.o.helper_provider = key("RAK_HELPER_PROVIDER").filter(|p| !p.trim().is_empty());
    s.helper_fixed = match make_helper_backend(&s.o, &s.stop) {
        Ok(fixed) => fixed,
        Err(why) => {
            println!("{}", paint(color, Style::Yellow, &format!("The helper model can't be used: {why}; helpers use the chat's model.")));
            None
        }
    };
    sync_helper_model(s);
}
```

`settings_command.rs`, after `RAK_VISION_MODEL`:
```rust
Setting {
    name: "RAK_HELPER_PROVIDER",
    label: "Helpers: provider",
    about: "whose model delegate's helpers use",
    default: "the chat's provider",
    now: true,
    kind: Kind::Provider,
},
Setting {
    name: "RAK_HELPER_MODEL",
    label: "Helpers: model",
    about: "the model delegate's helpers use",
    default: "none: the chat's model",
    now: true,
    kind: Kind::Model { provider_setting: "RAK_HELPER_PROVIDER" },
},
```
`settings.rs`: add `("RAK_HELPER_PROVIDER", "the provider of the model helpers use")` and `("RAK_HELPER_MODEL", "the model delegate's helpers use")` to the described list, and both names to the KNOWN match (~252–263).
`.env.example`: two commented lines next to the vision ones, e.g. `# RAK_HELPER_MODEL=glm-4.6   # delegate's helpers run on this model (default: the chat's)`.

- [ ] **Step 4: Run the tests**

Run: `cargo test 2>&1 | grep -E "test result|FAILED|panicked"`
Expected: all pass.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt && cargo clippy --all-targets -- -D warnings
git add -A src .env.example
git commit -m "Helpers can run on a model of their own: --helper-model / RAK_HELPER_MODEL (else the chat's, as before)

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 2: HelperJobs, and a helper's own Stop

**Files:**
- Create: `src/helper_jobs.rs`
- Modify: `src/lib.rs` (`pub mod helper_jobs;`)
- Modify: `src/delegate.rs`: `Host::make` signature (~81); `run_all`'s call (~123); the test hosts (`TestHost`, `SilentHost`, `WanderingHost`, `WritingHost`).
- Modify: `src/cli/session.rs`: `Helpers::make` (~1207).

**Interfaces:**
- Produces (src/helper_jobs.rs):
  ```rust
  #[derive(Clone, Debug, PartialEq)]
  pub enum JobOutcome { Answered(String), Failed(String), Stopped }
  #[derive(Clone, Debug)]
  pub struct Ended { pub outcome: JobOutcome, pub usage: Usage, pub tool_calls: usize, pub summary: String }
  #[derive(Clone, Debug)]
  pub struct JobView { pub number: usize, pub label: String, pub seconds: u64, pub tool_calls: usize,
                       pub last_step: String, pub ended: Option<&'static str>, pub delivered: bool }
  #[derive(Clone, Default)]
  pub struct HelperJobs(/* Arc<Mutex<State>> */);
  impl HelperJobs {
      pub fn add(&self, label: &str, stop: Stop, limit: usize) -> Result<usize, String>;
      pub fn step(&self, number: usize, text: &str);
      pub fn finish(&self, number: usize, ended: Ended);
      pub fn running(&self) -> Vec<(usize, String)>;
      pub fn running_count(&self) -> usize;
      pub fn ended_waiting(&self) -> usize;
      pub fn take_ended(&self) -> Vec<(usize, String, Ended)>;
      pub fn stop(&self, number: usize) -> bool;
      pub fn stop_all(&self);
      pub fn snapshot(&self) -> Vec<JobView>;
  }
  pub fn delivery_text(ended: &[(usize, String, Ended)], still_running: &[(usize, String)]) -> String;
  pub fn running_note(running: &[(usize, String)]) -> String;
  pub fn finished_line(number: usize, label: &str, ended: &Ended) -> String;
  pub fn delivery_title(ended: &[(usize, String, Ended)]) -> String;
  ```
- Produces (delegate.rs): `fn make(&self, writes: Option<&[String]>, stop: Option<&Stop>) -> Helper;`. `None` means the host's own stop, as today.

- [ ] **Step 1: Write the failing tests** (in `src/helper_jobs.rs`, `#[cfg(test)] mod tests`)

```rust
use super::*;

fn answered(text: &str) -> Ended {
    Ended { outcome: JobOutcome::Answered(text.into()), usage: Usage { input: 40_000, output: 1_200, ..Default::default() }, tool_calls: 9, summary: "done".into() }
}

#[test]
fn jobs_are_numbered_and_limited() {
    let jobs = HelperJobs::default();
    assert_eq!(jobs.add("a", Stop::new(), 2), Ok(1));
    assert_eq!(jobs.add("b", Stop::new(), 2), Ok(2));
    let refused = jobs.add("c", Stop::new(), 2).unwrap_err();
    assert!(refused.starts_with("2 helpers are already running in the background"), "{refused}");
    jobs.finish(1, answered("x"));
    assert_eq!(jobs.add("c", Stop::new(), 2), Ok(3), "an ended job frees its place");
    assert_eq!(jobs.add("d", Stop::new(), 1).unwrap_err().split('.').next().unwrap(),
               "2 helpers are already running in the background (the most at once for this model)");
}

#[test]
fn an_ended_job_is_taken_once() {
    let jobs = HelperJobs::default();
    jobs.add("a", Stop::new(), 3).unwrap();
    jobs.add("b", Stop::new(), 3).unwrap();
    jobs.finish(2, answered("found"));
    assert_eq!(jobs.ended_waiting(), 1);
    assert_eq!(jobs.running(), vec![(1, "a".to_string())]);
    let taken = jobs.take_ended();
    assert_eq!(taken.len(), 1);
    assert_eq!(taken[0].0, 2);
    assert!(jobs.take_ended().is_empty());
    assert_eq!(jobs.ended_waiting(), 0);
    assert!(jobs.snapshot().iter().any(|v| v.number == 2 && v.delivered));
}

#[test]
fn stopping_one_job_leaves_the_others() {
    let jobs = HelperJobs::default();
    let (a, b) = (Stop::new(), Stop::new());
    jobs.add("a", a.clone(), 3).unwrap();
    jobs.add("b", b.clone(), 3).unwrap();
    assert!(jobs.stop(1));
    assert!(a.requested() && !b.requested());
    assert!(!jobs.stop(9));
    jobs.stop_all();
    assert!(b.requested());
}

#[test]
fn steps_are_counted() {
    let jobs = HelperJobs::default();
    jobs.add("a", Stop::new(), 3).unwrap();
    jobs.step(1, "read_file docs/usage.md");
    jobs.step(1, "list_dir docs");
    let view = &jobs.snapshot()[0];
    assert_eq!((view.tool_calls, view.last_step.as_str()), (2, "list_dir docs"));
}

#[test]
fn the_model_is_told_what_came_back() {
    let ended = vec![
        (1, "check links".to_string(), answered("3 dead links")),
        (2, "map auth".to_string(), Ended { outcome: JobOutcome::Failed("the server answered 500".into()), usage: Usage::default(), tool_calls: 0, summary: "failed".into() }),
        (4, "old".to_string(), Ended { outcome: JobOutcome::Stopped, usage: Usage::default(), tool_calls: 0, summary: "stopped".into() }),
    ];
    let text = delivery_text(&ended, &[(3, "scan tests".to_string())]);
    assert_eq!(text, "Background helper 1 (\"check links\") finished. Its answer:\n\n3 dead links\n\n---\n\n\
Background helper 2 (\"map auth\") failed: the server answered 500\n\n---\n\n\
Background helper 4 (\"old\") was stopped by the person before it finished.\n\n\
(This message is from rak, not typed by the person. Tell them briefly what came back and anything they need to decide. Don't redo the work.)\n\
(Background helpers still running: 3 \"scan tests\". Their answers arrive on their own; don't wait for them.)");
    assert!(!delivery_text(&ended[..1], &[]).contains("still running"));
}

#[test]
fn lines_for_the_person() {
    assert_eq!(finished_line(1, "check links", &answered("x")), "● helper 1 finished: check links · 9 tool calls · 41k tokens");
    let failed = Ended { outcome: JobOutcome::Failed("x".into()), usage: Usage::default(), tool_calls: 1, summary: "failed".into() };
    assert_eq!(finished_line(2, "map", &failed), "● helper 2 failed: map · 1 tool call · 0 tokens");
    let one = vec![(1, "check links".to_string(), answered("x"))];
    assert_eq!(delivery_title(&one), "Background helper 1 finished: check links");
    let two = vec![one[0].clone(), (2, "map".to_string(), failed)];
    assert_eq!(delivery_title(&two), "2 background helpers ended");
}
```

In `src/delegate.rs` tests, add:
```rust
#[test]
fn a_helper_gets_the_stop_it_is_given() {
    struct StopHost(Stop);
    impl Host for StopHost {
        fn make(&self, _: Option<&[String]>, stop: Option<&Stop>) -> Helper {
            let config = Config { system_prompt: "h".into(), max_turns: 5, context_window: 10_000 };
            Helper { model: Box::new(Silent), tools: Vec::new(), config, stop: stop.unwrap_or(&self.0).clone(), falls_back: false, input_budget: None }
        }
        fn limit(&self) -> usize { 1 }
        fn show(&self, _: Option<usize>, _: Step) {}
        fn fall_back(&self, _: usize, _: &str, _: Failure) -> Offer { Offer::NoneLeft }
    }
    let chat = Stop::new();
    let own = Stop::new();
    let host = StopHost(chat.clone());
    own.request();
    assert!(host.make(None, Some(&own)).stop.requested());
    assert!(!host.make(None, None).stop.requested(), "None: the host's own stop");
}
```

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test helper_jobs a_helper_gets_the_stop 2>&1 | tail -20`
Expected: compile errors (module missing, `make` takes 2 arguments).

- [ ] **Step 3: Implement**

`src/helper_jobs.rs`:
```rust
//! Background helpers: delegate's helpers that keep working after the reply
//! that started them ends, so the person can go on talking to rak (from
//! Naseem's BackgroundJobCenter). Shared by `delegate`, which starts and
//! ends them, and the chat, which reports them. Apart from `Ctx::jobs`, the
//! servers run_shell started.

use crate::interrupt::Stop;
use crate::provider::Usage;
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Instant;

#[derive(Clone, Debug, PartialEq)]
pub enum JobOutcome {
    Answered(String),
    Failed(String),
    Stopped,
}

#[derive(Clone, Debug)]
pub struct Ended {
    pub outcome: JobOutcome,
    pub usage: Usage,
    pub tool_calls: usize,
    pub summary: String,
}

/// One job as /helpers shows it.
#[derive(Clone, Debug)]
pub struct JobView {
    pub number: usize,
    pub label: String,
    pub seconds: u64,
    pub tool_calls: usize,
    pub last_step: String,
    /// "done", "failed" or "stopped" once it ended.
    pub ended: Option<&'static str>,
    pub delivered: bool,
}

struct Job {
    number: usize,
    label: String,
    started: Instant,
    stop: Stop,
    tool_calls: usize,
    last_step: String,
    end: Option<Ended>,
    delivered: bool,
}

#[derive(Default)]
struct State {
    next: usize,
    jobs: Vec<Job>,
}

#[derive(Clone, Default)]
pub struct HelperJobs(Arc<Mutex<State>>);

impl HelperJobs {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A new job, numbered from 1 in this chat; refused at `limit` running.
    pub fn add(&self, label: &str, stop: Stop, limit: usize) -> Result<usize, String> {
        let mut st = self.lock();
        let running = st.jobs.iter().filter(|j| j.end.is_none()).count();
        if running >= limit.max(1) {
            let (n, verb) = if running == 1 { ("1 helper".to_string(), "is") } else { (format!("{running} helpers"), "are") };
            return Err(format!(
                "{n} {verb} already running in the background (the most at once for this model). Run this one in the \
                 foreground, or start it when one has finished."
            ));
        }
        st.next += 1;
        let number = st.next;
        st.jobs.push(Job { number, label: label.to_string(), started: Instant::now(), stop, tool_calls: 0, last_step: String::new(), end: None, delivered: false });
        Ok(number)
    }

    pub fn step(&self, number: usize, text: &str) {
        if let Some(job) = self.lock().jobs.iter_mut().find(|j| j.number == number) {
            job.tool_calls += 1;
            job.last_step = text.to_string();
        }
    }

    pub fn finish(&self, number: usize, ended: Ended) {
        if let Some(job) = self.lock().jobs.iter_mut().find(|j| j.number == number) {
            job.end = Some(ended);
        }
    }

    pub fn running(&self) -> Vec<(usize, String)> {
        self.lock().jobs.iter().filter(|j| j.end.is_none()).map(|j| (j.number, j.label.clone())).collect()
    }

    pub fn running_count(&self) -> usize {
        self.lock().jobs.iter().filter(|j| j.end.is_none()).count()
    }

    /// Ended and not yet reported.
    pub fn ended_waiting(&self) -> usize {
        self.lock().jobs.iter().filter(|j| j.end.is_some() && !j.delivered).count()
    }

    /// What ended since last time, to report; each job once.
    pub fn take_ended(&self) -> Vec<(usize, String, Ended)> {
        let mut st = self.lock();
        st.jobs
            .iter_mut()
            .filter(|j| !j.delivered)
            .filter_map(|j| {
                let ended = j.end.clone()?;
                j.delivered = true;
                Some((j.number, j.label.clone(), ended))
            })
            .collect()
    }

    /// False when there is no running job with that number.
    pub fn stop(&self, number: usize) -> bool {
        match self.lock().jobs.iter().find(|j| j.number == number && j.end.is_none()) {
            Some(job) => {
                job.stop.request();
                true
            }
            None => false,
        }
    }

    pub fn stop_all(&self) {
        for job in self.lock().jobs.iter().filter(|j| j.end.is_none()) {
            job.stop.request();
        }
    }

    pub fn snapshot(&self) -> Vec<JobView> {
        self.lock()
            .jobs
            .iter()
            .map(|j| JobView {
                number: j.number,
                label: j.label.clone(),
                seconds: j.started.elapsed().as_secs(),
                tool_calls: j.tool_calls,
                last_step: j.last_step.clone(),
                ended: j.end.as_ref().map(|e| match e.outcome {
                    JobOutcome::Answered(_) => "done",
                    JobOutcome::Failed(_) => "failed",
                    JobOutcome::Stopped => "stopped",
                }),
                delivered: j.delivered,
            })
            .collect()
    }
}

/// Pure — unit-tested. What the model receives when jobs end.
pub fn delivery_text(ended: &[(usize, String, Ended)], still_running: &[(usize, String)]) -> String {
    let blocks: Vec<String> = ended
        .iter()
        .map(|(n, label, e)| match &e.outcome {
            JobOutcome::Answered(answer) => format!("Background helper {n} (\"{label}\") finished. Its answer:\n\n{answer}"),
            JobOutcome::Failed(why) => format!("Background helper {n} (\"{label}\") failed: {why}"),
            JobOutcome::Stopped => format!("Background helper {n} (\"{label}\") was stopped by the person before it finished."),
        })
        .collect();
    let mut text = blocks.join("\n\n---\n\n");
    text.push_str(
        "\n\n(This message is from rak, not typed by the person. Tell them briefly what came back and anything they \
         need to decide. Don't redo the work.)",
    );
    if !still_running.is_empty() {
        text.push('\n');
        text.push_str(&running_note(still_running));
    }
    text
}

/// Pure — unit-tested. Added to a request while jobs run.
pub fn running_note(running: &[(usize, String)]) -> String {
    let list: Vec<String> = running.iter().map(|(n, label)| format!("{n} \"{label}\"")).collect();
    format!("(Background helpers still running: {}. Their answers arrive on their own; don't wait for them.)", list.join(", "))
}

/// Pure — unit-tested. The line the person sees when a job ended.
pub fn finished_line(number: usize, label: &str, ended: &Ended) -> String {
    let word = match ended.outcome {
        JobOutcome::Answered(_) => "finished",
        JobOutcome::Failed(_) => "failed",
        JobOutcome::Stopped => "stopped",
    };
    let calls = if ended.tool_calls == 1 { "1 tool call".to_string() } else { format!("{} tool calls", ended.tool_calls) };
    format!("● helper {number} {word}: {label} · {calls} · {} tokens", short_count(ended.usage.input + ended.usage.output))
}

/// Pure — unit-tested. The request's title: what logs and the next-request
/// guess see in place of the person's words.
pub fn delivery_title(ended: &[(usize, String, Ended)]) -> String {
    match ended {
        [(n, label, e)] => {
            let word = match e.outcome {
                JobOutcome::Answered(_) => "finished",
                JobOutcome::Failed(_) => "failed",
                JobOutcome::Stopped => "stopped",
            };
            format!("Background helper {n} {word}: {label}")
        }
        _ => format!("{} background helpers ended", ended.len()),
    }
}

/// 41200 → "41k"; below 1000 as is.
fn short_count(n: u64) -> String {
    if n < 1000 { n.to_string() } else { format!("{}k", (n + 500) / 1000) }
}
```
(Check the `Usage` field types in src/provider.rs. If `input`/`output` aren't `u64`, convert. `Usage` must be `Clone + Debug`; derive them there if missing.)

`src/delegate.rs`:
- `fn make(&self, writes: Option<&[String]>, stop: Option<&Stop>) -> Helper;` with the doc line: "`stop`: the helper's own, for a background job; None: the host's (the chat's Esc)."
- `run_all` (~123): `self.host.make(t.writes.as_deref(), None)`.
- Each test host's `make` takes `_: Option<&Stop>` and ignores it.

`src/cli/session.rs` `Helpers::make`: take `stop: Option<&Stop>`, and `let stop = stop.unwrap_or(&self.stop).clone();`. Use `&stop` in `make_provider(&o, &backend, &model, &stop)` and `stop` in `Helper { stop, … }`.

`src/lib.rs`: `pub mod helper_jobs;`.

- [ ] **Step 4: Run the tests**

Run: `cargo test 2>&1 | grep -E "test result|FAILED|panicked"`
Expected: all pass.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt && cargo clippy --all-targets -- -D warnings
git add -A src
git commit -m "HelperJobs: background helpers' record and the texts that report them; a helper can get a stop of its own

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 3: `delegate` starts background helpers

**Files:**
- Modify: `src/delegate.rs`: `Host` (add `offers_background`), `Delegate` (field `jobs`), `description`, `parameters`, `run`, `run_together`, new `start_background`, `flag`, `step_text`, `READ_ONLY_REFUSAL`; tests.

**Interfaces:**
- Consumes: `HelperJobs`, `Ended`, `JobOutcome` (Task 2); `Host::make(writes, stop)`.
- Produces:
  - `Host::offers_background(&self) -> bool`, default `false`.
  - `pub jobs: HelperJobs` on `Delegate`.
  - `pub fn flag(value: Option<&Value>) -> bool`.

- [ ] **Step 1: Write the failing tests** (delegate.rs tests module)

```rust
/// Offers background; its helpers answer after `wait`, on their given stop.
struct BackgroundHost { wait: Duration, limit: usize, chat: Stop }
impl Host for BackgroundHost {
    fn make(&self, _: Option<&[String]>, stop: Option<&Stop>) -> Helper {
        let config = Config { system_prompt: format!("helper{HELPER_NOTE}"), max_turns: 5, context_window: 10_000 };
        Helper { model: Box::new(Says("Found it in src/a.rs:12.", self.wait)), tools: Vec::new(), config,
                 stop: stop.unwrap_or(&self.chat).clone(), falls_back: true, input_budget: None }
    }
    fn limit(&self) -> usize { self.limit }
    fn show(&self, _: Option<usize>, _: Step) {}
    fn fall_back(&self, _: usize, _: &str, _: Failure) -> Offer { Offer::NoneLeft }
    fn offers_background(&self) -> bool { true }
}

fn background(wait_ms: u64, limit: usize) -> (Delegate, Stop) {
    let chat = Stop::new();
    (Delegate::new(Box::new(BackgroundHost { wait: Duration::from_millis(wait_ms), limit, chat: chat.clone() })), chat)
}

fn wait_for_end(jobs: &HelperJobs) -> Vec<(usize, String, Ended)> {
    let started = Instant::now();
    while jobs.ended_waiting() == 0 {
        assert!(started.elapsed() < Duration::from_secs(5), "the job never ended");
        std::thread::sleep(Duration::from_millis(20));
    }
    jobs.take_ended()
}

#[test]
fn without_background_the_tool_is_as_before() {
    let tool = Delegate::new(Box::new(host(1, Duration::ZERO)));
    assert_eq!(tool.parameters(), json!({
        "type": "object",
        "properties": {
            "task": { "type": "string", "description": "The whole task, with the context it needs." },
            "writes": { "type": "array", "items": { "type": "string" }, "description": "Optional: files or folders this helper owns and may change. Omit for a read-only helper." }
        },
        "required": ["task"]
    }));
    assert!(tool.description().ends_with("review what it changed before you rely on it."));
    assert!(!tool.description().contains("Background"));
    // `background: true` is ignored where it isn't offered: the helper runs in the foreground.
    let r = tool.run(&json!({ "task": "x", "background": true }));
    assert!(r.text.starts_with("Found it"), "{}", r.text);
}

#[test]
fn where_offered_the_tool_says_so() {
    let (tool, _) = background(0, 3);
    assert_eq!(tool.parameters()["properties"]["background"]["type"], "boolean");
    assert!(tool.description().contains("Background: with `background: true`"));
}

#[test]
fn a_background_helper_returns_at_once_and_reports_later() {
    let (tool, _) = background(400, 3);
    let started = Instant::now();
    let r = tool.run(&json!({ "task": "check every link in docs/\nthoroughly", "background": true }));
    assert!(started.elapsed() < Duration::from_millis(200), "took {:?}", started.elapsed());
    assert!(r.ok);
    assert_eq!(r.text, "Started helper 1 in the background (\"check every link in docs/\"). Its answer will arrive as a message \
of its own; don't wait or check on it. Tell the person it has started.");
    assert_eq!(tool.jobs.running_count(), 1);
    let ended = wait_for_end(&tool.jobs);
    assert!(matches!(&ended[0].2.outcome, JobOutcome::Answered(t) if t.starts_with("Found it in src/a.rs:12.")));
    assert_eq!(ended[0].2.usage.input, 7);
    assert_eq!(tool.usage.get().input, 0, "a job's tokens are counted when it is reported, not in this reply");
}

#[test]
fn background_helpers_are_read_only_and_limited() {
    let (tool, _) = background(400, 1);
    let r = tool.run(&json!({ "task": "fix it", "background": true, "writes": ["src"] }));
    assert!(!r.ok && r.text.starts_with("Background helpers are read-only."), "{}", r.text);
    assert!(tool.run(&json!({ "task": "a", "background": true })).ok);
    let r = tool.run(&json!({ "task": "b", "background": true }));
    assert!(!r.ok && r.text.starts_with("1 helper is already running in the background"), "{}", r.text);
}

#[test]
fn only_its_own_stop_ends_a_background_helper() {
    let (tool, chat) = background(300, 3);
    tool.run(&json!({ "task": "a", "background": true }));
    tool.run(&json!({ "task": "b", "background": true }));
    chat.request(); // Esc during a reply
    tool.jobs.stop(2);
    let mut ended = wait_for_end(&tool.jobs);
    while ended.len() < 2 {
        ended.extend(wait_for_end(&tool.jobs));
    }
    ended.sort_by_key(|e| e.0);
    assert!(matches!(ended[0].2.outcome, JobOutcome::Answered(_)), "the chat's stop must not reach a job");
    assert_eq!(ended[1].2.outcome, JobOutcome::Stopped);
}

#[test]
fn foreground_and_background_calls_keep_their_order() {
    let (tool, _) = background(0, 3);
    let results = tool.run_together(&[json!({ "task": "a" }), json!({ "task": "b", "background": true }), json!({}), json!({ "task": "c" })]);
    assert!(results[0].text.starts_with("Found it"));
    assert!(results[1].text.starts_with("Started helper 1"));
    assert!(results[2].text.contains("requires `task`"));
    assert!(results[3].text.starts_with("Found it"));
}

#[test]
fn booleans_come_every_way() {
    for yes in [json!(true), json!("true"), json!("True"), json!("yes"), json!("1"), json!(1)] {
        assert!(flag(Some(&yes)), "{yes}");
    }
    for no in [json!(false), json!("no"), json!(0), json!(null)] {
        assert!(!flag(Some(&no)), "{no}");
    }
    assert!(!flag(None));
}
```

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --lib delegate 2>&1 | tail -20`
Expected: compile errors (`offers_background`, `jobs`, `flag` missing).

- [ ] **Step 3: Implement**

In the `Host` trait:
```rust
/// Whether `delegate` offers `background: true` (a chat on a terminal, the
/// setting on, more than one helper at once). False: the tool is as before.
fn offers_background(&self) -> bool {
    false
}
```
`Delegate` gets `pub jobs: crate::helper_jobs::HelperJobs`, initialised with `Default::default()` in `new`.

Description: turn the current literal into a macro so both texts share it.
```rust
macro_rules! base_description {
    () => {
        "Give a self-contained task … review what it changed before you rely on it."  // the current text, unchanged
    };
}
const BASE_DESCRIPTION: &str = base_description!();
const WITH_BACKGROUND: &str = concat!(
    base_description!(),
    "\n\nBackground: with `background: true` the helper runs in the background and this call returns at once, so your \
     reply can end and the person can keep talking to you. Its answer arrives later as a message of its own; then tell \
     the person what came back. Use it for long, separate work that nothing in your current reply needs, or when the \
     person asks to keep talking meanwhile. Never wait or check on a background helper, and never start the same work \
     again because its answer hasn't arrived. Background helpers are read-only."
);
```
`description()` returns `if self.host.offers_background() { WITH_BACKGROUND } else { BASE_DESCRIPTION }`.
`parameters()` builds today's JSON. When offered, it also inserts
`"background": { "type": "boolean", "description": "Run in the background: return at once and deliver the answer later as a message of its own. Default false." }` into `properties`.

```rust
const READ_ONLY_REFUSAL: &str = "Background helpers are read-only. Drop \"writes\" to run it in the background, or run it \
                                 in the foreground to let it change files.";

/// `true`, "true", "yes", "1" or 1: models send booleans every way.
pub fn flag(value: Option<&Value>) -> bool {
    match value {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => matches!(s.trim().to_lowercase().as_str(), "true" | "yes" | "1"),
        Some(Value::Number(n)) => n.as_u64() == Some(1),
        _ => false,
    }
}

/// "read_file docs/usage.md": a step as /helpers shows it.
fn step_text(name: &str, args: &Value) -> String {
    ["path", "pattern", "url", "query"]
        .iter()
        .find_map(|k| args[*k].as_str())
        .map(|v| format!("{name} {}", shorten(v, 40)))
        .unwrap_or_else(|| name.to_string())
}
```

In `impl Delegate`:
```rust
/// Starts one background helper and returns at once. Its thread runs
/// `run_helper` (read-only, its own stop, no fallback questions); a second
/// thread joins it, so a panic still ends the job.
fn start_background(&self, task: Task) -> ToolResult {
    if task.writes.is_some() {
        return ToolResult::err(READ_ONLY_REFUSAL);
    }
    let label = shorten(task.text.lines().next().unwrap_or("").trim(), 50);
    let stop = Stop::new();
    let number = match self.jobs.add(&label, stop.clone(), self.host.limit()) {
        Ok(number) => number,
        Err(why) => return ToolResult::err(why),
    };
    let mut helper = self.host.make(None, Some(&stop));
    helper.falls_back = false;
    let (jobs, text) = (self.jobs.clone(), task.text);
    std::thread::spawn(move || {
        let (tx, rx) = channel::<Message>();
        let worker = std::thread::spawn(move || run_helper(0, &text, helper, &tx));
        // Ask/Approve can't come from a read-only helper without fallback; if
        // one did, dropping its reply sender answers no.
        for message in rx {
            if let Message::Tool(_, name, args) = message {
                jobs.step(number, &step_text(&name, &args));
            }
        }
        let ended = match worker.join() {
            Ok(f) => Ended {
                outcome: if stop.requested() {
                    JobOutcome::Stopped
                } else if f.result.ok {
                    JobOutcome::Answered(f.result.text)
                } else {
                    JobOutcome::Failed(f.result.text)
                },
                usage: f.usage,
                tool_calls: f.tool_calls,
                summary: f.summary,
            },
            Err(_) => Ended { outcome: JobOutcome::Failed("The helper stopped unexpectedly.".into()), usage: Usage::default(), tool_calls: 0, summary: "failed".into() },
        };
        jobs.finish(number, ended);
    });
    ToolResult::ok(format!(
        "Started helper {number} in the background (\"{label}\"). Its answer will arrive as a message of its own; don't \
         wait or check on it. Tell the person it has started."
    ))
}
```
(`ToolResult.text` and `.ok` are the fields the existing tests read. If `ToolResult` keeps text under another name, use it.)

`run_all`: `if tasks.is_empty() { return Vec::new(); }` at the top.

`run_together` replaces the current body:
```rust
fn run_together(&self, calls: &[Value]) -> Vec<ToolResult> {
    // Calls without a task get their error; background ones start; the rest run together.
    let offered = self.host.offers_background();
    let mut out: Vec<Option<ToolResult>> = calls.iter().map(|_| None).collect();
    let (mut foreground, mut at) = (Vec::new(), Vec::new());
    for (i, call) in calls.iter().enumerate() {
        match task_of(call) {
            None => out[i] = Some(ToolResult::err("delegate requires `task`.")),
            Some(task) if offered && flag(call.get("background")) => out[i] = Some(self.start_background(task)),
            Some(task) => {
                at.push(i);
                foreground.push(task);
            }
        }
    }
    for (i, result) in at.into_iter().zip(self.run_all(foreground)) {
        out[i] = Some(result);
    }
    out.into_iter().map(|r| r.unwrap_or_else(|| ToolResult::err("The helper did not run."))).collect()
}
```
`run` becomes `self.run_together(std::slice::from_ref(args)).pop().unwrap_or_else(|| ToolResult::err("The helper did not run."))`.

- [ ] **Step 4: Run the tests**

Run: `cargo test 2>&1 | grep -E "test result|FAILED|panicked"`
Expected: all pass, including the existing delegate tests.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt && cargo clippy --all-targets -- -D warnings
git add -A src
git commit -m "delegate: background: true starts a read-only helper and returns at once (where the host offers it)

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 4: The session offers it, and carries extra text

**Files:**
- Modify: `src/cli/args.rs`: field `background_helpers: bool` (default `true`; there is no flag).
- Modify: `src/cli/session.rs`: resolve `RAK_BACKGROUND_HELPERS`; `Helpers` (field `background: bool`, `offers_background`, `limit` debug override); `Session` fields `jobs: HelperJobs`, `extra: Option<String>`; `run_one`; pure `offers_background`; tests.
- Modify: `src/cli/settings_command.rs`, `src/cli/settings.rs`, `.env.example`: `RAK_BACKGROUND_HELPERS`.

**Interfaces:**
- Consumes: `Delegate.jobs`, `Host::offers_background` (Task 3).
- Produces:
  - `Session.jobs: rak::helper_jobs::HelperJobs`.
  - `Session.extra: Option<String>`: taken by the next `run_one` and appended after `attach_images`.
  - `pub fn offers_background(chat_on_terminal: bool, setting_on: bool, limit: usize) -> bool`.

- [ ] **Step 1: Write the failing tests** (session.rs tests)

```rust
#[test]
fn background_helpers_are_offered_only_where_they_can_work() {
    assert!(offers_background(true, true, 2));
    assert!(!offers_background(false, true, 3), "a one-off run or piped input");
    assert!(!offers_background(true, false, 3), "switched off");
    assert!(!offers_background(true, true, 1), "a model on this machine: chat and helper would wait for each other");
}

#[test]
fn extra_text_goes_after_the_images_are_read() {
    assert_eq!(with_extra("look at a.png".into(), Some("Background helper 1 … see b.png")), "look at a.png\n\nBackground helper 1 … see b.png");
    assert_eq!(with_extra("hi".into(), None), "hi");
}
```
In settings_command.rs tests:
```rust
assert_eq!(shown_value(setting("RAK_BACKGROUND_HELPERS"), None), "on (default)");
assert_eq!(shown_value(setting("RAK_BACKGROUND_HELPERS"), Some("0")), "off");
```

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test background_helpers_are_offered extra_text_goes shown_value 2>&1 | tail -15`
Expected: compile errors / failures.

- [ ] **Step 3: Implement**

`args.rs`: `pub background_helpers: bool,` (doc: "Offer delegate's background helpers in a chat (RAK_BACKGROUND_HELPERS; on by default)."), default `true`.

`session.rs`, after the helper settings (Task 1):
```rust
o.background_helpers = !super::settings_command::is_off(key("RAK_BACKGROUND_HELPERS").as_deref());
```

Pure functions:
```rust
/// Pure — unit-tested. Background helpers need a chat at a terminal (results
/// come back at its prompt), the setting on, and a helper model that serves
/// more than one request at once.
pub fn offers_background(chat_on_terminal: bool, setting_on: bool, limit: usize) -> bool {
    chat_on_terminal && setting_on && limit > 1
}

/// Pure — unit-tested. The model's text with what rak adds to this request.
fn with_extra(text: String, extra: Option<&str>) -> String {
    match extra {
        Some(extra) => format!("{text}\n\n{extra}"),
        None => text,
    }
}
```

`Helpers`: add `background: bool`, set where `Helpers { … }` is built to `chat && o.background_helpers && interactive`. Use the `chat` from ~545 and `interactive` from ~758; check both are in scope there.
```rust
fn offers_background(&self) -> bool {
    offers_background(self.background, true, self.limit())
}
fn limit(&self) -> usize {
    // The end-to-end check's fake server is on 127.0.0.1, where the limit is 1.
    #[cfg(debug_assertions)]
    if let Some(n) = std::env::var("RAK_TEST_HELPER_LIMIT").ok().and_then(|v| v.parse().ok()) {
        return n;
    }
    let current = self.current.borrow();
    rak::delegate::limit_for(&current.0.base_url, &current.1)
}
```
(The `setting_on` argument is `true` here because `self.background` already includes the setting. Keep the pure function's three inputs as specified anyway, since that's what the test names.)

`Session`: add `pub jobs: rak::helper_jobs::HelperJobs` and `pub extra: Option<String>`. Before `tools.push(Box::new(delegate))` (~777), `let helper_jobs = delegate.jobs.clone();`. In the literal: `jobs: helper_jobs, extra: None,`.

`run_one` (~1855):
```rust
let extra = s.extra.take();
let RunResult { outcome, answer, turns } = match attach_images(s, &told) {
    Ok((text, images)) if images.is_empty() => s.agent.run(&with_extra(text, extra.as_deref())),
    Ok((text, images)) => s.agent.run_with_images(&with_extra(text, extra.as_deref()), images),
    Err(why) => RunResult { outcome: Outcome::Failed(why), answer: String::new(), turns: 0 },
};
```

`settings_command.rs` row, next to RAK_TERMINAL_CHECK:
```rust
Setting {
    name: "RAK_BACKGROUND_HELPERS",
    label: "Background helpers",
    about: "let the model run helpers in the background while you keep chatting",
    default: "on",
    now: false,
    kind: Kind::OnOff,
},
```
`settings.rs`: described entry `("RAK_BACKGROUND_HELPERS", "background helpers in a chat (on/off)")` and the KNOWN match. `.env.example`: `# RAK_BACKGROUND_HELPERS=off   # no background helpers (on by default in a chat)`.

- [ ] **Step 4: Run the tests**

Run: `cargo test 2>&1 | grep -E "test result|FAILED|panicked"`
Expected: all pass. `the_terminal_group_is_opt_in` and the other `first_request` tests still pass, because a one-off run never offers background.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt && cargo clippy --all-targets -- -D warnings
git add -A src .env.example
git commit -m "Chats on a model that serves several requests offer background helpers (RAK_BACKGROUND_HELPERS, on); requests can carry rak's own text after the person's

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 5: The chat reports them; `/helpers`; quitting

**Files:**
- Modify: `src/cli/editor.rs`: `News`, `set_news`, `take_deliver`, `note_above`, the wait loop (~493); tests.
- Modify: `src/cli/welcome.rs`: `input_footer(mode, cols, guess, color, working)`; tests.
- Modify: `src/cli/chat.rs`: hook and footer set-up (~205); after `read_line` (~209); `deliver_helpers`, `helpers_extra`, extra before both `run_one` calls (~221, ~270); `helpers_command`, `helper_lines`; dispatch (~1124); `may_quit`.
- Modify: `src/cli/commands.rs`: `/helpers` in `HELP` (~23), details (~53), `KNOWN` (~95).

**Interfaces:**
- Consumes: `Session.jobs`, `Session.extra` (Task 4); `delivery_text`, `running_note`, `finished_line`, `delivery_title`, `JobView` (Task 2).
- Produces:
  - `pub struct News { pub waiting: bool, pub note: Option<String>, pub redraw: bool }`
  - `Editor::set_news(&mut self, news: Option<Box<dyn FnMut() -> News>>)`
  - `Editor::take_deliver(&mut self) -> bool`
  - `pub fn note_above(note: &str, row: usize) -> String`
  - `pub fn helper_lines(views: &[JobView]) -> Vec<String>`

- [ ] **Step 1: Write the failing tests**

editor.rs tests:
```rust
#[test]
fn a_note_goes_above_the_prompt_and_the_prompt_is_drawn_again() {
    assert_eq!(note_above("● helper 1 finished", 0), "\r\x1b[J● helper 1 finished\r\n");
    assert_eq!(note_above("x", 2), "\x1b[2A\r\x1b[Jx\r\n");
}

#[test]
fn ended_helpers_are_delivered_only_on_an_empty_quiet_line() {
    assert_eq!(on_news(true, true, false), NewsAction::Deliver);
    assert_eq!(on_news(true, false, false), NewsAction::Note);
    assert_eq!(on_news(true, true, true), NewsAction::Note, "a paste, history search or open menu");
    assert_eq!(on_news(false, true, false), NewsAction::Nothing);
}
```
Here `on_news(waiting, line_empty, busy) -> NewsAction` is a private pure function. `NewsAction::Note` only prints when the hook gave a note; see the implementation below.

welcome.rs tests:
```rust
#[test]
fn the_footer_says_when_helpers_work() {
    let plain = input_footer("asks before changes", 120, false, false, 0);
    assert!(!plain[1].contains("helper"));
    let one = input_footer("asks before changes", 120, false, false, 1);
    assert!(one[1].contains("1 helper working · /helpers"), "{}", one[1]);
    assert!(input_footer("asks before changes", 120, false, false, 2)[1].contains("2 helpers working · /helpers"));
}
```

chat.rs tests:
```rust
#[test]
fn helpers_are_listed_with_where_they_are() {
    use rak::helper_jobs::JobView;
    let view = |number, ended, delivered| JobView { number, label: "check every link".into(), seconds: 130, tool_calls: 14,
        last_step: "read_file docs/usage.md".into(), ended, delivered };
    assert_eq!(helper_lines(&[]), vec!["No background helpers in this chat.".to_string()]);
    let lines = helper_lines(&[view(1, None, false), view(2, Some("done"), true), view(3, Some("failed"), false)]);
    assert_eq!(lines[0], "1  check every link  running 2m 10s · 14 tool calls · read_file docs/usage.md");
    assert_eq!(lines[1], "2  check every link  done, reported");
    assert_eq!(lines[2], "3  check every link  failed, not yet reported");
    assert_eq!(lines.last().unwrap(), "/helpers stop N · /helpers stop all");
}
```

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test note_above ended_helpers_are_delivered the_footer_says helpers_are_listed 2>&1 | tail -20`
Expected: compile errors.

- [ ] **Step 3: Implement**

**editor.rs**
```rust
/// What the chat's background helpers have to say at the prompt.
pub struct News {
    /// Ended helpers wait to be reported.
    pub waiting: bool,
    /// A line to show above the prompt, once ("● helper 1 finished, …").
    pub note: Option<String>,
    /// The footer changed (a helper started or ended).
    pub redraw: bool,
}

#[derive(Debug, PartialEq)]
enum NewsAction { Deliver, Note, Nothing }

/// Pure — unit-tested. Ended helpers are reported by themselves only on an
/// empty line nobody is busy in; otherwise they go with the next request.
fn on_news(waiting: bool, line_empty: bool, busy: bool) -> NewsAction {
    match (waiting, line_empty && !busy) {
        (true, true) => NewsAction::Deliver,
        (true, false) => NewsAction::Note,
        _ => NewsAction::Nothing,
    }
}

/// Pure — unit-tested. Clears the drawn prompt (the cursor is `row` rows
/// into it), writes `note` on its own line; the prompt is drawn under it next.
pub fn note_above(note: &str, row: usize) -> String {
    let up = if row > 0 { format!("\x1b[{row}A") } else { String::new() };
    format!("{up}\r\x1b[J{note}\r\n")
}
```
`Editor` gets the fields `news: Option<Box<dyn FnMut() -> News>>` and `deliver: bool`, both initialised in `Editor { … }` (~361), plus:
```rust
/// The chat's background helpers (main prompt only).
pub fn set_news(&mut self, news: Option<Box<dyn FnMut() -> News>>) { self.news = news; }
/// True once after read_line ended to report ended helpers (it returned an empty line).
pub fn take_deliver(&mut self) -> bool { std::mem::take(&mut self.deliver) }
```
In `read_line`, change the wait condition at ~493 to `if self.wake.is_some() || guess_pending || self.news.is_some() {`. Inside the `while !wait_for_key(250)` loop, after the `wake` check, add:
```rust
if let Some(news) = self.news.as_mut() {
    let news = news();
    let busy = pasting || searching.is_some() || !matches.is_empty();
    match on_news(news.waiting, buffer.chars.is_empty(), busy) {
        NewsAction::Deliver => { deliver = true; break; }
        NewsAction::Note if news.note.is_some() => { note = news.note; break; }
        _ if news.redraw => { redraw = true; break; }
        _ => {}
    }
}
```
Declare `let mut deliver = false; let mut note: Option<String> = None; let mut redraw = false;` next to `came` and `guessed`. After the inner loop, next to the `if guessed { continue; }`:
```rust
if deliver {
    self.deliver = true;
    break Some(String::new());
}
if let Some(note) = note {
    let _ = out.write_all(paint(self.color, Style::Dim, &note_above(&note, row)).as_bytes());
    row = 0;
    continue;
}
if redraw {
    continue;
}
```
Also check once on entry: the news is polled within 250 ms of `read_line` starting, so an empty prompt after a reply delivers right away. Verify this in Task 6. If the first frame waits for a key before polling, poll once before `read_key`, the same way.
Paint the note text, not the escape codes: `format!("{up}\r\x1b[J{}\r\n", paint(...))`. Adjust `note_above` to take the painted text, and keep the test on plain text.
Check that the `break Some(String::new())` path runs the same cleanup as other returns (`Raw` drop, bracketed paste off at `\x1b[?2004l`). Follow how the `came` path breaks.

**welcome.rs**: `input_footer(mode: &str, cols: usize, guess: bool, color: bool, working: usize)`. When `working > 0`, insert a span after `mode`: `" · {working} helper{s} working · /helpers"`, styled `Style::Yellow`. Update every caller (`grep -n "input_footer(" src`).

**chat.rs**, at the loop top (next to `set_footer`, ~207):
```rust
let jobs = s.jobs.clone();
editor.set_footer(Some(Box::new(move |cols, guess| welcome::input_footer(mode, cols, guess, color, jobs.running_count()))));
let (jobs, mut seen, mut count) = (s.jobs.clone(), 0usize, s.jobs.running_count());
editor.set_news(Some(Box::new(move || {
    let waiting = jobs.ended_waiting();
    let now = jobs.running_count();
    let note = (waiting > seen).then(|| {
        if waiting == 1 { "● a background helper finished; its answer goes with your next message".to_string() }
        else { format!("● {waiting} background helpers ended; their answers go with your next message") }
    });
    let news = rak_news(waiting > 0, note, now != count);
    (seen, count) = (waiting, now);
    news
})));
```
(`rak_news` is just `editor::News { waiting, note, redraw }`. Write the struct literal inline.)

After `let Some(mut line) = editor.read_line(…) else { … };`:
```rust
if editor.take_deliver() {
    deliver_helpers(s);
    continue;
}
```
Change the `else { break }` of that `let` to `else { if may_quit(s) { break } else { continue } }`. Make `/exit` do the same: where `run_command` returns false and the loop `break`s, check `may_quit(s)` first.

New functions in chat.rs:
```rust
/// Ended background helpers, reported by themselves: their lines, then one
/// request with their answers, which the model reports.
fn deliver_helpers(s: &mut Session) {
    let ended = s.jobs.take_ended();
    if ended.is_empty() {
        return;
    }
    let color = s.ui.borrow().out_color;
    for (n, label, e) in &ended {
        println!("{}", paint(color, Style::Dim, &rak::helper_jobs::finished_line(*n, label, e)));
        s.agent.usage.add(e.usage);
        s.helper_calls_total += e.tool_calls;
    }
    println!();
    s.extra = Some(rak::helper_jobs::delivery_text(&ended, &s.jobs.running()));
    run_one(s, &rak::helper_jobs::delivery_title(&ended));
}

/// What a request the person sends carries: answers that ended meanwhile, or
/// the note that helpers still run.
fn helpers_extra(s: &mut Session) -> Option<String> {
    let ended = s.jobs.take_ended();
    let running = s.jobs.running();
    if ended.is_empty() {
        return (!running.is_empty()).then(|| rak::helper_jobs::running_note(&running));
    }
    let color = s.ui.borrow().out_color;
    for (n, label, e) in &ended {
        println!("{}", paint(color, Style::Dim, &rak::helper_jobs::finished_line(*n, label, e)));
        s.agent.usage.add(e.usage);
        s.helper_calls_total += e.tool_calls;
    }
    Some(format!("(Also, from rak, not typed by the person:)\n{}", rak::helper_jobs::delivery_text(&ended, &running)))
}
```
Before the phone `run_one(s, &line)` (~221) and the typed `run_one(s, &input)` (~270), add `s.extra = helpers_extra(s);`.

```rust
/// Pure — unit-tested. /helpers: each background helper and where it is.
pub fn helper_lines(views: &[rak::helper_jobs::JobView]) -> Vec<String> {
    if views.is_empty() {
        return vec!["No background helpers in this chat.".to_string()];
    }
    let mut lines: Vec<String> = views
        .iter()
        .map(|v| {
            let state = match v.ended {
                None => {
                    let calls = if v.tool_calls == 1 { "1 tool call".to_string() } else { format!("{} tool calls", v.tool_calls) };
                    let step = if v.last_step.is_empty() { String::new() } else { format!(" · {}", v.last_step) };
                    format!("running {}m {}s · {calls}{step}", v.seconds / 60, v.seconds % 60)
                }
                Some(word) => format!("{word}, {}", if v.delivered { "reported" } else { "not yet reported" }),
            };
            format!("{}  {}  {state}", v.number, v.label)
        })
        .collect();
    lines.push("/helpers stop N · /helpers stop all".to_string());
    lines
}

/// /helpers, /helpers stop N, /helpers stop all.
fn helpers_command(s: &mut Session, args: &str) {
    let words: Vec<&str> = args.split_whitespace().collect();
    match words.as_slice() {
        [] => {
            for line in helper_lines(&s.jobs.snapshot()) {
                println!("{line}");
            }
        }
        ["stop", "all"] => {
            s.jobs.stop_all();
            println!("Stopping them; each one's report says it was stopped.");
        }
        ["stop", n] => match n.parse::<usize>() {
            Ok(n) if s.jobs.stop(n) => println!("Stopping helper {n}; its report says it was stopped."),
            _ => println!("No running helper {n}: /helpers lists them with their numbers."),
        },
        _ => println!("Usage: /helpers, /helpers stop N, /helpers stop all"),
    }
}

/// Quitting with background helpers working: they end with rak, so ask once.
fn may_quit(s: &Session) -> bool {
    let count = s.jobs.running_count();
    if count == 0 || !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        s.jobs.stop_all();
        return true;
    }
    let what = if count == 1 { "1 helper is".to_string() } else { format!("{count} helpers are") };
    print!("{what} still working; quitting stops {}. Quit? [y/N] ", if count == 1 { "it" } else { "them" });
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let mut answer = String::new();
    let _ = std::io::stdin().read_line(&mut answer);
    let quit = matches!(answer.trim().to_lowercase().as_str(), "y" | "yes");
    if quit {
        s.jobs.stop_all();
    }
    quit
}
```
Dispatch (~1124): `"helpers" => helpers_command(s, args),`.

**commands.rs**: in `HELP`, `("/helpers", "helpers working in the background"),` next to `/jobs`. In details, `("/helpers", "/helpers stop N (or all) stops them."),`. In `KNOWN`, `"/helpers",`. If menu.rs keeps its own list (~256), check it.

- [ ] **Step 4: Run the tests**

Run: `cargo test 2>&1 | grep -E "test result|FAILED|panicked"`
Expected: all pass. Existing footer tests need the new `0` argument.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt && cargo clippy --all-targets -- -D warnings
git add -A src
git commit -m "Chat: ended background helpers are reported at an empty prompt or with the next request; /helpers; quitting asks while they work

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

### Task 6: End-to-end check in a pseudo-terminal

**Files:**
- Create: `bench/background/fake_model.py`: a scripted OpenAI-style server.
- Create: `bench/background/e2e.py`: drives `target/debug/rak` with `bench/terminal/ptycheck.py`.
- Create: `bench/background/README.md`: what it checks and how to run it.

**Interfaces:**
- Consumes: everything above; `ptycheck.Session(argv, cwd, env=…)`, `.send(text)`, `.wait_for(text, timeout)`, `.screen()`, `.close(bytes)`. Read the top of bench/terminal/ptycheck.py for the exact signatures; extend it there only if needed.

- [ ] **Step 1: Write the fake model server**

`fake_model.py PORT LOG`: stdlib `http.server` on 127.0.0.1:PORT. For each POST to `/v1/chat/completions`, it appends one JSON line to `LOG`: `{"helper": bool, "last_user": str}`. It answers SSE when `"stream": true`, else JSON, as `tests/cli.rs` `first_request` does. For other paths (e.g. `/v1/models`, `/api/show`) it answers 404.
Rules, in order:
1. The system prompt contains "You are a helper:" → sleep 3 s, answer `HELPER-ANSWER: 3 dead links`.
2. The last message is a tool result → answer `STARTED-OK`.
3. The last user message contains `Background helper` → answer `REPORTED-OK`.
4. The last user message contains `in the background` → one tool call to `delegate` with arguments `{"task":"check every link in docs/","background":true}`.
5. Otherwise → answer `PLAIN-ANSWER`.

Streamed tool call chunk:
```
data: {"choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"c1","type":"function","function":{"name":"delegate","arguments":"{\"task\":\"check every link in docs/\",\"background\":true}"}}]},"finish_reason":null}]}

data: {"choices":[{"index":0,"delta":{},"finish_reason":"tool_calls"}]}

data: [DONE]
```

- [ ] **Step 2: Write the scenario**

`e2e.py`:
1. `cargo build` first (debug). Make a temp HOME and project folder. Start `fake_model.py` on a free port.
2. Run `target/debug/rak -m test-model --base-url http://127.0.0.1:PORT/v1` in the project, with env `HOME`, `TERM=xterm-256color`, `RAK_TEST_HELPER_LIMIT=3`.
   - If a first-run question appears (the profile offer), answer it with Enter / `n` and note it in the README.
3. Send `check links in the background\r` → wait for `STARTED-OK`; the screen shows `1 helper working · /helpers`.
4. Send `quick question\r` → wait for `PLAIN-ANSWER`; the logged `last_user` contains `(Background helpers still running: 1 "check every link in docs/"`.
5. Wait (≤ 10 s) for `REPORTED-OK` with nothing typed. The screen has `● helper 1 finished: check every link in docs/`. The logged request contains `Background helper 1 ("check every link in docs/") finished. Its answer:` and `HELPER-ANSWER`.
6. Send `again in the background\r` → `STARTED-OK`. Type `half` (no Enter). Wait for `its answer goes with your next message`. Check `half` is still on the prompt line. Send ` typed\r`. The logged `last_user` starts with `half typed` and contains `(Also, from rak, not typed by the person:)`.
7. Send `/helpers\r` → the screen lists `1  check every link in docs/  done, reported`.
8. Send `slow in the background\r`, then Ctrl-D. The screen asks `1 helper is still working; quitting stops it. Quit? [y/N]`. Send `y\r`. rak exits with 0 within 3 s.
9. Print PASS/FAIL per step; exit 1 on any failure. Always kill the server and rak.

- [ ] **Step 3: Run it**

Run: `python3 bench/background/e2e.py`
Expected: every step PASS. A failure is a bug in Tasks 1–5: fix it there, with a test where one can be written, and run again.

- [ ] **Step 4: Run it on Linux too**

Run it in a container with the Linux build, as done for the installer check: `docker run --rm -v "$PWD":/src -w /src rust:1 bash -c "cargo build && python3 bench/background/e2e.py"`. Use the same image as earlier Linux checks if a Dockerfile exists under bench/.
Expected: every step PASS.

- [ ] **Step 5: Commit**

```bash
git add bench/background
git commit -m "bench/background: end-to-end check of background helpers in a pseudo-terminal

Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>"
```

---

## After the tasks (the controller, not a subagent)

1. A final whole-branch review against the spec and Global Constraints.
2. The spec's "Checks before release" 1, 3, 4 and 5: real models (kimi, glm) in a real terminal. Write the results into the spec's Outcome. Ask the owner before the docs, README, manual and release.
