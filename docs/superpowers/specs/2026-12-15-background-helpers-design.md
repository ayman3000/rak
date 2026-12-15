# Background helpers, and a model for helpers

Status: DESIGN, 2026-12-15. Approved in outline by the owner; this spec is for review.

## The problem

1. **A helper blocks the chat.** `delegate` (src/delegate.rs) runs its helpers
   inside the tool call (`run_all`, `std::thread::scope`), so the reply, and the
   prompt, wait until every helper is done. A ten-minute search is ten minutes
   of not talking to rak.
2. **Helpers can only use the chat's model.** `Helpers::make`
   (src/cli/session.rs:1206) builds every helper on `helper_model`, which
   `/model` keeps equal to the chat's model. There is no way to chat with a
   strong model and send helpers to a cheaper one, and a chat on a model on
   this machine gets one helper at a time.

Naseem solved (1) with background jobs (SwiftAgentKit `delegate_task`
`background: true` + `BackgroundJobCenter`), and (2) with model roles. This
spec brings both to rak, simpler where a terminal needs it.

## What the person sees

### A model for helpers

```
$ rak --helper-model glm-4.6 --helper-provider ollama-cloud
```
or `/settings` → "Helpers: provider" / "Helpers: model". From then on every
helper, in the foreground or the background, runs on that model. Unset (the
default), helpers use the chat's model, exactly as today.

### Background helpers

```
❯ check every link in docs/ in the background, I want to keep working on the parser
  ↳ delegate  (background) check every link in docs/…
Started helper 1 in the background. I'll tell you what it finds.

❯ why does parse_keys drop the last key?        ← the prompt is free at once
…normal reply…

● helper 1 finished: check every link in docs/…  · 9 tool calls · 41k tokens
Helper 1 found 3 dead links: …                    ← the model's short report
```

- Under the prompt, while any run: `2 helpers working · /helpers`.
- If the person is typing when a helper finishes, nothing interrupts them. A
  dim line appears above the prompt, `● a background helper finished; its answer
  goes with your next message, or by itself if you clear the line` (several:
  `● N background helpers ended; their answers go with your next message, or by themselves if you clear the line`),
  and the result goes to the model together with what they send; if they
  clear the line instead, it is delivered by itself.
- `/helpers` lists them; `/helpers stop 1` or `/helpers stop all` stops them.
- Esc / Ctrl-C during a reply stops that reply only, never a background helper.
- Quitting (Ctrl-D, `/exit`) with helpers running asks once:
  `2 helpers are still working; quitting stops them. Quit? [y/N]`.

## Design

### Part A: the helper model

**Settings and flags** (same pattern as the vision model):

| Flag | Setting | Default |
|---|---|---|
| `--helper-provider NAME` | `RAK_HELPER_PROVIDER` | the chat's provider |
| `--helper-model NAME` | `RAK_HELPER_MODEL` | none: the chat's model |

- Precedence: flag, then setting. Empty means unset.
- `/settings` gets two rows, "Helpers: provider" (`Kind::Provider`) and
  "Helpers: model" (`Kind::Model { provider_setting: "RAK_HELPER_PROVIDER" }`),
  both `now: true`; listed in `settings.rs` KNOWN and `.env.example`.
- **Resolution:** a new `make_helper_backend(o) -> Result<Option<(Backend, String, usize)>, String>`
  in session.rs, modelled on `make_vision`: on the helper provider if given,
  else the main provider (`base_url` cleared when the provider differs); the
  window from `window_for`. A helper on the helper model gets no effort and
  no reply cap (`effort = None`, `effort_auto = false`, `max_tokens = None`,
  as `make_vision` does): they were set for the chat's model. With no helper
  model, helpers keep the chat's effort and cap as before
  (`helper_make_options`, from `Session::helper_place`).
