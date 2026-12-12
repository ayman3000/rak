# Small-Window Mode Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** When the context window is 16,384 tokens or fewer, rak fits its work into it: fewer tools sent, tool results sized to the window, and a budget for the whole next request that keeps room for the reply and shortens new results instead of dropping them. Normal windows are unchanged.

**Architecture:** Three independent pieces, each testable on its own. (1) The agent's per-call budget subtracts a reply reserve, and its last resort shortens the newest tool results proportionally instead of replacing them with stubs. (2) `Ctx` carries a result cap that `read_file`, `run_shell` and `search_files` respect; it is set from the window. (3) The session prepares small-window tool groups; the agent applies them (and the cap) at the start of any request whose window is small, so a window lowered by the re-check is handled from the next request.

**Tech Stack:** Rust, `serde_json`. Tests in-file. Benchmarks: Python, local Ollama, and the friend's runner (llama.cpp).

**Spec:** `docs/superpowers/specs/2026-12-12-small-window-mode-design.md` (owner's revisions included).

## Global Constraints

- Small-window mode: window in use ≤ 16,384 (`rak::agent::SMALL_WINDOW`). Decided at the start; when the re-check lowers the window into range, applies from the next request.
- Tools always sent in small mode: `read_file`, `edit_file`, `write_file`, `run_shell`, `search_files`, `todo`. Everything else is deferred in groups (existing `load_tools`); MCP servers' tools all deferred. A deferred tool called directly still runs.
- Result cap in small mode: `window × 3 / 4` characters (rak's estimate is 3 characters per token), never above today's caps (read_file 40,000, run_shell 10,000, search output today's). 6,144 at 8K; 12,288 at 16K.
- **Only in small-window mode (window ≤ 16,384):** a reply reserve of `clamp(window / 8, 1_024, 4_096)` tokens (1,024 at 8K; 2,048 at 16K); and when the next request doesn't fit: oldest outputs first (as today), then summarize (as today), then **shorten** the newest step's results proportionally (head and tail, each keeping its tool-call id, with a note on where it was cut and how to read the rest).
- **Never a stub for the newest results.** If the smallest valid request (prompt + definitions + newest results each at its minimum excerpt + reserve) is still over the window, no request is sent: the run stops with a plain diagnostic (the window, what takes the room, what to do).
- **Above 16,384, the budget, the summarizing and the dropping are exactly today's.** Two regression tests: definitions/prompt/caps unchanged; and a nearly full normal window (32,768) is trimmed and summarized at the same point and to the same result as before.
- **Normal windows (> 16,384): tool definitions, prompt and caps exactly today's** — a regression test checks it.
- **No README performance claim** in this plan. The README changes only after the GPU comparison, and only with what it showed (completion first).
- Judge by task completion first, efficiency second.
- No new dependencies. `cargo test`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check` clean after every task.
- Commit messages end with a blank line, then `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## File Structure

- `src/agent.rs`: `reply_reserve`, the budget, `shrink_newest_results` (pure), `fit`'s last step; applying small-window groups and the cap at the start of `run`.
- `src/tools/mod.rs`: `Ctx` result cap (`set_result_cap`, `result_cap`), `small_window_cap` (pure).
- `src/tools/fs.rs` (`read_file`, `search_files`), `src/tools/shell.rs` (`run_shell`): respect the cap.
- `src/cli/session.rs`: build the small-window groups; leave out the big-projects and delegate notes in small mode; the start note's extra sentence.
- `bench/small_window/`: `analyze.py` (reads rak logs: calls, summaries, refused requests, every read's path, range and size, re-reads after a summary) and `README.md` (commands for the friend's GPU run).
- `docs/providers.md`.

---

### Task 1: A budget for the whole next request (small windows only)

**Files:** `src/agent.rs` (the turn loop's `budget_for` ~line 645; `fit` ~line 946; a new outcome or failure message for the diagnostic; tests).

**Interfaces — produces:** `pub fn reply_reserve(window: usize) -> usize` (tokens; used only when `window <= SMALL_WINDOW`); `pub fn shrink_newest_results(messages: &mut [Value], over_chars: usize, floor_chars: usize) -> usize` (pure; shortens the results after the last assistant message with `tool_calls`; returns how many chars it freed); `pub fn minimum_request_chars(messages: &[Value], definitions_size: usize, floor_chars: usize) -> usize` (pure: the smallest valid request in chars, with the newest results at the floor).

Order matters here: the owner asked to **write the concrete nearly-full-8K test first and see it fail**, and to have a normal-window regression test against the old behaviour **before** changing `fit`.

- [ ] **Step 1: The normal-window regression test, against the old behaviour (must PASS before any change)**

Build a nearly full conversation at window 32,768 with the module's `setup` (a Script model; the summary call answers "SUMMARY"): enough earlier tool outputs that `fit` must drop some and then summarize. Run the agent's budget computation and `fit` exactly as `run` does (read `run` ~line 640-660), and record the result: which messages became stubs, whether a summary happened, the final message count and total size, the notes emitted. Assert those recorded values literally in the test (they are today's behaviour). Run it on the current code: it must pass. Commit it alone: "Test: a nearly full normal window is trimmed and summarized as today".

- [ ] **Step 2: The nearly-full-8K test (must FAIL now)**

```rust
    #[test]
    fn a_nearly_full_8k_window_keeps_room_for_the_reply_and_shortens_new_results() {
        // window 8,192; reserve 1,024 tokens; budget (8,192 - 1,024) * 3 chars minus the definitions.
        // Earlier conversation: user request + several old read results that nearly fill the budget.
        // Last step: an assistant message with three tool calls (two read_file, one run_shell), then three
        // results of 5,000 characters each: each under the 6,144 per-result cap, together over the budget.
        // After `fit` (as `run` calls it):
        //   - conversation_size + definitions <= (8,192 - 1,024) * 3            (room for the reply)
        //   - the old outputs were dropped/summarized first                     (as today)
        //   - the three new results are shortened, each still answering its tool_call_id,
        //     each containing the "cut" note, none equal to a drop stub ("[output of ...")
    }
```

Write it fully (build the messages with `json!`, as other tests in the file do). Run it: it must fail on today's code (today there is no reserve, and the last fallback stubs the newest outputs). Paste the failing output in the task report.

- [ ] **Step 3: The minimum-request test (must FAIL now)**

An 8K window where the prompt + definitions + the three newest results at the floor (say 400 chars each) + the reserve are already over the window (make the newest results' calls many, or the system prompt long). Run one `run` step with a Script model: assert no model call is made after the step (the Script records calls), and the run ends with `Outcome::Failed(msg)` where `msg` names the window and says what takes the room and what to do. Run it: must fail today.

- [ ] **Step 4: Implement, small windows only**

```rust
/// Tokens kept free for the model's reply in a small window: an eighth of
/// it, at least 1,024 and at most 4,096.
pub fn reply_reserve(window: usize) -> usize {
    (window / 8).clamp(1_024, 4_096)
}
```

Budget in `run`:

```rust
        let budget_for = |window: usize, definitions_size: usize| {
            let usable = if window <= SMALL_WINDOW { window.saturating_sub(reply_reserve(window)) } else { window };
            usable.saturating_mul(CHARS_PER_TOKEN).saturating_sub(definitions_size).max(1)
        };
```

`fit`: keep today's three stages for windows above `SMALL_WINDOW` unchanged (the same calls, in the same order). For small windows, the last stage becomes: compute what's over; `shrink_newest_results(&mut self.messages, over, FLOOR)` with `FLOOR = 400`; each shortened result keeps head and tail in a share proportional to its length, joined by `[cut here: N characters left out. Read the rest with offset/limit or start_line/end_line, or run a narrower command.]` (for `read_file` results name offset/start_line; for others "a narrower command"); note `context is still full: shortened {n} new tool outputs to fit`. If still over, check `minimum_request_chars(...) + reserve_chars > window_chars`: if so, stop the run with `Outcome::Failed` and the diagnostic, e.g. "The {window}-token window is too small for this step: the prompt and tools take about {a} tokens, the conversation {b}, the newest results {c} even when shortened, and {reserve} are kept for the reply. Use a larger window (or --context if the number is wrong), or ask for something narrower." (`fit` may need to return a result the loop checks; adapt.) Never stub the newest results in small mode.

- [ ] **Step 5: All three new tests pass, and the Step-1 regression test still passes unchanged**, then the full suite, clippy, fmt.
- [ ] **Step 6: Commit** — "Small windows: room kept for the reply, new results shortened instead of dropped, and a clear stop when even that can't fit".

---

### Task 2: Tool results sized to the window

**Files:** `src/tools/mod.rs` (`Ctx`), `src/tools/fs.rs` (`ReadFile::run` ~line 40-63, `SearchFiles` output), `src/tools/shell.rs` (`max_output_chars` use ~lines 317, 383, 430); tests in each.

**Interfaces — produces:** `pub fn small_window_cap(window: usize) -> Option<usize>` (None above 16,384; else `window * 3 / 4`); `Ctx::set_result_cap(&self, Option<usize>)`, `Ctx::result_cap(&self) -> Option<usize>` (an `AtomicUsize`, 0 = none, so helpers' `limited_to` clones share it — check `limited_to` copies or shares the field and make it share).

- [ ] **Step 1: Tests first**

```rust
    #[test]
    fn the_result_cap_follows_the_window() {
        assert_eq!(small_window_cap(8_192), Some(6_144));
        assert_eq!(small_window_cap(16_384), Some(12_288));
        assert_eq!(small_window_cap(16_385), None);
        assert_eq!(small_window_cap(262_144), None);
    }
```

In fs.rs: with `ctx.set_result_cap(Some(6_144))`, `read_file` of a 30,000-character file returns at most 6,144 characters of content plus the existing "call again with offset … for more" annotation; with no cap, the same file comes back whole as today (regression). A `start_line`/`end_line` read is capped the same way with its "call again with start_line … for more" note. In shell.rs: output of 20,000 characters is cut to the cap (head and tail) when a cap is set, to 10,000 as today when not.

- [ ] **Step 2: See them fail.**
- [ ] **Step 3: Implement** — read the cap at each use: `let limit = ctx.result_cap().map_or(DEFAULT_LIMIT, |c| c.min(DEFAULT_LIMIT))` passed into `ReadSlice` (adapt `ReadSlice::new` to take the effective default instead of the constant, keeping its behaviour for `None`); `run_shell` uses `self.max_output_chars.min(cap)`; `search_files` and `list_dir`, if they cap their output by characters, use the same min. Update `read_file`'s description: "In a small window, long files come back in parts: read the next part with offset."
- [ ] **Step 4: Tests pass**, full suite, clippy, fmt.
- [ ] **Step 5: Commit** — "Tool results sized to a small window: read_file, run_shell and search_files keep within a quarter of it".

---

### Task 3: Fewer tools in a small window, and the start note

**Files:** `src/cli/session.rs` (where tools are assembled ~line 740-880: `big_projects`, the delegate note, `connected.to_defer()`, `agent.defer(deferred)`; `small_window_note` ~line 442), `src/agent.rs` (a field for the prepared groups; applying them in `run`), tests in both.

**Interfaces — produces:** `pub fn small_window_groups(tool_names: &[&str]) -> Vec<ToolGroup>` (pure, in session.rs: given the names of the tools that exist, the groups for the ones not in the always-sent six; a group only lists tools that exist); `Agent.small_window: Option<SmallWindow>` with the groups to defer and a flag that it was applied; applied at the start of `run` when `self.config.context_window <= SMALL_WINDOW` and not yet applied: `self.defer_more(groups)`, `self.ctx`-or-tools result cap set to `small_window_cap(window)` (the agent may not hold `Ctx`: pass a closure from the session, like the other hooks, that sets the cap).

Groups (only with the tools that exist in the run):
- `explore`: "list folders and map a codebase" — `list_dir`, `code_map`
- `patch`: "apply a unified diff" — `apply_patch`
- `helpers`: "hand a job to a helper with its own context" — `delegate`
- `web`: "fetch a page, search the web" — `fetch_url`, `web_search`
- `media`: "look at an image" — `view_image`
- `skills`: "use a saved skill or an engine" — `use_skill`, `use_engine`, `save_skill`, `set_skill`
- `memory`: "remember facts, save routines and tools" — `remember`, `save_routine`, `save_tool`, `past_chats`, `ask`, `snap` (any of these that exist)
- MCP: every connected server's tools deferred (`connected.to_defer()` for all servers, not only large ones).

- [ ] **Step 1: Tests first**
  - `small_window_groups` with the full default tool list: the six always-sent tools appear in no group; every other tool appears in exactly one group; groups with no existing tool are left out.
  - **The normal-window regression test:** build the session's tool definitions and system prompt for window 262,144 (and 16,385) the way a run does, and compare to the values produced by the code before this change — record them as a snapshot in the test from `main` (run the same builder on `main` first, paste the serialized definitions' names + total length and the prompt's exact text length and hash). Equal. (If the builder isn't reachable from a test, extract the assembly into a function `fn build_tools_and_prompt(...)` without changing behaviour, in a separate preceding commit with the snapshot test proving no change.)
  - Small window (8,192): definitions sent are exactly the six plus `load_tools`; the prompt has the group lines, and lacks the big-projects note and the delegate note.
  - The re-check lowering the window from 40,960 to 8,192 in one request: the next request is sent with the small set.
  - `small_window_note` at 8,192 ends with " rak sends fewer tools and reads files in parts to fit it."; above 16,384 None as today.
- [ ] **Step 2: See them fail.**
- [ ] **Step 3: Implement.** Measure the first request at 8K with the release build and a one-word request (`--context 8192`, kimi through Ollama is fine): target ≤ 2,000 tokens (today 3,511 with a real task prompt; record both a one-word and the ledger prompt). Put the numbers in the commit message.
- [ ] **Step 4: Tests pass**, full suite, clippy, fmt.
- [ ] **Step 5: Commit** — "Small-window mode: the six core tools sent, the rest in groups loaded when needed; said at the start".

---

### Task 4: Measurement tools, a local rehearsal, the normal-window check, docs

**Files:** create `bench/small_window/analyze.py`, `bench/small_window/README.md`; modify `docs/providers.md`.

- [ ] **Step 1: `analyze.py`** — reads one or more rak `--log` JSONL files (and Pi's not needed). Per run: model calls (`model_call` events), summaries (`note` events starting "context is full: summarizing"), shortened/dropped notes, refused requests (errors in `finish`/notes, e.g. "exceeds the available context" / HTTP 400 from llama.cpp), elapsed seconds, and for every `read_file` call: path, `offset`/`limit`/`start_line`/`end_line`, the result's size in characters (from the matching `tool_result`), and a classification: *next part* (range starts where the previous read of that path ended), *re-read after a summary* (same or overlapping range read again after a summary note), *re-read* (otherwise overlapping), *first*. Prints a per-run table and totals. Test it on today's friend logs (`…/scratchpad/friend-report/.../results/rak-*/home/rak.jsonl`) — note those predate the size field: compute sizes from `tool_result` text.
- [ ] **Step 2: `README.md`** for the friend: exact commands for his runner (he has `run_benchmark.py`, `score_benchmark.py`; `RAK_BIN` selects the binary; it passes `--context 8192`). Two binaries: rak alpha.72 (the release) and this branch's build (Linux aarch64/x86_64 musl: build with the release workflow's targets, or `cross`, or ask the owner to attach a build). Alternate the two, 3–5 runs each, a fresh task copy and fresh home per run (his runner already does), `--log` kept per run. Then: `python3 analyze.py results/*/home/rak.jsonl` and `score_benchmark.py`. What to send back: for every run, hidden checks passed **out of 15** (the ledger task has 15 per run), calls, summaries, refused requests, time, and the analyze output; and the totals per binary labelled as totals, **out of 15 × the number of runs** (45 for three runs, 75 for five). The scorer's `hidden_tests_passed` is that total. State plainly: completion first; fewer calls only count if completion is at least as good.
- [ ] **Step 3: Local rehearsal** — recreate an 8K local model (`printf 'FROM qwen2.5:latest\nPARAMETER num_ctx 8192\n' > Modelfile; ollama create qwen2.5-8k -f Modelfile`), run the friend's ledger task (copy at `…/scratchpad/friend-task/ledger`) with `bench/against_pi.py --tasks-dir <it> --agents rak-base,rak --rak-base <alpha.72 binary> --rak <this build>` adding `--context 8192` through a wrapper script for both, 3 runs each; and analyze the logs. Remove the `qwen2.5-8k` model afterwards. Report every run; this rehearsal doesn't decide anything (small local models may fail either way).
- [ ] **Step 4: Normal windows** — small tasks once on kimi-k2.6:cloud, rak-base (alpha.72) vs rak (this build): same results within noise, same calls/tokens within noise.
- [ ] **Step 5: Docs** — docs/providers.md, the context window section: small-window mode (when it's on, the six tools, the groups, the result cap, the reply reserve and shortened results). No README change.
- [ ] **Step 6: Commit and report** — the report lists every rehearsal run and the normal-window check, and says the GPU run is pending. Don't merge, push or release.
