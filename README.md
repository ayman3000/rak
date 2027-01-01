<p align="center">
  <img src="assets/banner.svg" alt="rak: the coding agent that checks its work before it says done" width="100%">
</p>

<p align="center">
  <a href="https://github.com/ayman3000/rak/actions/workflows/ci.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/ayman3000/rak/ci.yml?branch=main&style=flat-square&label=CI"></a>
  <a href="https://github.com/ayman3000/rak/releases"><img alt="Release" src="https://img.shields.io/github/v/release/ayman3000/rak?style=flat-square&color=00afff"></a>
  <img alt="Rust 1.88+" src="https://img.shields.io/badge/rust-1.88%2B-b7410e?style=flat-square&logo=rust">
  <img alt="Linux and macOS" src="https://img.shields.io/badge/platform-linux%20%7C%20macos-475569?style=flat-square">
  <a href="LICENSE"><img alt="MIT licence" src="https://img.shields.io/badge/licence-MIT-22c55e?style=flat-square"></a>
</p>

<p align="center">
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#principles">Principles</a> ·
  <a href="#features">Features</a> ·
  <a href="#make-your-own-tools">Your own tools</a> ·
  <a href="#providers">Providers</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#documentation">Docs</a> ·
  <a href="#whats-new">What's new</a> ·
  <a href="https://github.com/ayman3000/rak/releases/download/v0.1.0-alpha.50/The-rak-Manual.pdf">Manual (PDF)</a>
</p>

# rak — Rust Agent Kit

**A coding agent for the terminal that checks its work before it says done.**

You give rak a task. It reads your project, edits files, runs commands, and tells you what it did. Every edit and command waits for your yes.

- **One binary under 5 MB.** Nothing else to install, and a chat is ready in milliseconds.
- **Your model.** On your machine with Ollama or llama.cpp, or in the cloud with OpenAI, your ChatGPT plan, Gemini, Anthropic or OpenRouter.
- **Checked, not claimed.** rak runs the checks itself before work counts as done, and its test results are published, the bad ones too.

```bash
curl -fsSL https://raw.githubusercontent.com/ayman3000/rak/main/install.sh | sh
```