- **Where it plugs in:** `helper_model` (`Rc<RefCell<(Backend, String, usize)>>`)
  already holds what `Helpers::make`, `limit` and `begin` use. Rules:
  - At start: the helper model when one is set, else the chat's model.
  - `/model` (chat.rs:673, :746; session.rs:1350, :1373) updates it **only
    when no helper model is set**. These four places call one new function,
    `sync_helper_model(s)`, instead of writing the tuple directly.
  - Changing either helper setting in `/settings` re-resolves it at once.
- **Concurrency follows the helper model**: `limit()` already reads
  `helper_model`, so a chat on a local model with a cloud helper model gets 2
  or 3 helpers at once instead of 1. No code change beyond the above.
- **Errors:** when the helper model can't be used (no key, unknown provider),
  rak says so at start in yellow, `The helper model can't be used: <why>;
  helpers use the chat's model`, and carries on with the chat's model. (The
  vision model errors the same way: session.rs:742.)
- **Shown:** the start banner names it only when set (`helpers  ollama-cloud/glm-4.6`);
  `/model`'s output says which model helpers use when it differs from the chat's.

### Part B: background helpers

#### Where it is offered

The `background` parameter, and the sentence about it in `delegate`'s
description, exist only when **all** hold:
- a chat on a terminal (not a one-off `rak "task"`, not piped input);
- `delegate` is allowed (`--tools`);
- `RAK_BACKGROUND_HELPERS` is on (new on/off setting, default **on**; read at
  start, `now: false`, since changing the tools mid-chat would also void the
  prompt cache);
- the helper model allows more than one helper at once
  (`limit_for(helper backend) > 1`). A model on this machine serves one
  request at a time, so the chat and the helper would wait for each other.

Otherwise the tool's schema and description are byte-identical to today's.

**How many at once.** `limit_for` counts requests at once to one server, and
background helpers run beside the chat's own requests:
- background: `background_limit(limit, shares_chat_server)` (`Host::background_limit`).
  When helpers share the chat's server (no helper model, or one whose
  `base_url` is the chat backend's), `limit - 1`, at least 1; a helper model
  on another server gets the full `limit`. `sync_helper_model` keeps
  `Session::helper_place` (shared with `Helpers`) up to date for this.
- foreground, while background helpers run: `run_all` uses
  `foreground_workers(limit, running_background, count)`, what is left of
  `limit`, at least 1 and at most `count`.
- Offering is unchanged (`limit > 1`): on ollama-cloud (limit 2) with no helper
  model, one background helper at a time.

#### The tool (src/delegate.rs)

- `parameters()` gains, when offered:
  `"background": { "type": "boolean", "description": "Run in the background: return at once and deliver the answer later as a message of its own. Default false." }`
- `description()` appends, when offered:
  > Background: with `background: true` the helper runs in the background and
  > this call returns at once, so your reply can end and the person can keep
  > talking to you. Its answer arrives later as a message of its own; then tell
  > the person what came back. Use it for long, separate work that nothing in
  > your current reply needs, or when the person asks to keep talking
  > meanwhile. Never wait or check on a background helper, and never start the
  > same work again because its answer hasn't arrived. Background helpers are
  > read-only.
- `flag()` accepts `true`, `"true"`, `"yes"`, `1` (models send booleans every way).
- In `run_together` (and `run`), calls are split: background ones start jobs,
  the rest run through `run_all` as today. Results stay in call order.
- A background call's result, at once:
  `Started helper N in the background ("<label>"). Its answer will arrive as a message of its own; don't wait or check on it. Tell the person it has started.`
- Refused, with the reason as the tool result (nothing started):
  - with `writes`: `Background helpers are read-only. Drop "writes" to run it in the background, or run it in the foreground to let it change files.`
  - at the background limit (`background_limit`, below): `N helpers are already running in the background (the most at once for this model). Run this one in the foreground, or start it when one has finished.`
  - during a request rak sends by itself to report ended helpers (a delivery;
    `Host::background_paused`): `This request only reports what background helpers found, so no new background work starts now. Tell the person what came back; they can ask for more.`
    Otherwise a failing helper could be reported, started again and fail again
    with nobody at the keyboard. The schema and description stay as they are
    (changing tools mid-chat breaks the prompt cache); foreground calls still run.
