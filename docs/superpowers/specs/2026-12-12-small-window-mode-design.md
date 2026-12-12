# Small-window mode

Date: 2026-12-12. Status: proposed, waiting for the owner's yes.

## The problem

With a small context window rak spends its work summarizing instead of fixing. A friend ran rak alpha.71
on a CSV-ledger task with Qwen4 35B on llama.cpp at 8,192 tokens, with `--context 8192`, so rak knew the
window. Median of three runs: 54 model calls, 22 summaries, 195K input tokens, 34 of 45 hidden checks; one
run made 27 summaries and read files 38 times, and one ended when a request of 10,654 tokens was refused.
With a normal window the same rak takes 5 or 6 calls on that task.

What fills an 8K window, measured and suspected:

1. **The fixed cost of every call (measured).** The first request was 3,511 tokens: the prompt and 14
   tool descriptions, 43% of the window.
2. **Tool results sized for big windows (a hypothesis).** `read_file` *can* return up to 40,000
   characters by default (src/read_slice.rs `DEFAULT_LIMIT`), about 13,000 tokens, more than the whole
   window; `run_shell` can keep up to 10,000 characters (src/tools/shell.rs). That is what a read could
   return, not what the friend's 38 reads did return: their sizes and ranges weren't recorded. The
   comparison below records them, to tell reading the next part of a file from reading the same lines
   again after a summary.
3. **No room kept for the reply, and the newest results dropped whole (from the code).** `Agent::fit`
   budgets the whole window minus the tool descriptions, so a request can fill the window and leave
   nothing for the answer (llama.cpp refuses such a request). When the conversation still doesn't fit, its
   last step replaces even the newest tool outputs with a stub; the model then lacks what it just read,
   which may be why it reads it again.

The window detection added in alpha.72 doesn't help here: rak already knew the window.

## The goal

When the window is small, rak fits the work into it: a smaller fixed cost and tool results that leave room
for the conversation. With a normal window nothing changes, byte for byte.

## The design

Small-window mode is on when the window in use is 16,384 tokens or fewer (`SMALL_WINDOW`, the threshold
the start note already uses). It is decided when the window is known at the start. When the re-check after
the first call (or a fallback) moves the window into or out of that range during a request, the mode
follows it from the next model call in that request: tools, groups, result cap and prompt.

### 1. Fewer tools sent

These stay: `read_file`, `edit_file`, `write_file`, `run_shell`, `search_files`, `todo`. The plan stays
because it measurably helps on long tasks (2026-12-11: the hardest requirement of the long task was met in
3 of 3 runs with it, 0 of 3 without), and a small window is where a model loses track most easily.

The rest go into tool groups the model loads when it needs them, through the existing `load_tools`
mechanism (src/agent.rs `defer`), one line each in the prompt: for example "explore: list folders, map a
codebase (list_dir, code_map)", "helpers: hand a job to a helper with its own context (delegate)",
"files: apply a diff (apply_patch)", "web: fetch a page (fetch_url)", "media: look at an image
(view_image)", "skills and engines (use_skill, use_engine)". MCP servers' tools are deferred whatever their
size. A hidden tool the model calls anyway still runs and loads its group (that already works).

### 2. Prompt lines for tools that aren't sent

The "big projects" note (code_map, delegate, todo) and the delegate note are left out, since those tools
are in groups now; its todo sentence stays, since `todo` is still sent. The rules that check the work stay: removing them cost 3 of 30 requirements on the long
task (2026-12-11).

### 3. Tool results sized to the window

In small-window mode, each tool result is capped at about a quarter of the window: with rak's estimate of
3 characters per token, `window × 3 / 4` characters (6,144 at 8K), and never more than today's caps.

- `read_file`'s default `limit` becomes that cap. A longer file comes back in parts with the note it
  already gives ("call again with … for more"), and the tool's description says so. `start_line` /
  `end_line` reads are capped the same way.
- `run_shell` keeps its head and tail within the cap, as today with 10,000.
- `search_files` and other listings: the same cap.

A file the model needs whole now takes several reads instead of one, but each fits.

### 4. A budget for the whole next request

The per-result cap isn't enough: several results that each fit can still overflow together, next to the
prompt, the tool definitions and the conversation. So before each call rak checks the whole next request:

- **What it counts:** the system prompt, the tool definitions, the conversation history, every result of
  the step just finished, and a reserve for the reply.
- **The reserve:** an eighth of the window, at least 1,024 and at most 4,096 tokens (1,024 at 8K; 4,096
  from 32K up). The ceiling keeps normal windows close to today's behaviour.
