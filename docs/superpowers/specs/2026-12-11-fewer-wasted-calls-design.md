# Fewer wasted model calls

Date: 2026-12-11. Status: proposed, waiting for the owner's yes.

## The problem

Every model call re-sends the whole conversation. A call that does no work still costs its full input, its
output and its wait. On a long task in a real project, where the conversation is large, that is the
biggest cost rak can cut without making it worse at anything.

On 2026-12-11 rak and Pi 1.9.0 ran rak's six benchmark tasks with the same model (kimi-k2.6:cloud, two
attempts each). Both passed about the same checks (rak 79/82, Pi 81/82). rak made 98 model calls to Pi's
78, and sent twice as many tokens that weren't from the server's cache (42K against 21K).

Step logs of four runs (two tasks, two runs each: rak 42 calls, Pi 28) show where rak's extra calls go:

| Cause | Extra calls | Seen |
|---|---|---|
| The task list updated in a call of its own | about 7 | shop-discounts run 2: calls 11, 12, 13, 14 were only `todo`, one of them forced by rak's check at the end ("the task list has open steps"). The `todo` description already says "in the same reply as your other tool calls, not on its own"; the model doesn't follow it. |
| One edit per call | about 3 | fix-inventory run 2: three lines fixed in three `edit_file` calls. Pi's `edit` takes a list of edits and did it in one. |
| Listing the folder before reading named files | about 4 | Each run started with a bare `list_dir`, even when the request names the files. The prompt says "Look before you change: list and read files first." |
| Trying `python`, then `python3` | 1 per Python task | Both agents do it: this Mac has no `python`. |

These are small tasks. On a real project the same habits cost more: more edits per fix, longer plans,
and a far larger conversation re-sent on each wasted call.

## The goal

The same work in fewer calls, on small tasks and on real projects, with no drop in what rak gets right.
Nothing rak can do today is taken away.

## The design

### 1. Progress is marked in text, not with calls

The task list stays: each step names a requirement of the request that can be checked, and the check at the
end catches requirements the model forgot. That is what keeps a long task on a real project from drifting
or stopping early. What changes is how progress gets recorded, because that is where the calls go.

Prompt text alone doesn't do it: the tool's description already says "in the same reply as your other tool
calls, not on its own", and the model doesn't follow it. So progress moves out of tool calls, an idea taken
from Pi's plan-mode add-on (it reads `[DONE:n]` markers from the model's text):

- **Only for work with several steps, as today.** The tool's description keeps "for work with three or more
  steps… Skip it for small tasks", and the end check runs only when a list exists. In the 2026-12-11 traces
  rak made no plan for the small fix (fix-inventory) and one for the multi-step task (shop-discounts). The
  benchmark records `todo` use per run, so a model that starts planning trivial tasks shows up.
- **The plan is made once, with the first action.** The model sends `todo` with its steps in the same reply
  as its first reads. The tool's result numbers the steps.
- **Progress is a marker in the text the model already writes.** Writing `[done: 2]` (or `[done: 1, 3]`)
  anywhere in a reply, beside tool calls or in the final answer, marks those steps done. rak reads the
  markers itself and ticks the steps; no call is spent. Case and spaces don't matter. A number that isn't a
  step is ignored and, once, the model is told which numbers exist.
- **`todo` is called again only to change the plan** (add, drop or reword steps). Its description and its
  result say so, and say how to mark progress.
- **The check at the end stays, and markers satisfy it.** A final answer with open steps is still sent back
  once. The note now says: finish what is really left; for steps that are done, write `[done: n]` in the
  answer. A model that did the work answers in one call instead of two (today: a `todo` call to tick, then
  the answer).
- **Shown to the person as today.** The chat shows the list and ticks steps as markers arrive.

A model that keeps calling `todo` for progress still works exactly as today; it just costs what it costs
today.

### 2. Several edits to one file in one call

`edit_file` gets an optional `edits` list: `[{old_text, new_text, replace_all?}, …]`, applied in order to
one file, all or nothing (if one `old_text` isn't found or isn't unique, nothing is written and the error
says which one). The single `old_text` / `new_text` form keeps working exactly as today. The description
says: for several changes to one file, use `edits`.