- `label`: the task's first line, cut to 50 characters (`shorten`).

#### HelperJobs (new, src/helper_jobs.rs, in the library; apart from `ctx.jobs`, the run_shell servers)

```rust
pub struct HelperJobs(Arc<Mutex<State>>);   // Clone; shared by Delegate and the chat
struct State { next: usize, jobs: Vec<Job> }
pub struct Job { pub number: usize, pub label: String, pub started: Instant,
                 pub stop: Stop, pub tool_calls: usize, pub last_step: String,
                 pub end: Option<Ended>, pub delivered: bool }
pub struct Ended { pub outcome: JobOutcome, pub usage: Usage, pub summary: String }
pub enum JobOutcome { Answered(String), Failed(String), Stopped }
```

- `add(label, stop, limit) -> Result<usize, String>`: checks the limit (jobs
  without `end`), numbers the job (1, 2, … per chat). `step(number, text)`
  counts a tool call and keeps it as `last_step`; `finish(number, ended)`.
  `Delegate` owns the threads: one detached `std::thread` per job runs
  `run_helper`, and a second drains its messages into `step`.
- `running() -> Vec<(usize, String)>`, `take_ended() -> Vec<(usize, String, Ended)>`
  (marks them delivered), `stop(number)`, `stop_all()`, `list()` for `/helpers`.
- Pure functions, unit-tested:
  - `delivery_text(ended, still_running) -> String`
  - `running_note(running) -> String`
  - `finished_line(number, label, ended) -> String` (the `●` line)

#### A background helper's parts

- **Its own `Stop`.** `Host::make` gains a `stop: &Stop` parameter; the
  provider (`make_provider(..., stop)`) and `Helper.stop` use it. Foreground
  calls pass the chat's stop as now; background ones a fresh `Stop` kept in
  the `Job`. So Esc stops replies, `/helpers stop` stops jobs.
- **Read-only**: `make(None, …)`, the same tools a read-only helper has today
  (reading tools, plus `web_search` with a key, filtered by `--tools`). None
  needs approval, so a background helper never asks the person anything.
- **No fallback questions**: `falls_back: false`. A failed model ends the job
  with `Failed(why)`; the model is told and can run it again. (A question at
  an idle prompt would collide with typing.)
- Same caps as a foreground helper: 25 turns, `--helper-budget` input tokens.
- `run_helper` is reused as is; its `Ask` and `Approve` messages can't occur.

#### The chat (src/cli/chat.rs, src/cli/editor.rs)

- **Editor hook.** `Editor::set_news(Option<Box<dyn FnMut() -> News>>)`,
  polled with the same 250 ms wait the phone hook uses (editor.rs:493), and
  also checked once when `read_line` starts:
  ```rust
  pub enum News { Nothing, Ended, Count(usize) }  // Count: redraw the footer
  ```
  On `Ended`:
  - the line is empty (and no paste, history search or menu is in progress):
    `read_line` ends, returning an empty line, and `editor.take_deliver()`
    is then true (an empty line is already skipped by every caller, so no
    caller is surprised);
  - otherwise: a dim line above the prompt, the text kept, editing goes on.

  Only the main chat prompt sets the hook.
- **Delivering.** When `take_deliver()` is true, the chat prints each
  `finished_line`, then runs one request (`run_one`) whose task is the short
  title (`Background helper 1 finished: <label>`; what logs and the next-request
  guess see) and whose `s.extra` is `delivery_text(take_ended(), running())`.
  It is not added to the editor's history.
  While it runs, `Session::background_paused` (shared with `Helpers`) is set,
  through a guard (`PauseBackground`) that clears it when the request ends,
  however it ends.
- **`s.extra`** (new `Option<String>` on `Session`, taken once per request):
  `run_one` appends it to the model's text **after** `attach_images`, so a
  path in a helper's answer is never read as an image to attach.
