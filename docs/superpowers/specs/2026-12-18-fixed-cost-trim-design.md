# Fixed cost per call: send less with every model call

Status: draft for review (2026-12-18). Branch `fixed-cost-trim`.

## Why

Every model call carries the same fixed part: the system prompt and the definitions of every tool. A request makes many calls (6 on a small task, 56 on the long one), so the fixed part is paid again and again.

The lean experiment (branch `lean-experiment`, 2026-12-18; memory note "lean-freehand-experiment-2026-12") showed:

- On small tasks a lean rak (one shell tool, a 120-word prompt) was as correct as rak and used 40–53% less input. All of the gap was the fixed part: rak's first call 3.3–4.3k tokens, lean's 0.6–0.9k.
- On the long task lean was worse: 102/108 against 104/108, 37% more input, it changed existing tests in 2 of 3 runs (rak 0), and it rewrote whole files.

So rak's rules earn their place, but most of what rak sends on every call is tools a task never uses. Goal: keep the rules and the tools people rely on, and stop sending the rest until it is needed.

## What is sent today

Measured on 2026-12-18 with a capturing fake server (alpha.80, empty home, a new project):

| | System prompt | Tools | Tool definitions | Total | ≈ tokens (kimi) |
|---|---|---|---|---|---|
| One-off run | 4,130 chars | 15 | 12,168 chars | 16,300 chars | 3,081 |
| Chat | 4,657 chars | 22 | 18,247 chars | 22,900 chars | ≈ 4,300 |

Tool definitions by size (characters of JSON): workflow 1,691, edit_file 1,524, save_tool 1,518, brainstorm 1,289, run_shell 1,189, delegate 1,154, read_file 1,115, search_files 804, todo 782, use_engine 776, save_routine 765, apply_patch 677, past_chats 574, save_skill 564, write_file 558, view_image 526, set_skill 514, fetch_url 486, use_skill 471, remember 439, code_map 397, list_dir 390.

In the prompt, the sub-agents paragraph (the delegate note) is about 1,000 characters and is sent even when delegate isn't offered.

What tasks used (small tasks, 36 rak runs on two models): read_file, edit_file, write_file, run_shell, list_dir and todo nearly every run; code_map and search_files a few times; nothing else.

## The change

Three parts. Rules stay; only wording and placement change.

### 1. Rarely used tools wait in groups

rak already hides an MCP server's tools and the terminal check behind `load_tools` (see `ToolGroup` in src/agent.rs). The model sees one line per group in the prompt; calling `load_tools` sends the group's definitions from the next call on, for the rest of the conversation; a hidden tool called by name still runs and loads its group. This change uses the same mechanism for rak's own tools.

**Always sent** (used on most tasks, or needed to stay safe): `list_dir`, `search_files`, `code_map`, `read_file`, `write_file`, `edit_file`, `run_shell`, `todo`, and `use_skill` when there are skills.

**In groups** (one line each in the prompt):

| Group | Tools | Its line |
|---|---|---|
| `helpers` | delegate | Helper agents: hand off a big read-only search, parts that change separate files side by side, or work in the background while the chat goes on. |
| `web` | fetch_url, web_search (with a key) | Read a web page, or search the web. |
| `media` | view_image, use_engine | Look at an image file; make videos (Remotion) or PDF documents (Typst). |
| `brainstorm` | brainstorm | Talk a question through with another model set up here. |
| `patch` | apply_patch | Several changes to one file as one all-or-nothing step. |
| `keep` (chat only) | remember, save_skill, set_skill, save_tool, save_routine, workflow, past_chats | Keep things for later: notes, skills, tools of your own, routines, workflows; switch a skill off; look in earlier chats. |

The delegate note moves from the prompt into the `helpers` group: it goes out with delegate's definition, once loaded.

**Loaded at the start** when the situation already says the group is needed, so the model never has to discover it:
- `brainstorm` when `/brainstorm on` is in effect;
- any group whose tool appears in a resumed conversation (background helpers don't survive a quit, and in an ongoing chat the model loaded `helpers` when it started one);
- `--tools` naming a grouped tool: that tool is sent from the start (an explicit list means "these tools").

The group list in the prompt is fixed for the session, so the prompt stays cacheable. Loading adds definitions at the end; that one call misses the cache, as with MCP groups today.

### 2. Shorter tool descriptions

The always-sent tools get descriptions of one to three sentences and short parameter descriptions. Long guidance moves to where it is needed: into the tool's result when the model gets it wrong (as rak already does for edit_file's closest lines), or into a group's definitions, sent only once loaded. Every behaviour a description promises stays true; no parameter is removed.

Target: the seven core definitions (list_dir, search_files, code_map, read_file, write_file, edit_file, run_shell) together at most 3,800 characters (today about 6,000).

### 3. Tighter prompt wording

The same rules, said in fewer words. These stay, with their meaning unchanged, because the benchmarks showed they matter: read before editing; plan work with three or more steps with todo and mark `[done: n]`; never change a test you were asked to make pass; report only what a command in this conversation did, and what couldn't be checked; check the request again before answering; keep contracts (names, signatures, layout); know when you are done. The skills list keeps one short line per skill. The learning paragraph and the `/init` suggestion shrink to one sentence each.

Target: the base prompt (the rules, before notes, skills and groups are added) at most 1,900 characters (today about 4,000 with the delegate note).

## Targets

| | Today | Target |
|---|---|---|
| One-off, first call | ≈ 3,081 tokens | ≤ 1,600 |
| Chat, first call | ≈ 4,300 tokens | ≤ 2,000 |

## How it is checked

- **Unit tests:** which tools are always sent and which are grouped, in a one-off run and in a chat; the cases loaded at the start; `--tools` with a grouped tool; a grouped tool called by name runs. A test that the always-sent definitions and the base prompt stay under the character targets above, so the fixed cost can't creep back up unnoticed.
- **A capture script**, `bench/fixed_cost.py`: runs rak (one-off and chat) against a fake server that records requests, and prints the prompt and each definition's size. It replaces the ad-hoc capture used for this spec.
- **Benchmarks, before and after, same commands as the lean experiment:**
  - small tasks, 6 × 3, kimi-k2.6 and deepseek-v4.1-flash: no fewer checks than today (kimi 121/123, deepseek 123/123);
  - long task `holds`, 3 runs on kimi: no fewer than 104/108, no changed tests;
  - `bench/large_feature` on kimi, where helpers are useful: delegate still used when the task calls for it, score not lower;
  - one small local model on Ollama, small tasks: no drop (the case most at risk of missing a one-line group).
- **Live:** in a chat, "check every link in docs/ in the background" still starts a background helper; "brainstorm with kimi about X" still brainstorms; "remember that I use tabs" still keeps a note.

It ships only if correctness holds on every benchmark above.

## Docs

docs/tools.md: the tools table gains a column for the group each tool is in, and a short section on groups. docs/usage.md: `/tools` shows which groups are loaded. The manual's Tools chapter likewise.

## Out of scope

- A lean mode or a shell-only rak (the experiment argued against it).
- The model editing its own history.
- MCP servers' groups (unchanged).
- Changing what any tool does.

## Risks

- **A model doesn't load a group it needs** (forgets it can fetch a page or start a helper). Mitigations: clear one-line descriptions, loading at the start where the situation says so, a hidden tool called by name still runs; measured by the benchmarks and live checks above.
- **One extra call** the first time a group is used in a conversation, and one cache miss.
- **Shorter descriptions lose guidance** a model relied on. Mitigation: guidance moves to tool results where possible; the benchmarks compare before and after on two models plus a small local one.