- **When it doesn't fit, in this order:** drop the oldest tool outputs (kept to read back, as today); then
  summarize the older part of the conversation (as today); then, if the step's own new results still don't
  fit together, **shorten them instead of dropping them**: each keeps its head and tail in a share of the
  space left, proportional to its size, with a note saying where it was cut and how to read the rest
  (`offset`, `start_line`, or a narrower command). Each result keeps its tool-call id.
- **When even that isn't enough:** if the smallest valid request (the prompt, the tool definitions, the
  newest results each at its minimum excerpt with its id, and the reply reserve) is still over the window,
  rak doesn't send a request it knows won't fit. It stops the request with a plain diagnostic: the window,
  what takes the room (the prompt and tools, the conversation, the newest results), and what to do (a
  larger window, `--context` if the number is wrong, or a narrower request). The newest results are never
  replaced whole by a stub.
- **Only in small-window mode** (16,384 tokens or fewer). Above it, the budget, the summarizing and the
  dropping work exactly as today; a regression test checks when rak summarizes in a nearly full normal
  window, not just the prompt and tools.

### 5. Said once at the start

The small-window note at the start already says the window is small. It adds: "rak sends fewer tools and
reads files in parts to fit it." One line, only in this mode.

## Not in this change

- The prompt's wording for normal windows, and tool groups for normal windows. Measured first here.
- Sending `num_ctx` to Ollama (its `/v1` ignores it).
- Model-specific settings.

## Side effects, and how each is handled

- **More calls for big files.** A 30,000-character file takes five reads at 8K. Today it takes one read
  that overflows, then re-reads after each summary, so fewer calls overall is the expected result; the
  benchmark checks it.
- **A model that needs a deferred tool** spends one call to load it, or calls it directly (which works).
  `code_map` and `delegate` are the ones that matter for big projects, and big projects rarely run in 8K.
- **Prompt cache:** loading a group adds tools at the end of the list, so cached prefixes stay valid up to
  that point (as for MCP groups today).
- **Normal windows: no change.** A unit test checks that the tool definitions, the prompt and the caps for
  a window above 16,384 are exactly today's.

## How it's checked

Unit tests:

- The mode switches at 16,384 (on) and 16,385 (off); the tool list and the groups in small mode; the mode
  applies from the next model call when the re-check lowers the window during a request.
- **The normal-window regression tests:** for a window above 16,384, the tool definitions, the prompt and
  the caps are exactly today's; and with a nearly full normal window (e.g. 32,768), the same conversation
  is trimmed and summarized at the same point and to the same result as before this change.
- **The minimum-request diagnostic:** an 8K window where even the shortest valid request is over: no
  request is sent, the run stops with the diagnostic.
- The caps at 8K (6,144) and at 16K (12,288), never above today's; a read of a 30,000-character file at 8K
  comes back in parts with the "call again" note.
- **The whole-request budget:** with an 8K window nearly full of earlier conversation, a step returning
  three results that each fit the per-result cap but not together: the next request fits the window with
  the reply reserve; older outputs go first; the three new results are shortened, not dropped, each with a
  note on where it was cut. Plus: the reserve is kept (a request never counts above the window minus the
  reserve).

Measured, **task completion first, efficiency second.** Fewer calls count as a win only when rak completes
at least as much of the task.

1. **First request size at 8K:** target about 2,000 tokens or less (today 3,511), with a one-word request
   and `--context 8192`.
2. **On the friend's GPU, the deciding run** (Qwen4 35B, llama.cpp, the ledger task with 15 hidden checks,
   his runner, both correctly configured with `--context 8192`): fresh rak alpha.72 runs against this
   change, alternating, 3 to 5 runs each. For every run, not just the best: hidden checks passed out of
   15 (the ledger task has 15 per run), the total over the runs labelled as such (out of 15 × the number of
   runs: 45 for three, 75 for five), model calls, summaries, refused requests, elapsed time; and for
   every `read_file`, its path, range and result size, to tell reading the next part from re-reading after
   a summary. Treated as evidence about that model on that task.
3. **On this Mac, a rehearsal:** the same comparison with a local model at 8K (a Modelfile with
   `num_ctx 8192`), to check the runner and catch breakage before using the GPU. Small local models may
   fail most tasks either way, so it doesn't decide anything.
4. **Normal windows:** the small tasks once on kimi-k2.6:cloud, to confirm nothing changed.

## Docs

- docs/providers.md (the context window section): what small-window mode does and when.
- README: **no performance claim until the GPU comparison shows what improved.** Then the "Small context
  windows" row says what the comparison showed (completion first), with the numbers; if it showed no gain
  in completion, the README says nothing new.