- **Attached.** When the person sends a request and jobs have ended
  undelivered, `s.extra` is
  `(Also, from rak, not typed by the person:)\n<delivery_text>`, appended after
  what they typed.
  Slash commands never carry results; after one, the prompt comes back empty
  and delivery happens on its own.
- **While a reply runs**, results wait; the prompt that follows the reply
  delivers them at once (empty line) or with the next request.
- **Running note.** Each request sent while jobs run (and no delivery is in
  it) gets `running_note(running())` as its `s.extra`.
  Never in the system prompt, so the prompt cache holds.
- **Footer.** `welcome::input_footer` gains the count:
  `N helper(s) working · /helpers`. The `Count` news redraws it.
- **`/helpers`** (commands.rs, `HELP` and `KNOWN`; not `/jobs`, which already lists the servers run_shell started in the background):
  ```
  1  check every link in docs/…   running 2m 10s · 14 tool calls · read_file docs/usage.md
  2  map the auth flow…           done, reported
  /helpers stop N · /helpers stop all
  ```
  With none: `No background helpers in this chat.`
- **`/clear`, `/new`, `/resume`** while helpers run or have answers waiting:
  helpers belong to the terminal, not to a conversation, so their answers
  arrive in the chat now shown. One dim line says so
  (`helpers_after_switch`): `1 helper still working; its answer will arrive in this chat. /helpers stop all stops it.`,
  or for several `N helpers still working; their answers will arrive in this chat. /helpers stop all stops them.`,
  or with none running and answers waiting,
  `Answers from background helpers will arrive in this chat.`
- **Quitting** with jobs running: the question above; yes → `stop_all()` and
  leave without waiting for the threads; no → back to the prompt. Off a
  terminal no question (nothing is offered there anyway).
- **Costs.** A job's usage is added to the chat's totals when it ends (the
  same counters `delegate.usage` feeds now, session.rs:1866), and its
  `finished_line` shows the tokens.

#### Text the model receives

`delivery_text`, one block per job, joined by `\n\n---\n\n`:
- answered: `Background helper 1 ("<label>") finished. Its answer:\n\n<answer>`
- failed: `Background helper 1 ("<label>") failed: <why>`
- stopped: `Background helper 1 ("<label>") was stopped by the person before it finished.`

then
`(This message is from rak, not typed by the person. Tell them briefly what came back and anything they need to decide. Don't redo the work.)`
and, if others still run, the running note:
`(Background helpers still running: 2 "<label>", 3 "<label>". Their answers arrive on their own; don't wait for them.)`

## What stays the same

- With `RAK_BACKGROUND_HELPERS=off` and no helper model, every request to the
  model is byte-identical to today's (checked by a test comparing the request
  body, as the terminal-check work did).
- Foreground `delegate`, writing helpers, their approvals and fallback.
- One-off runs (`rak "task"`) never see `background`.

## Out of scope (v1)

- Writing helpers in the background (approvals at an idle prompt, file clashes).
- Fallback to another model inside a background helper.
- Jobs surviving a quit or carried into `rak -c`.
- Live step lines for background helpers (only `/helpers` shows progress).
- Mirroring a delivery's reply to the phone with `/remote` beyond what any
  reply already does (checked, not promised; see Checks).

## Tests (written first, seen failing)

- delegate.rs: `background` in the schema only when offered; a background
  call returns before its helper finishes (a fake model blocked on a channel);
  `writes` + background refused; the limit refused; `flag()` cases; mixed
  foreground and background calls keep their order.
- helper_jobs.rs: numbering; `take_ended` once only; `stop(n)` ends that job as
  `Stopped` and not the others; the chat's `Stop` doesn't reach a job;
  `delivery_text`, `running_note`, `finished_line` texts.
- session.rs: helper model resolution (flag > setting > none; other provider
  clears `base_url`); `sync_helper_model` keeps the helper model across
  `/model` when set, follows `/model` when not; an unusable helper model warns
  and falls back to the chat's model.
- editor.rs: `News::Ended` on an empty line returns `Deliver`; with text typed,
  the text is kept and the line printed.
