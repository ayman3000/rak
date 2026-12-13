# First-Run Fixes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development. Steps use checkbox (`- [ ]`) syntax.

**Goal:** remove the points where a new user gets stuck in the first ten minutes (test of alpha.73, 2026-12-13).

**Source:** the first-ten-minutes report (docs/superpowers/plans/2026-12-13-first-run-report.md), items #1–#6 and #10, approved by the owner. #7 (setup model list) is out of scope.

**Architecture:** small, independent changes to setup, start-up messages, the approval prompt, the thinking line, and the README order.

## Global Constraints

- Requests to the model stay byte-identical (prompt and tool definitions): these are UI and setup changes only.
- Plain words, no jargon; every message says what to do next.
- TDD: each behaviour change has a test written first and seen failing.
- `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` clean before each commit. No new crates.
- README: no competitor comparisons; no performance claims beyond what docs/benchmarks.md already supports.

---

### Task 1: Setup finds Ollama at OLLAMA_HOST (#1)

**Files:** `src/cli/setup.rs` (`running`, `host_port`, the model listing for a picked provider), possibly `src/providers.rs` (reuse its OLLAMA_HOST → address function, `src/providers.rs:45`).

- Setup uses the same address for `ollama` that chat and `-m` use: OLLAMA_HOST when set (via the existing function in providers.rs), else the built-in one. Both the "running" check and the model list use it, and the saved setting makes later runs go there too (check how `rak -m X` already picks OLLAMA_HOST; setup must not save a localhost address over it).
- `running()` resolves host names (`ToSocketAddrs`), not only IP literals, with the same short timeout.
- The row for a remote Ollama reads `ollama — running at HOST:PORT`; the "not running" row adds `on another machine? set OLLAMA_HOST=host:port`.
- Tests: OLLAMA_HOST with a host name and port → the address setup checks and lists from; a host name resolves in `running()` (use a local listener bound on 127.0.0.1 and the name `localhost`); the hint text on the not-running row.

### Task 2: Messages a newcomer can act on (#2, #4, #5, #6)

**Files:** `src/cli/thinking.rs`, `src/cli/session.rs` (~579-584 usage error; chat start-up), `src/cli/approval.rs:211`, the retry message in the provider/agent retry path (find "retrying model call").

- #2 Silent model: when the Thinking line has shown nothing new for 60 s, it adds once, dim: `no output for 1m — small local models are often slow or can't use tools; Esc stops, /model picks another`. Test the pure text function and the 60 s threshold.
- #4 Server down: a refused connection is retried at most once; the message is printed whole once, and names where the address came from (`--base-url`, `RAK_BASE_URL`, `OLLAMA_HOST`, or the provider's default). Test the message builder and the retry count for "connection refused".
- #5 Wrong model at chat start: when a chat starts with a model the server's list doesn't have (and the list could be fetched), say so before the first prompt and open the existing model picker (alpha.71's picker); only suggest models that are on that server's list; fix the doubled period. One-off runs: the existing error, without the off-list suggestion. Test with a fake server's /v1/models.
- #6 Not set up: `rak "say hi"` with no model anywhere prints `rak isn't set up yet: run rak setup (or just rak for a chat that sets itself up), or pass -m NAME.`, exit code 2 kept, no extra "Try rak --help". Test it (tests/cli.rs style).
- Approval prompt: change the line to end `… [A] everything this session (then Enter) › ` — only the hint; keys unchanged. Update the existing approval tests' expected strings.

### Task 3: README order and OLLAMA_HOST (#3, #10)

**Files:** `README.md`.

- Order for a newcomer: pitch → See it work → Install → Quick start → Why rak → Features → … ; "What's new" moves below Quick start, keeping only the latest release expanded and the rest in the existing `<details>`.
- Quick start gets one line: Ollama on another machine → `export OLLAMA_HOST=host:port` before `rak setup`.
- Mention `rak update` where updating is described if missing.
- No content lost: every section still present; anchors used elsewhere in the README or docs still resolve (check `](#...)` links).