The schema grows by about 50 tokens on every call. One saved call is worth about 4,000 input tokens in
these runs, so it pays for itself if it saves one call in 80. That is measured too.

`apply_patch` stays as it is.

### 3. Read what the request names; explore when needed

The prompt line "Look before you change: list and read files first." becomes: "Read the files the request
names. List or map the project only when you need to find something, and do it in the same reply as your
first reads. Look before you change: never edit a file you haven't read."

The rule that protects real projects stays (read before editing; rak's tools already refuse an edit to a
file that changed since it was read). Exploring a project the request doesn't describe stays encouraged.

### 4. Say which Python there is

At start, rak checks once which of `python3` and `python` are on the PATH (a lookup, no process run). When
only one is there, one line goes in the prompt: "Python here is `python3` (there is no `python`)." When
both or neither are there, nothing is added. About 15 tokens, only on machines where it saves a failed call.

## Not in this change

- Fewer tool schemas per call (the tool-groups idea). A separate change.
- Anything about the context window (the `real-context-window` branch).
- The review pass a one-off run does after changing files. It costs a call on purpose; it isn't waste.

## Side effects, and how each is handled

- **The model plans less carefully.** The plan is still asked for, still checked at the end; only its
  bookkeeping moves into text. If benchmark checks drop, item 1 comes out.
- **A marker is just the model's word.** It could write `[done: 2]` without doing step 2. The same is true
  today with a `todo` tick, which is also just the model's word. The honesty rule in the prompt still
  applies, and the one-off review pass still checks the work against the request.
- **A marker by accident.** Text the model quotes from a file could contain `[done: 1]`. Only the model's
  own reply text is read, never tool output, and only numbers that are steps count. The worst case is a
  step ticked early, which the end check and the review pass still cover.
- **Some models send no text beside their tool calls.** They can still mark progress in the final answer,
  or call `todo` as today.
- **`edit_file` with `edits` fails as a whole** when one edit doesn't match. That is on purpose: a half
  applied fix is worse than none. The error names the edit that failed.
- **Exploring less** could hurt on a project rak doesn't know. The prompt still says to explore when
  something must be found; the real-project benchmark below checks this.
- **Fixed cost per call** goes up by about 65 tokens (item 2's schema, item 4's line where it applies).

## How it's checked

The changes are only worth keeping if they cut calls without losing correctness, on more than the small
tasks. Each run compares this change against the `real-context-window` branch (the base) and Pi 1.9.0:

1. **Small tasks:** rak's six `bench/` tasks, two attempts, kimi-k2.6:cloud.
2. **A real project:** the medium-project bug from docs/benchmarks.md (rak's own `v0.1.0-alpha.47`, about
   30,000 lines of Rust: a diff that deletes a SQL comment reported success but left it). Three attempts
   per agent.
3. **A second model:** the small tasks once more with deepseek-v4.1-flash:cloud, so the result isn't one
   model's habit.
4. **Is the task list worth it at all?** On the real-project bug, also run this change with `todo` left out
   (`--tools` without it). If rak without a plan does as well for less, the plan's value is in doubt and
   that goes to the owner as a finding; if it does worse, that is the evidence the plan earns its place.
   Nothing is removed on this run's result alone.

Recorded for each: checks passed, model calls, input tokens, tokens not from the cache, output tokens,
time, and how many calls were `todo` alone. It is kept if calls and uncached tokens go down and checks
don't. An item that doesn't pay off on its own comes out.

Unit tests (no model):

- `[done: 2]` and `[DONE: 1, 3]` in a reply's text tick those steps; a number that isn't a step is
  ignored and the model is told once which exist; markers in tool output are never read.
- Markers in the final answer satisfy the end check; open steps without markers still get the note once.
- A `todo` call still replaces the plan as today.
- `edit_file` with `edits`: two edits applied in order; one missing `old_text` writes nothing and names it;
  the single form unchanged.
- The Python line: only `python3` gives the line; both, or neither, give none.

## Docs

- docs/tools.md: `edit_file`'s `edits` list.
- docs/benchmarks.md: the results of the three runs above, whatever they show.