- An offering function, pure: chat on a terminal, delegate allowed, setting on,
  limit > 1; and with it false, `delegate`.s schema and description equal
  today.s (one-off runs are already covered by tests/cli.rs `first_request`).
- End to end, in a pseudo-terminal (bench/background/e2e.py on
  bench/terminal/ptycheck.py, against a scripted fake model server): a
  background helper starts, a typed request runs while it works and carries
  the running note, the result is delivered by itself on an empty prompt, and
  attached to a half-typed line. Run by hand before merging, not by cargo test.
  The fake server is on 127.0.0.1, where the limit is 1; debug builds only
  (`cfg(debug_assertions)`) read `RAK_TEST_HELPER_LIMIT` in `Helpers::limit`
  to raise it. Release builds ignore it.

## Checks before release

1. **Do models use it well?** In a real terminal, kimi and glm, six prompts
   each: two that ask for background, two plain questions, two long searches
   with no mention of it. Wanted: background when asked; foreground for plain
   questions; no waiting, checking or repeated jobs; a short, correct report on
   delivery. Results written into this spec's Outcome.
2. **Typing**: a result arriving mid-line, mid-paste and during history
   search, on macOS and Linux.
3. **Effort with a different helper model**: an effort setting meant for the
   chat's model must not break a helper on another provider. Settled: the
   helper model gets no effort and no reply cap (as the vision model does).
4. **/remote**: a delivery while the phone is linked; note what the phone sees.
5. Idle cost: CPU with two jobs running and the prompt idle stays near zero
   (the 250 ms wait already exists for the phone).

## Docs at release (after asking)

docs/tools.md (`delegate`: background, read-only, `/helpers`), docs/usage.md
(helper model, `RAK_BACKGROUND_HELPERS`), `.env.example`, README What's new,
manual.

## Outcome (real models, 2026-12-15)

Check 1 and the idle-CPU part of check 5, run with kimi-k2.6:cloud and glm-5.2:cloud on ollama-cloud, a fresh chat per prompt, in a pty. Times are seconds from sending.

| Model | Prompt | Background used | Polled / waited / re-delegated | Delivery by itself, report ok | Start of helper (s) | Delivery (s after send) |
|---|---|---|---|---|---|---|
| kimi | A1 links + helper_jobs.rs | yes | no | yes: "All relative links valid, 21 files, 45 links" | 24 | 216 (report done 236) |
| kimi | A2 TODO/FIXME + limit_for | yes | no | yes, but the helper hit its budget; kimi said so and offered a grep | 8 | 111 (report 113) |
| kimi | B1 limit_for | no | no | n/a | n/a | n/a |
| kimi | B2 --helper-budget | no | no | n/a | n/a | n/a |
| kimi | C1 env reads | no (foreground) | no | n/a | n/a | n/a |
| kimi | C2 delegate vs helper_jobs | no (foreground) | no | n/a | n/a | n/a |
| glm | A1 links + helper_jobs.rs | yes | no | yes, but the helper hit its budget; glm checked 3 unconfirmed targets itself with one ls | 7 | 55 (report 63) |
| glm | A2 TODO/FIXME + limit_for | yes | no | yes: "no TODO or FIXME in src/" (correct) | 7 | 63 (report 65) |
| glm | B1 | no | no | n/a | n/a | n/a |
| glm | B2 | no | no | n/a | n/a | n/a |
| glm | C1 | no (foreground) | no | n/a | n/a | n/a |
| glm | C2 | no (foreground) | no | n/a | n/a | n/a |