> [!NOTE]
> **rak 1.0 is out.** The first stable release, after 94 alphas. The full test suite runs on Linux and macOS on every push. Known limits are listed under [Status](#status).

**rak in 90 seconds** (turn the sound on):

https://github.com/user-attachments/assets/f4240c81-fa2b-43c0-81f5-cdcfeb9a56ef

**New to rak?** [The rak Manual](https://github.com/ayman3000/rak/releases/download/v0.1.0-alpha.50/The-rak-Manual.pdf) (PDF, covers alpha.94) goes through every feature step by step, from the first install to teams of agents.

## See it work

A small project: `calc.py` has two bugs, and `test_calc.py` has three tests, two of them failing. One request, recorded as it ran (alpha.72, kimi-k2.6 through Ollama):

```
$ rak "Make the tests pass."
→ list_dir path=.
  ✓ calc.py test_calc.py
→ run_shell find . -name "*test*" -o -name "*Test*" | head -20
? allow run_shell:
    find . -name "*test*" -o -name "*Test*" | head -20
  [y]es  [n]o  [a]lways for run_shell  [A] everything this session (then Enter) › y
  ✓ exit 0 ./test_calc.py
→ read_file path=calc.py
  ✓ def average(numbers): """The mean of a list of numbers; 0 for an empty lis…
→ read_file path=test_calc.py
  ✓ import unittest from calc import average, percent class CalcTests(unittest…
→ edit_file calc.py  (2 edits)
? allow edit_file calc.py  (2 edits):
      edit 1 of 2
      def average(numbers):
          """The mean of a list of numbers; 0 for an empty list."""
    +     if not numbers:
    +         return 0
          return sum(numbers) / len(numbers)
      edit 2 of 2
    -     return round(part / whole * 10, 1)
    +     return round(part / whole * 100, 1)
  [y]es  [n]o  [a]lways for edit_file  [A] everything this session (then Enter) › y
  ✓ Applied 2 edits (2 replacements) in calc.py.
→ run_shell python3 -m unittest test_calc
? allow run_shell:
    python3 -m unittest test_calc
  [y]es  [n]o  [a]lways for run_shell  [A] everything this session (then Enter) › y
  ✓ exit 0 ... ---------------------------------------------------------------…
All 3 tests pass. Here's what I fixed in `calc.py`:

1. `average([])` – added a guard so the empty list returns `0` instead of raising `ZeroDivisionError`.
2. `percent(1, 4)` – changed `* 10` to `* 100` so it computes a proper percentage.
  5 turns · 6 tool calls · 18966 tokens in (18144 cached) · 496 out · 8.3 s
```

Every command and edit waited for a yes. The edit showed the exact lines it removes (`-`) and adds (`+`) before anything was written.

## Install

**Linux or macOS**, the newest release, checked against its SHA-256 checksum and put in `~/.local/bin`:

```bash
curl -fsSL https://raw.githubusercontent.com/ayman3000/rak/main/install.sh | sh
```

**From source**, with Rust 1.88 or newer ([rustup.rs](https://rustup.rs)). This builds `main`, which may be ahead of the newest release:

```bash
cargo install --git https://github.com/ayman3000/rak --locked
```

<details>
<summary><b>More install options</b></summary>

- **Pick a release or a folder:** `RAK_VERSION=v0.1.0-alpha.24` picks a release (default: the newest); `RAK_INSTALL_DIR` picks the folder. Nothing else on your system is changed.
- **Builds:** Linux on x86-64 and ARM (static, any distribution), macOS on Apple Silicon and Intel. Windows is not supported yet.
- **Read before you run:** download the script first (`curl -fsSL https://raw.githubusercontent.com/ayman3000/rak/main/install.sh -o install.sh`), read it, then run `sh install.sh`.
- **macOS:** the builds are not notarized. Installed with the script they just run; a build downloaded in a web browser needs `xattr -d com.apple.quarantine rak` first.
- **Updating:** `rak update` installs the newest release in place of the one you run, checked the same way (from alpha.26; before that, run the install command again). `rak update alpha.24` picks a release; `rak update --check` only says whether a newer one is out. If you used both the script and `cargo install` at some point, remove the other copy (`cargo uninstall rak`) so the right one runs.
- **Pre-built archives** are on the [releases page](https://github.com/ayman3000/rak/releases).

</details>

## Quick start

```bash
rak                                    # a chat; the first run sets itself up
rak "explain what this project does"   # one request, then exit
rak -c "and now add the tests"         # continue this folder's last chat
```

1. **Run `rak`.** The first time, it asks for a provider (Ollama on your machine comes first when it is running, and needs no key), the provider's key (hidden as you type, saved readable by you only, checked before your first message), and a model from the provider's own list.
   Ollama on another machine? Run `export OLLAMA_HOST=host:port` before `rak setup` (or `rak`), and rak looks for Ollama there.
2. **Type `/init` in a project.** rak looks around and writes its notes in `rak/`, so every later session starts already knowing the project. A project with no notes reminds you with one line for its first three chats.
3. **Type `/`** for every chat command. The ones you will want first:

   | To | Type |
   |---|---|
   | Add an MCP server by name, from its page or its JSON | `rak mcp add canva`, or `/mcp add` in a chat |
   | Sign in to an MCP server that asks for it | `rak mcp login NAME` |
   | Add a skill by name | `rak skills add pdf` |
   | Switch provider, model or key | `rak setup` |
   | See which keys are set, or add one | `rak keys`, `rak keys set NAME`, or `/keys` in a chat |
   | Use your ChatGPT plan instead of an API key | `rak login chatgpt` |
   | Get the newest release | `rak update` |

4. **Let two agents work together.** In two terminals in the same folder, start a builder and a reviewer (add `-m MODEL` to give each its own model; two different models catch more):

   ```bash
   rak --talk --name A --role builder                # type the task: "Add a CSV export to src/report.py"
   rak --talk --name B --role reviewer --check-only  # its request is already typed: press Enter
   ```

   The builder does the work, sends it to B, and fixes what comes back. The reviewer runs the tests and answers PASS or NEEDS CHANGES, with file and line, without editing. `rak talk log` in a third terminal shows the conversation. See [Agents that talk to each other](docs/talk.md).

The full walkthrough, every chat command and every option are in [docs/usage.md](docs/usage.md).

## What's new

**v1.0.0** (2027-01-01): the first stable release. It is alpha.94 with two fixes: Brainstorm and workflows now find a model by its Ollama cloud name too (`…:cloud`, `…:1214-cloud`), keeping a pinned version. `rak update` and the install command move an alpha to it like any other release.

<details>
<summary><b>Earlier releases</b></summary>

**v0.1.0-alpha.94** (2026-12-29): some fixes and enhancements. Help and menus now show one name for each action (`/resume`, `/clear`, `/yes`, `--remote`); the older names still work. The logo is now rak's terminal blue.

**v0.1.0-alpha.93** (2026-12-29): the fence now works on Linux.
- With `-y`, `/yes`, an "always" answer or a goal, commands on Linux can write only in the project, folders you add, temporary folders and download caches, as on macOS.
- It uses the kernel's own Landlock, so there is nothing to install. It needs Linux 5.19 or newer; on an older kernel there is no fence, and rak says so.
- On Linux it does not stop `chmod` or `chown` outside the project, and `--check-only` is still macOS only. See [Safety](docs/safety.md).

**v0.1.0-alpha.92** (2026-12-28): names tidied before 1.0. Nothing you use stops working.
- `--max-turns` is now `--max-calls` (it always counted model calls), and `--review` is now `--double-check`. The old names still work.
- `/key` is shown as `/keys`, like `rak keys`; `/key` still works. `/cost` is gone: it showed tokens, never money, so use `/usage`.
- Saved chats moved out of the folder that holds your keys, to `~/.local/share/rak/sessions`. rak moves the ones you have the first time it starts; `/resume` and `-c` find them as before.
- `rak --help` now says which providers are tested and which are not yet.

**v0.1.0-alpha.91** (2026-12-28): some fixes and enhancements.

**v0.1.0-alpha.90** (2026-12-27): some fixes and enhancements.

**v0.1.0-alpha.89** (2026-12-27): some fixes and enhancements.

**v0.1.0-alpha.88** (2026-12-27): a goal runs to its end. Once you have agreed to its checks, `/goal` is no longer stopped every 30 model calls to ask whether to go on: it carries on by itself while the work keeps changing files, finishing steps or passing checks — for hours, if that is what the goal takes. Each time it carries on it says where it stands (`30 model calls · 2 of 8 steps and checks done · 7 files changed`). Working out the checks carries on too, up to 90 calls, since nothing may change while it reads. It pauses only when 30 calls change nothing and finish nothing, and says so; "go on" continues. Esc stops a goal, and the Start question now says what `y` means: it can run for hours and use a lot of tokens. A limit you gave yourself with `--max-turns` is never stretched — the question says that is where it pauses. See [Goals](docs/usage.md#goals).

**v0.1.0-alpha.87** (2026-12-27): `/goal` — done when rak has checked it. `/goal build what PLAN.md describes` and the model first answers with its finish line: what must be true, each with a command that proves it. You read the checks and agree once (`y`, or `s` to be asked before each command); rak then works without stopping at every step, and when the model says it is done, rak runs those commands itself and sends the failure back if one fails. "Goal reached" is said only after they all passed. It stops after three rounds with no progress, pauses when the model needs you ("go on" continues), and `/goal` alone shows where it stands. The checks are the model's own, so read them before you agree; a goal is dropped by `/clear`, `/resume` and quitting. Tried on a small model (DeepSeek-V4.1-Flash on Ollama's cloud), a one-line case-sensitivity fix took 52 seconds and 47K tokens, and the three checks it wrote for itself included putting the old code back in a temporary copy to prove its new test would catch it — that was one small goal, not a long one. See [Goals](docs/usage.md#goals).

**v0.1.0-alpha.86** (2026-12-24): goals are carried through. Give rak a goal or a plan with several phases and it plans every phase and carries on until they are done, instead of stopping after the first; "only phase 1" or "check with me after each phase" still stops where you said. In a chat, the limit of 30 model calls per request moves on while plan steps are being finished, up to 210; when it pauses, rak lists what is still open, and "go on" continues. In our tests a small model that never got past phase 1 of a six-phase plan now covered all six in 4 runs of 4. Finishing a whole goal uses more tokens than stopping early, and on very long plans a small model can still leave gaps.

**v0.1.0-alpha.85** (2026-12-23): fewer hidden breakages. After changing code that other code uses, rak is told to run the project's full test suite before it says it's done, when that takes no more than a few minutes, and to say so when it didn't. A test that fails for a reason rak didn't cause is named, not fixed. The task list's `[done: 1]` marks no longer show in answers.

</details>

## Principles

rak is built by a short list of rules, and each one is something you can check.

<table>
<tr><td><b>Performance</b></td><td>A chat is ready for typing in about 8 ms on a Mac mini M1 (measured on alpha.39), and rak itself uses about <b>10 MB</b> of memory while it works, even on a 31,000-line project (alpha.72). Start-up and binary size are measured before and after every feature.</td></tr>
<tr><td><b>Small</b></td><td>One binary of <b>under 5 MB</b> with nothing else to install. It builds for 64-bit ARM Linux, so it fits a Raspberry Pi 3, 4 or 5, or a Zero 2 W, with a 64-bit system; the model runs on a server or another machine on your network. Not yet measured on a real board.</td></tr>
<tr><td><b>Light on tokens</b></td><td>Rarely used tools load only when needed, plan progress is marked in the model's own text instead of extra calls, several changes to a file go in one call, old tool output is set aside (and kept to read back), and Claude's prompts are cached. On our task set, alpha.72 cut model calls by about a quarter and input tokens by about 30% (<a href="docs/benchmarks.md#fewer-wasted-calls-2026-12-11">numbers</a>).</td></tr>
<tr><td><b>Asks first</b></td><td>Every edit and command waits for your yes (by default) and shows the whole command, or the lines an edit removes and adds. A no stops the request. When you choose to run without asking, commands are fenced into the project, on macOS and on Linux.</td></tr>
<tr><td><b>Checks its work</b></td><td>Every write is checked for broken syntax, a plan with open steps sends the agent back, and with <code>/goal</code> rak runs the agreed checks itself. The model can say it is done; it does not get the final word.</td></tr>
<tr><td><b>Any model</b></td><td>Useful with the model you can run, not only the best one. rak asks a local server for the context window it really runs and keeps within it, so a model with an 8K window doesn't silently lose its instructions. When a provider fails, it offers the next one you have set up.</td></tr>
<tr><td><b>Helps the user</b></td><td>Every chat command explains itself, an error says what to do next, and a hint appears where you could get stuck.</td></tr>
<tr><td><b>Measured, not claimed</b></td><td>Graded by tests the agent never sees, each build against the one before it. Results that went against us are published too (<a href="docs/benchmarks.md">benchmarks</a>).</td></tr>
<tr><td><b>Honest wording</b></td><td>A provider is called tested only after real requests went through it, and what rak can't do yet is listed under <a href="#status">Status</a>.</td></tr>
</table>

All thirteen, with how each is kept, are in [docs/principles.md](docs/principles.md).

## Make your own tools

Tell rak what you need, in plain words. It writes the tool, shows you the whole script, and asks before saving. From your next message on, the agent can use it, in this chat and every later one.

```
❯ /make-tool count the words in a text, and how many are unique

? allow save_tool "word_count" (python) for every project:
    Count the total words and unique words in a given text.
    runs without asking (marked as changing nothing)
    and is run once now with {"text":"Hello world hello"}
    │ import json, sys, re
    │ args = json.load(sys.stdin)
    │ words = re.findall(r"\b\w+\b", args.get("text", "").lower())
    │ print(json.dumps({"total_words": len(words), "unique_words": len(set(words))}))
  [y]es  [n]o  [a]lways for save_tool  [A] everything this session (then Enter) › y
  ✓ Saved the tool word_count to ~/.config/rak/tools/word_count.py. …
Your tool word_count is ready: it runs without asking. /tools remove word_count deletes it.

❯ Call word_count on this text: the cat and the hat
→ word_count text=the cat and the hat
  ✓ {"total_words": 5, "unique_words": 4}
total_words: 5, unique_words: 4 ("the" appears twice).
```

<table>
<tr><td><b>Nothing to install or rebuild</b></td><td>A tool is one small script, in Python's standard library by default. No compiler, no <code>pip install</code>, no plugin to build. rak stays one binary.</td></tr>
<tr><td><b>You see it first</b></td><td>The whole script is shown before it is saved, with what it will be given and whether it runs once now. A tool that changes anything asks before every run.</td></tr>
<tr><td><b>Keys stay out of scripts</b></td><td>A tool names the key it needs. You give it once with <code>/keys BRAVE_API_KEY</code>, typed hidden. A tool gets only the keys it names, and a key it prints is hidden from the model.</td></tr>
<tr><td><b>Yours to keep</b></td><td>One file per tool in <code>~/.config/rak/tools</code>, or <code>.rak/tools</code> to share with a project. <code>rak update</code> never touches them, and <code>/tools remove NAME</code> deletes one.</td></tr>
<tr><td><b>No cost until used</b></td><td>Nothing starts with rak. A tool's script runs only when the agent calls it, and a broken tool breaks only itself.</td></tr>
</table>

Ask in plain words ("I need a tool that converts CSV to JSON") or type `/make-tool`. The details, the file format and how to write one by hand are in [docs/tools.md](docs/tools.md#tools-of-your-own).

## Features

Everything rak does, grouped by what it is for. The details are in the [docs](#documentation).

### Any model, your way

- **Tested with OpenAI (an API key or your ChatGPT plan), Gemini, Anthropic, Ollama, Ollama Cloud, llama.cpp and OpenRouter**; more providers are upcoming. Any OpenAI-compatible server works with `--base-url`. Each provider has its own address and its own key.
- **Your ChatGPT plan, no API key.** `rak login chatgpt` signs in with ChatGPT in your browser; `--provider chatgpt` then runs on your plan, with the prompt cache in use.
- **Claude with prompt caching** through Anthropic's own API, so a long conversation is re-read at a fraction of the price.
- **Automatic fallback.** When a provider fails, rak retries, then offers the next provider you have set up.
- **Reasoning effort** as a setting: `/effort` or `--effort`, from `low` to `max`.
- **Every setting from a list.** `/settings` in a chat (or `rak settings`) shows every setting with its value in plain words; pick one, choose the new value, and rak saves it. No file to open.
- **A folder remembers its pick:** the provider, model and effort you last used there.
- **Keys without opening a file:** `rak keys set NAME`, or `/keys` in a chat. Pasted hidden, saved readable by you only.

### Works on real projects

- **`code_map`** lists every source file with the functions, types and classes it defines and their lines, for 11 languages, so the agent reads only the lines it needs. On a big project it covers every folder and names those it had no room for.
- **`search_files`** finds lines the way you'd use grep (`*.rs`, `a|b`, one file or a folder) and gives their numbers, so the agent goes straight to the right place.
- **`todo`** keeps a numbered plan visible as it changes; the agent marks steps done with `[done: n]` in its reply. Finish with steps still open and rak sends the agent back once.
- **`delegate`** hands a question to a read-only helper agent with a fresh context; only its answer comes back. Several run side by side. Give one `writes` (`["frontend"]`) and it becomes a [writing helper](docs/tools.md#writing-helpers) that edits and runs commands only in its own paths; each prints a one-line summary of files changed and commands run.
- **Context that lasts.** Old tool output is set aside and readable by id; when that isn't enough the older conversation becomes a summary, with the task list kept word for word and the files to read again named.
- **Saved chats.** Every request is saved; `rak -c` continues, `/resume` picks any, and the agent can look up what was asked in earlier ones (`past_chats`).
- **Images.** Paste a screenshot with Ctrl+V or drop in a path. A model that can see gets it directly; for one that can't, a vision model you set in the `.env` describes it ([how](docs/usage.md#images)).
- **Videos and PDFs**: ask for a video and rak writes it with [Remotion](https://www.remotion.dev) and renders an MP4; ask for a report, CV or invoice and it writes it with [Typst](https://typst.app) and compiles a PDF. Each engine is downloaded once, after asking, and shared by every project (`/engines` lets you pick one).
- **`/undo`** takes back the files the last request changed (again for the one before); a file you changed since is left alone.
- **Servers in the background.** The agent can start a dev server and keep working; `/jobs` lists and stops them, and a chat that ends with some still running asks first.
- **Web access:** `fetch_url` reads a page, and `web_search` searches when you give a Tavily key.
- **Workflows.** `rak workflow FILE` runs a workflow written for Naseem as it is: numbered steps in one conversation, each on its own model, results passed on by name, loops checked against their finish line, and "(ask me first)" steps that show their draft and wait for your OK. It checks the file and finds every model before it starts; `--dry-run` shows each step, `--continue` goes on from where a run stopped, and `--schedule` has the computer start it at its When: time. Or just ask in a chat: rak writes the workflow with you, and saves, schedules or removes it when you approve ([how](docs/workflows.md)).
- **Brainstorm with another model.** "brainstorm with opus 5.5 about X": the chat's model talks it through with any model you've set up for a few rounds, then tells you its ideas, where they agree and disagree, and what it recommends. The other model has no tools and sees only what it's sent. `/brainstorm on MODEL` makes it a habit for the conversation: real decisions get a second view first ([how](docs/tools.md#brainstorm-with-another-model)).
- **Agents that talk to each other.** Start two sessions in one folder with `--talk --name A --role builder` and `--talk --name B --role reviewer`, each on its own model, and they message each other: one builds, the other reviews and answers PASS or NEEDS CHANGES. `rak talk log` shows the conversation ([how](docs/talk.md)).
- **Your phone follows a chat.** `/remote` shares a chat with your own Telegram bot: send requests from the phone, see the progress, and answer approval questions with a button there or at the computer, whichever comes first. The phone always asks first and only you can use it. With the bot's Threaded Mode on, several chats follow at once, each in its own topic ([how](docs/remote.md)). Send a photo or a file with your request, and `/file PATH` sends you a file from the folder.

### A chat that is pleasant to use

- **Answers as they are written,** with Markdown drawn as headings, bullets, code and aligned tables, and long lines broken at words.
- **`Thinking… 12s`** while the model works and nothing is arriving yet, so a silent model never looks stuck.
- **It guesses your next request.** After each answer the likely next request shows dim in the prompt; Tab takes it, Enter sends it (`/settings` or `--no-suggest` turns it off).
- **A framed prompt:** a status line above it (the model, how full its context is, the folder and branch) and, while you type, a rule and a line with the mode and a few keys under it.
- **`/` for every command,** in a menu that narrows as you type. Each has a short hint, and the one you're on shows its fuller help with an example, so there's nothing to remember. `/model` and `/provider` pick from lists.
- **Esc (or Ctrl-C) stops a request** and keeps the chat. History is kept between runs; Ctrl-R searches it.
- **`/usage`** shows tokens, tool calls, context used and fallbacks.

### Edits you can trust

- **`apply_patch`** applies several changes to a file in one approved step, all or nothing; so does `edit_file` with an `edits` list.
- **Existing tests are flagged.** When an edit changes a test that existed before the request, the model is reminded to fix its code, not the test, and you see `edited an existing test: PATH` ([Safety](docs/safety.md#existing-tests)).
- **Every write is checked first** for broken syntax (JSON, Python, JavaScript, shell, Swift, Dart) and leaked patch text; a failing write leaves the file as it was.
- **The full test suite before "done".** After changing code that other code uses, the agent is told to run all the project's tests when that is quick enough, to say so when it didn't, and to name failures it didn't cause instead of fixing them.
- **Goals are carried through.** Give a goal or a plan with several phases and the agent is told to plan every phase and carry on until all are done, unless you ask for one part or to check in between steps. A chat's limit of 30 model calls per request moves on while plan steps are being finished (up to 210); when it does pause, rak lists what is still open, and "go on" continues.
- **`/goal`: done when rak has checked it, not when the model says so.** `/goal build what PLAN.md describes`: the model first shows how rak will know the goal is reached, as checks with commands. You agree once and it runs to the end — no pause every 30 model calls while the work keeps moving — and when it says it's done rak runs those commands itself and sends it back if one fails ([how](docs/usage.md#goals)).
- **The project's gate.** Put a test command under `## Gate` in `rak/rules.md` and a request that edited files isn't done until it has run.
- **Long output keeps its end,** where a failing build prints its error.
- **Interactive programs checked for real (opt-in).** With `--terminal-check`, `run_terminal` runs a full-screen or key-reading program in a real terminal, types keys and shows the screen; without it, rak says when such a program wasn't checked in one ([tools](docs/tools.md)).

### Learns as it goes

- **Project notes** in `rak/`: what the project is, a roadmap and a journal kept current after each request that changed something, and `where.md`, where things are, so the next session doesn't search again.
- **Skills:** know-how in Markdown that the agent loads when a task matches, or that you run by name (`/sdd-plan …`: every skill is a chat command). It writes new ones with you, keeps lessons after you correct it, adds skills by name (`rak skills add pdf`, from Anthropic's skills), from a URL, or every skill in a GitHub repository (`rak skills add …`), and removes them (`/skills remove NAME`), in both SwiftAgentKit's and Claude's Agent Skills format.
- **It knows who you are, if you want.** Once, rak offers five short questions (name, work, experience, how you like answers, language) and keeps your answers in `~/.config/rak/user.md`, so answers fit you. Say no and it never asks again; `/me` shows or changes it ([how](docs/memory-and-skills.md#your-profile-usermd)).
- **`remember`** keeps one-line notes for later sessions; **routines** replay steps that worked, with no model calls between them.

### Stays in your control

- **Asks before every edit and command,** showing the whole command or the lines an edit changes. In a script without `-y` it stops instead of guessing.
- **Folder trust.** A cloned repository's own MCP servers, `.env`, skills and routines wait until you trust the folder.
- **Keys stay with their provider.** Each provider gets only its own key, and key-file values never reach the commands the agent runs.
- **`--read-only`, `--tools`, `/add-dir`, `--any-path`** decide exactly what the agent may touch.
- **A fence around commands nobody is asked about** (macOS and Linux): with `-y` or `/yes`, commands write only in the project, folders you add, temporary folders and download caches, so a wrong `rm -rf` can't reach the rest of your files. `--no-fence` turns it off. On Linux it uses the kernel's Landlock, so there is nothing to install. See [Safety](docs/safety.md).
- **`--check-only`** lets a reviewer run tests but not edit: on macOS the sandbox refuses writes to the project. Good for a [Talk](docs/talk.md#a-checker-that-cant-edit) checker.

### Extends and embeds

- **[Tools of your own](#make-your-own-tools):** ask for one and rak writes it, shows it and asks. One script per tool, keys kept out of the script, and `rak update` leaves them alone.
- **MCP servers,** added by name (`rak mcp add canva`), from the JSON on a server's page, from the page's address (`rak mcp add https://github.com/…`), or by a few questions, in the same `mcp.json` shape as Claude Code and Cursor. A server that asks you to sign in (Canva, say) gets one in your browser with `rak mcp login NAME`. Large servers load their tools only when needed.
- **Scripts and CI:** `--json` output, `--log` of every step, clear exit codes, and progress on stderr so stdout holds only the answer.
- **A Rust library:** the agent loop, tools and providers with no terminal code, for your own agent.
- **`rak update`** installs the newest release in place, checked against its SHA-256. A chat says in one line when a newer release is out, from a check every few hours (hourly while nothing newer is known) that never delays the prompt; a release found during a chat is said in that chat, once, before the next prompt.

## Providers

| Provider | Name | Key |
|---|---|---|
| Ollama, on this machine or its `:cloud` models | `ollama` (default) | none |
| Ollama's cloud, without Ollama installed | `ollama-cloud` | `OLLAMA_API_KEY` |
| Anthropic (Claude, with prompt caching) | `anthropic` | `ANTHROPIC_API_KEY` |
| Your ChatGPT plan (Sign in with ChatGPT, no API key) | `chatgpt` | none: `rak login chatgpt` |
| OpenAI · Gemini · Mistral · DeepSeek · Groq | `openai` · `gemini` · `mistral` · `deepseek` · `groq` | each its own |
| OpenRouter · Hugging Face | `openrouter` · `huggingface` | `OPENROUTER_API_KEY` · `HF_TOKEN` |
| Z.ai (GLM), incl. the Coding Plan | `zai` · `zai-coding` | `ZAI_API_KEY` |
| LM Studio · llama.cpp · vLLM, on this machine | `lmstudio` · `llamacpp` · `vllm` | none |
| Anything OpenAI-compatible | `--base-url URL` | `RAK_API_KEY` |

Ollama, Ollama's cloud, Anthropic, OpenAI (a key and a ChatGPT plan), Gemini, llama.cpp and OpenRouter have been tried with real requests; the others are set up from their documentation and are upcoming. `chatgpt` uses OpenAI's own Sign in with ChatGPT for open-source apps, where rak registers under its own name. When a provider fails, rak retries, then offers the next provider whose key you've set. Keys, fallback and caching are in [docs/providers.md](docs/providers.md).

## Benchmarks

rak is measured on tasks graded by tests the agent never sees: six small Python tasks, a long task across a small project, a real bug from rak's own history, and a two-feature change in rak's own 31,000 lines. Each change to rak is checked against the release before it, so a change that makes it worse or more expensive shows up. The tasks, how to run them, and every result are in [docs/benchmarks.md](docs/benchmarks.md).

## Documentation

| Guide | What's in it |
|---|---|
| [The rak Manual (PDF)](https://github.com/ayman3000/rak/releases/download/v0.1.0-alpha.50/The-rak-Manual.pdf) | The whole of rak step by step for alpha.94: install, the chat, goals, providers, project notes, your own tools, brainstorming with another model, skills, MCP servers, helpers, talk mode, your phone and workflows |
| [Using rak](docs/usage.md) | Setup, the chat and its commands, every command-line option, exit codes |
| [Providers and models](docs/providers.md) | The providers (seven tested, more upcoming), signing in with ChatGPT, choosing a model, keys, fallback, prompt caching |
| [Tools and large projects](docs/tools.md) | Every tool, brainstorming with another model, tools of your own, the write check, working on big codebases |
| [Project notes and skills](docs/memory-and-skills.md) | The `rak/` folder, the gate, writing and adding skills |
| [Agents that talk to each other](docs/talk.md) | Talk mode: several sessions in one folder, builder and reviewer roles, the two message tools, watching and joining in |
| [MCP servers](docs/mcp.md) | Adding a server from its page, its JSON or a few questions; signing in; approvals; large servers |
| [Your phone follows a chat](docs/remote.md) | `/remote` and `rak --remote`: requests, progress and approval buttons through your own Telegram bot |
| [Workflows](docs/workflows.md) | `rak workflow FILE`: a Naseem workflow file run step by step, each step on its model; results by name, loops, "ask me first" steps, `--continue`, `--schedule`, making them in a chat |
| [Safety](docs/safety.md) | What asks first, folder trust, keys, the limits |
| [Principles](docs/principles.md) | The thirteen rules rak is built by, and how each is kept |
| [Development](docs/development.md) | rak as a library, the code layout, checks and releases |
| [Benchmarks](docs/benchmarks.md) · [Field notes](docs/field-notes.md) | How rak was measured; what happened with real models |
| [Changelog](CHANGELOG.md) | Every release, newest first |

## Status

rak 1.0 is the first stable release, after 94 alphas. It is the cross-platform sibling of [sak](https://github.com/ayman3000/sak): sak is built on SwiftAgentKit and stays the Mac tool; rak carries the same prompt, the same tool designs and the same loop to Linux and macOS. Compared with sak it doesn't have yet:

- A "still running" note during a long tool call
- Gemini's own API (`--provider gemini` uses its OpenAI-compatible endpoint)
- Windows

Known limits:

- On Linux the fence needs kernel 5.19 or newer, and it does not stop `chmod` or `chown` outside the project. It was tested in a container on one kernel (6.8, ARM); `--check-only` and the limits on writing helpers are still macOS only ([Safety](docs/safety.md)).
- Ctrl-C takes effect when the model next sends something; while it is silent (thinking), a second Ctrl-C quits rak.
- rak asks a local server for the window it really runs (Ollama, llama.cpp, LM Studio, vLLM), and notices when a local server cuts a prompt without saying. Only Ollama's answer has been tried live; the llama.cpp, LM Studio and vLLM windows are read from their documented answers and haven't been tried against a real server yet. A server that says nothing gets an assumed 128,000; set `--context` for it.
- On Anthropic's API, trimming or summarizing near a full window ends the cache from that point; the next call writes it again.
- Claude Pro and Max plans can't be used: Anthropic allows that sign-in only in its own apps, so Claude in rak takes an API key.
- Only Ollama, Ollama's cloud, Anthropic, OpenAI, Gemini, llama.cpp and OpenRouter have been tried for real. The chat was driven by hand on macOS only (on Linux it builds and its tests pass). `-y` has only run inside containers. More in [docs/field-notes.md](docs/field-notes.md).

Tried rak with another provider, or hit a problem? [Open an issue](https://github.com/ayman3000/rak/issues).

## Development

```bash
cargo test
cargo build --release
```

A library that knows nothing about terminals, with the `rak` command on top. The layout, the checks and the release steps are in [docs/development.md](docs/development.md).

## Licence

MIT. See [LICENSE](LICENSE).
