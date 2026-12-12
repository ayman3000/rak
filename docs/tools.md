# Tools and large projects

What the agent can do, how every write is checked, and how rak works on a project too big to read whole. Back to the [README](../README.md).

**Contents:** [Tools](#tools) · [Tools of your own](#tools-of-your-own) · [Several changes in one call](#several-changes-in-one-call) · [The task list](#the-task-list) · [Every write is checked first](#every-write-is-checked-first) · [Large projects](#large-projects)

## Tools

| Tool | What it does | Asks first |
|---|---|---|
| `list_dir` | Lists a folder. | |
| `search_files` | Finds files by name and by text inside them. Skips `.git`, `node_modules`, `target`, `.build`. | |
| `code_map` | Maps the project: every source file with the functions, types and classes it defines, and their lines, for 11 languages. Source folders first, tests and docs last; past about 14,000 characters it names the folders it didn't map. | |
| `read_file` | Reads a file, up to 40,000 characters in one call, or just `start_line`–`end_line`. | |
| `view_image` | Shows the model an image file (a screenshot, say). Offered only when the model can see. | |
| `write_file` | Writes or appends a file. Refuses to overwrite a file that changed on disk since rak read it. | yes |
| `edit_file` | Replaces exact text, tolerating trailing-whitespace differences; when the text isn't found it shows the closest lines. Several changes to one file go in one call as an `edits` list (see [below](#several-changes-in-one-call)). | yes |
| `apply_patch` | Applies a unified diff to one file: several changes in one approved step, all or nothing. Hunks are placed by their lines, not their `@@` numbers. | yes |
| `run_shell` | Runs a command with a time limit that kills the whole process tree. Background mode for servers. Long output keeps its start and its end, where a failing build prints its error, and says how much of the middle was cut. | yes |
| `run_terminal` | Runs an interactive program (a full-screen one, or one that reads keys) in a real pseudo-terminal, types a script of `keys` into it (text, `<enter>`, `<esc>`, `<tab>`, the arrows, `<backspace>`, `<ctrl-c>`, `<ctrl-d>`, `<ctrl-x>` for any letter, `<wait 500>` in milliseconds, and `<screen>` to keep the screen at that point), and returns the screen a person would see. It waits for the screen to settle after each key; when the keys run out, a program still running is stopped with everything it started. The terminal is 24 rows by 80 columns unless `rows` and `cols` say otherwise, and the program gets 10 seconds unless `timeout_seconds` says otherwise (up to 60). Piping input into such a program checks neither its screen nor its keys, which is what this is for. It is offered as the `terminal` group, so its definition is sent only when the model loads it. Off by default: turn it on with `RAK_TERMINAL_CHECK=1` (or `/settings`) or `--terminal-check` for one run. On kimi it cost 1.6x and 2.4x the median input tokens (two comparisons) for no more working programs on three small tasks (bench/terminal), so it is for programs where a real check matters. Never offered in read-only or check-only mode or on Windows. Whether on or off, `run_shell` says once when a program needed a terminal and the run didn't check it. | yes |
| `todo` | The agent's task list for work with three or more steps, numbered and shown to you as it changes. The agent marks a step done by writing `[done: n]` in its reply (see [below](#the-task-list)). If it says it is done with steps still open, rak sends it back once. | |
| `delegate` | Hands a question to a helper agent with a fresh context. The helper has only `list_dir`, `search_files`, `code_map`, `read_file`, `fetch_url` (and `web_search` with a key): no shell, no edits. Only its answer comes back, so a big search doesn't fill the main context. Several `delegate` calls in one reply run at the same time: up to 3 on a commercial cloud API, 2 on Ollama's cloud, 1 on a model on this machine (the rest wait their turn). Their steps show indented, tagged `[1]`, `[2]`… Each helper may spend 200,000 input tokens (`--helper-budget`); near that it is told to wrap up, and at it to answer with what it found. With `writes` it becomes a writing helper (see [Writing helpers](#writing-helpers)). | |
| `web_search` | Searches the web through [Tavily](https://tavily.com). Only there when `TAVILY_API_KEY` is set; each search spends a Tavily credit. | |
| `fetch_url` | Reads one public web page as Markdown, text or HTML. Addresses on this machine or a private network are refused, even through a redirect. | |
| `remember` | Keeps a one-line note for later sessions, for this project or for all. | yes |
| `past_chats` | In a chat: this project's earlier conversations, so "what did I ask you first?" has an answer. Lists them, reads one (your requests and rak's answers; tool output is left out), or searches them all. Read-only, this project only, the current chat left out; nothing is sent to the model unless it calls the tool. A one-off run does not have it. |
| `use_engine` | An engine kept in one place for every project (`/engines`); `remotion` for videos and `typst` for PDF documents. Returns how to write the video or document in the project and build it with the shared engine. The first call downloads the engine, so only that call asks; using it later asks nothing. Left out in read-only mode. | the first time |
| `set_skill` | Switches a [skill](memory-and-skills.md) off or back on when you ask in words. | yes |
| `save_tool` | Saves a [tool of your own](#tools-of-your-own): one script, shown whole first. | yes |
| `save_routine`, `run_routine` | Saves steps that just worked, with `{placeholders}`, so they run again back to back with no model calls between them. Each step still asks like the model's own call. Same format as sak and Naseem. | yes |

Two more are there only in [talk mode](talk.md) (`--talk`): `send_message` and `wait_message`, for agents in one folder messaging each other.

Two more appear only when needed: `load_tools` for a [large MCP server](mcp.md), and `artifact_read` / `artifact_search` once [old output has been set aside](#large-projects).

## Writing helpers

**To get helpers, ask for them.** The system prompt tells the model when splitting work is worth it, but in our tries models usually did small and medium jobs alone (only deepseek sent a large read-only survey to helpers on its own; see the [field notes](field-notes.md)). Say it in the request:

```
Use sub-agents: one for frontend/, one for backend/. Then run both tests.
Use a read-only sub-agent for each folder under services/ and give me one report.
```

Saying "don't use sub-agents" works the other way. What you write in the request comes before the system prompt.

A `delegate` call may name the files or folders the helper owns:

```json
{ "task": "Add the /login endpoint and its test", "writes": ["backend"] }
{ "task": "Build the login form", "writes": ["frontend"] }
{ "task": "Read docs/ and report what is out of date" }
```

- **With `writes`** the helper gets `write_file`, `edit_file`, `apply_patch` and `run_shell`. It can read the whole project but change only its own paths: the file tools refuse anything else.
- **Its commands are fenced too.** On macOS each command runs under `sandbox-exec`, which refuses writes in the project outside the helper's paths, so `echo x >> README.txt` fails with "Operation not permitted". Where that sandbox can't be applied (Linux, Windows, or inside another sandbox) the helper keeps its edit tools but gets no shell.
- **Lanes can't overlap.** Writing helpers in one reply run side by side, so if two of them own overlapping paths (`src` and `src/api`) rak refuses the whole batch rather than let them overwrite each other.
- **Without `writes`** a helper is read-only, as above. `--read-only` and `--check-only` turn writing helpers off.
- **It reports back** what it changed, the commands it ran with their results, and anything that needs a change outside its paths. The main agent decides what to do with that.

When a helper finishes, rak prints one line for it, counts first so a narrow terminal still shows them:

```
✓ [1] done · 1 file changed · ran 1 command · 4 tool calls · backend/api.py · python3 -m pytest ✓
✓ [2] done · 1 file changed · ran 3 commands (1 failed) · 7 tool calls · frontend/ui.js · …
```

Files are counted once, and only for edits that applied. A command that exits non-zero counts as failed. A yellow ✗ means the helper failed or ran out of turns.

## Tools of your own

Ask for a tool in plain words ("I need a tool that converts CSV to JSON") or type `/make-tool`. rak writes one small script, shows it to you whole, and asks before saving it:

```
? allow save_tool "word_count" (python) for every project:
    Count the total words and unique words in a given text.
    runs without asking (marked as changing nothing)
    and is run once now with {"text":"Hello world hello"}
    │ import json, sys, re
    │ args = json.load(sys.stdin)
    │ words = re.findall(r"\b\w+\b", args.get("text", "").lower())
    │ print(json.dumps({"total_words": len(words), "unique_words": len(set(words))}))
  [y]es  [n]o  …
```

On yes the tool is saved, tried once, and joins the chat with your next message. From then on every chat has it.

- **One file per tool,** in `~/.config/rak/tools` (every project) or `./.rak/tools` (one project; used once you trust the folder). rak runs the file when the tool is called: nothing starts with rak, and a broken tool breaks only itself. `rak update` leaves them alone.
- **Languages:** Python with its standard library only (the default), a shell script, or Node. Nothing to compile and nothing to `pip install`. The tool reads its arguments as one JSON object on its input and prints its result.
- **Asking:** a tool marked `safe` only reads or computes, and runs freely. Any other asks before each run, like an edit or a command. `--read-only` keeps only the safe ones.
- **Keys:** a tool that calls a service names the key it needs (`# needs: BRAVE_API_KEY`) and reads it from its environment. The key is never in the script. Give it once with `/key BRAVE_API_KEY` (typed hidden, saved in rak's key file). rak hands a tool only the keys it names, takes other secrets out of its environment, and hides the key if the tool prints it. A tool whose key is missing does not run, and rak says which key to give.
- **`/tools`** lists your own after rak's; **`/tools remove NAME`** deletes one. To change one, ask for the change: the new version replaces it.
- **By hand:** a tool is a script with a short header, so you can write or edit one yourself.

```python
#!/usr/bin/env python3
# rak-tool: csv_to_json
# description: Convert a CSV file to JSON.
# param: path (string, required) The CSV file.
# param: indent (integer) Spaces of indentation.
# needs: BRAVE_API_KEY
# safe: yes
# timeout: 30

import csv, json, sys
args = json.load(sys.stdin)
print(json.dumps(list(csv.DictReader(open(args["path"]))), indent=args.get("indent")))
```

These tools work in rak only. For a tool other clients can use too, write an [MCP server](mcp.md).

A script is a program on your machine: it can read your files like any program you run. Read it before you say yes.

## Several changes in one call

`edit_file` takes either one change (`old_text` and `new_text`, with `replace_all` if the text occurs more than once) or an `edits` list for several changes to one file:

```json
{ "path": "shop/cart.py", "edits": [
  { "old_text": "def total(items):", "new_text": "def total(items, rate=0):" },
  { "old_text": "return sum(prices)", "new_text": "return round(sum(prices) * (1 - rate), 2)" }
] }
```

- **Applied in order.** Each change sees the file as the one before left it.
- **All or nothing.** If one change doesn't apply (its text is not found, or occurs twice without `replace_all`), none is written, and the error says which one.
- **One question for you.** The approval prompt shows every change, labelled `edit 1 of 3`, `edit 2 of 3`… with the lines removed and added, and the file is checked once, after the last change (see [Every write is checked first](#every-write-is-checked-first)).
- **Why it exists:** one call, not three, for a file that needs three changes. Each call is a trip to the model.

## The task list

For work with three or more steps the agent sends `todo` once, in the same reply as its first reads: 3 to 7 steps, each something the request asks for that can be checked. The steps are numbered and shown to you.

After that the agent doesn't call `todo` to tick steps off. It writes `[done: n]` (or `[done: 1, 3]`) in its reply text, beside its tool calls or in its final answer, and rak ticks them. It calls `todo` again only to change the plan.

- **Only the model's own text counts.** A marker in a file or in a command's output ticks nothing.
- **A number that isn't a step is ignored.** Once a request, the model is told which numbers exist (1 to the number of steps).
- **The end-of-task check reads the final answer too.** A final answer that says `[done: 4]` ticks step 4 before the check. If steps are still open after that, rak sends the agent back once with the open steps listed.
- **A summary keeps the list as it is now,** with the steps done so far (see [Large projects](#large-projects)).

## Every write is checked first

From SwiftAgentKit's `WriteVerifier`. Before `write_file`, `edit_file` or `apply_patch` changes a file, the new content is checked, and if the check fails the file is left as it was and the model is told why:

- **Leaked patch text:** many lines starting with a diff's `+` in a code file.
- **Syntax:** JSON is parsed by rak itself (comments allowed where the convention allows them). Python, JavaScript, shell scripts, Swift and Dart go to their own parser; when several copies are installed, the newest judges.
- **A check that cannot run passes** (no parser, a file over 2 MB, a parser that hangs past 10 seconds), because a false rejection would block the agent.

## Large projects

What helps the agent on a project too big to read whole:

- **A map first.** `code_map` shows where everything is, and `read_file` with line numbers reads only what's needed.
- **A plan it keeps.** `todo` holds the numbered steps, and is never dropped when the context fills.
- **Helpers for searching.** `delegate` reads many files in its own context and returns only the answer; independent questions run side by side. Separate work (frontend and backend, say) can go to [writing helpers](#writing-helpers), each in its own lane.
- **Chats are saved** after every request (30 per project folder). `rak -c` continues the last one; `/resume` picks any; and the model can look into them itself with `past_chats`.
- **When the context fills,** old tool outputs are replaced by a short note naming the call (`read_file src/main.rs`). The output itself is set aside (`out-3`), and the agent reads it back with `artifact_read` or searches it with `artifact_search` instead of running the tool again.
- **When that isn't enough,** the older part of the conversation is replaced by a summary the model writes; the newest turns and the task list stay word for word. If the server still says the request is too long, rak summarizes once more and asks again.