- Background was used on all four prompts that asked for it, and on none of the eight others, including the two long searches (C1, C2): both models stayed in the foreground.
- No model waited, polled, or started a second helper; "already running" and the "only reports what background helpers found" refusal never appeared. The footer, the `● helper N finished` line and the model's report all came by themselves, within 1-3 seconds of the helper ending.
- Reports were short and correct. Two helpers (kimi A2, glm A1) hit their budget (23-31 tool calls, 350-410k tokens) on easy jobs; kimi said so and offered a grep, glm checked three unconfirmed link targets itself with one `ls` (a little redoing, acceptable).
- Helpers are heavy for what they are asked (kimi A1: 34 calls, 352k tokens, 212 s; kimi A2 found nothing in 23 calls). Not a defect of this feature, but a cost to know about.
- Idle cost (check 5, one helper running): CPU 0.0% in six samples over about 12 s, and no CPU time added over 10 s.
- Not yet done: check 1 with two helpers at once, checks 2 and 4 (typing, /remote).

### Live checks of the remaining gaps (2026-12-15)

Chat on kimi-k2.6:cloud (ollama-cloud, ollama.com), helpers on `--helper-provider ollama --helper-model glm-5.2:cloud`
(the local Ollama, proxying the cloud model), in a pty at 130 columns. `ollama` resolves to `http://localhost:11434/v1`
(OLLAMA_HOST overrides it), `limit_for` gives 2 and the server differs from the chat's, so the background limit is 2.
A logging proxy sat between rak and the local Ollama (through OLLAMA_HOST) and, for the effort check, between rak and
ollama.com (`--base-url`).

| Gap | Result | Evidence |
|---|---|---|
| 1. Helper model | pass | Banner row `helpers ollama/glm-5.2:cloud`; `/model glm-5.2` and back both said `Helpers stay on glm-5.2:cloud (the helper model).`; every helper request (41) went to glm-5.2:cloud on localhost. With `/effort high` and `--max-tokens 8000`: the chat's requests carried `reasoning_effort: high` and `max_tokens: 8000`, the helpers' only `model`, `messages`, `tools`. `--log` records the chat's steps, not helpers' requests; `ollama ps` doesn't list cloud models. |
| 2. Two at once | pass | kimi started both in one reply at the first ask; footer `2 helpers working · /helpers`; `/helpers` listed both running (in the stop check). Delivered one by one: the short one 17 s after sending, the long one 164 s (31 tool calls, 303k tokens). |
| 3. `/helpers stop N` | pass | With 5 and 6 running, `/helpers stop 5` → `Stopping helper 5; its report says it was stopped.`; `● helper 5 stopped: …` 6 s later (its model call ended first; the footer said 2 until then); kimi: "Helper 5 was stopped before it finished. Helper 6 is still running". Helper 6 finished and was reported normally; `/helpers`: `stopped, reported` / `done, reported`. |
| 4. `/clear` notice | pass | `1 helper still working; its answer will arrive in this chat. /helpers stop all stops it.`; the answer arrived in the cleared chat and kimi summarised it. `/resume 1` with a helper running: the same notice, the answer arrived in the resumed chat. |
| 5. Delivery refusal | pass | e2e steps 7c–7f (fake model): on a delivery the model calls `delegate` with `background: true`; the refusal reaches it, nothing starts, `REPORTED-AFTER-REFUSAL` ends the delivery. e2e 22/22 on macOS and on Linux (rust:1-bookworm). |

Fixed on the way (each with a failing test first):
- Keys typed while a reply ran sat unread until another key came: the prompt's wait between news checks (set in
  every chat) asked only the terminal, and esc.rs had already read those keys. A `/helpers` typed during a delivery
  ran a minute later, ahead of the next request. Not so before this branch.
- A background start refused during a delivery counted as a tool error to repair: after the model's report rak asked
  it to "fix the cause and try again", one more request and an invitation to redo the work in the foreground.

Noted, not changed:
- After `/resume`, kimi said a helper whose answer had gone to the cleared chat was "still running": the resumed
  conversation saw it start, not end. The delivery could say when no other helper runs.
- The next-request guess uses `helper_model`, so with a helper model it goes to glm with the chat's `max_tokens`
  (effort low as before); its comment says "the chat's model".
- A `/helpers` row with a long last step runs past the terminal width and wraps.
- Asked to "count the lines … in the background", kimi chose `run_shell` in the background; naming a background
  helper worked.
