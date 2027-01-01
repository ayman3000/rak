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
  <a href="#see-it-work">Demo</a> ·
  <a href="#install">Install</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#how-rak-checks-a-goal">Verification</a> ·
  <a href="#permissions">Permissions</a> ·
  <a href="#providers">Providers</a> ·
  <a href="#benchmarks">Benchmarks</a> ·
  <a href="#documentation">Docs</a> ·
  <a href="https://github.com/ayman3000/rak/releases/download/v1.0.0/The-rak-Manual.pdf">Manual (PDF)</a>
</p>

# rak

**A coding agent for the terminal that checks its work before it says done.**

Give rak a goal and agree on what counts as finished. When the model says it's done, **rak runs the checks itself**. If one fails, the model gets the output and keeps working.

- **Verified work.** You agree on the checks; rak runs them.
- **Your model.** Ollama or llama.cpp on your machine, or Claude, OpenAI, Gemini, OpenRouter or your ChatGPT plan.
- **Your call.** Review each edit and command, or approve a goal and let rak work.
- **One binary under 5 MB.** Linux and macOS. MIT licensed.

```bash
curl -fsSL https://raw.githubusercontent.com/ayman3000/rak/main/install.sh | sh
```

**rak 1.0 is here:** the first stable release, after 94 alphas.

[Quick start](#quick-start) · [Benchmarks](#benchmarks) · [Known limits](#status)

## See it work

A small project: `calc.py` has two bugs, and `test_calc.py` has three tests, two of them failing. One goal, recorded as it ran on rak 1.0.0 (gpt-6.2-sol on a ChatGPT plan). This is a shortened excerpt; the whole recording is folded below it.

```
❯ /goal Fix the two bugs in calc.py. Run all three tests in test_calc.py.
First: how rak will know the goal is reached. Nothing changes until you agree.
rak will call the goal reached when:
  1. An empty list averages to zero
  2. Percentages use a 100-point scale and round to one decimal place
  3. All three tests in `test_calc.py` pass
Start?
› s
[…] the model edits calc.py and runs the tests, each after a yes
All three agreed checks passed, including all three tests in test_calc.py.
  goal check 1 · python3 -E -B -c 'from calc import average; assert average([]) == 0'
  ✓ passes
  goal check 2 · python3 -E -B -c 'from calc import percent; assert percent(1, 4) == 25.0; assert percent(1, 6) == 16…
  ✓ passes
  goal check 3 · python3 -B -m unittest -v test_calc.CalcTests.test_average test_calc.CalcTests.test_average_of_nothi…
  ✓ passes
✓ Goal reached: rak ran 3 checks and all pass (28,572 input tokens).
```

**The model can say it is done; it does not get the final word.** rak ran the three agreed commands itself, and said "Goal reached" only after all three passed. Had one failed, its output would have gone back to the model.

<details>
<summary>The whole recording: the commands in full, the approval options and the diff</summary>

Lines marked `[…]` are cut for length, and the three check commands are shown whole, as `c` shows them; nothing else is changed.

```
❯ /goal Fix the two bugs in calc.py. Run all three tests in test_calc.py.
First: how rak will know the goal is reached. Nothing changes until you agree.
[…] rak reads calc.py and test_calc.py
rak will call the goal reached when:
  1. An empty list averages to zero
     $ python3 -E -B -c 'from calc import average; assert average([]) == 0'
  2. Percentages use a 100-point scale and round to one decimal place
     $ python3 -E -B -c 'from calc import percent; assert percent(1, 4) == 25.0; assert percent(1, 6) == 16.7'
  3. All three tests in `test_calc.py` pass
     $ python3 -B -m unittest -v test_calc.CalcTests.test_average test_calc.CalcTests.test_average_of_nothing test_calc.CalcTests.test_percent
Start?
  y  yes: edits and commands run without asking until the goal ends
     (commands can write only in this project)
     it can run for hours and use a lot of tokens — Esc stops it
  s  yes, but ask before each
  c  show the commands whole
  n  no
  or type what to change
› s
[…]
→ edit_file calc.py  (2 edits)
? allow edit_file calc.py  (2 edits):
      edit 1 of 2
    +     if len(numbers) == 0:
    +         return 0
          return sum(numbers) / len(numbers)
      edit 2 of 2
    -     return round(part / whole * 10, 1)
    +     return round(part / whole * 100, 1)
  [y]es  [n]o  [a]lways for edit_file  [A] everything this session (then Enter) › y
  ✓ Applied 2 edits (2 replacements) in calc.py.
[…] the model runs the tests itself, after a yes
Fixed both bugs in calc.py: average([]) now returns 0, and percent() uses the correct scale and rounds to one
decimal place.

All three agreed checks passed, including all three tests in test_calc.py.
[…]
  goal check 1 · python3 -E -B -c 'from calc import average; assert average([]) == 0'
  ✓ passes
  goal check 2 · python3 -E -B -c 'from calc import percent; assert percent(1, 4) == 25.0; assert percent(1, 6) == 16…
  ✓ passes
  goal check 3 · python3 -B -m unittest -v test_calc.CalcTests.test_average test_calc.CalcTests.test_average_of_nothi…
  ✓ passes
  4 turns · 5 tool calls · 17209 tokens in (10563 cached) · 396 out · 53.3 s
✓ Goal reached: rak ran 3 checks and all pass (28,572 input tokens).
```

</details>

<details>
<summary>An ordinary chat, without a goal: the same two bugs and the diff before approval</summary>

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

</details>

## Why rak?

**You decide what done means.** Ask for a feature, a bug fix or a change across the project. With `/goal`, you agree on the checks before work starts, and rak runs them itself before it reports success. [How a goal is checked](#how-rak-checks-a-goal)

**You choose the model.** Run one on your own machine, use a cloud provider or sign in with your ChatGPT plan. Changing the model doesn't change how you work. [Tested providers](#providers)

**You decide how much to hand over.** Review each edit and command, or approve a goal once and let rak work through it. Esc stops it. [What still asks](#permissions)

**You can see where it falls short.** The [benchmarks](#benchmarks) include the results that went against rak, and the [known limits](#status) are listed.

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

- **Pick a release or a folder:** `RAK_VERSION=v1.0.0` picks a release (default: the newest); `RAK_INSTALL_DIR` picks the folder. Nothing else on your system is changed.
- **Builds:** Linux on x86-64 and ARM (static, any distribution), macOS on Apple Silicon and Intel. Windows is not supported yet.
- **Read before you run:** download the script first (`curl -fsSL https://raw.githubusercontent.com/ayman3000/rak/main/install.sh -o install.sh`), read it, then run `sh install.sh`.
- **macOS:** the builds are not notarized. Installed with the script they just run; a build downloaded in a web browser needs `xattr -d com.apple.quarantine rak` first.
- **Updating:** `rak update` installs the newest release in place of the one you run, checked the same way (from alpha.26; before that, run the install command again). `rak update 1.0.0` picks a release; `rak update --check` only says whether a newer one is out. If you used both the script and `cargo install` at some point, remove the other copy (`cargo uninstall rak`) so the right one runs.
- **Pre-built archives** are on the [releases page](https://github.com/ayman3000/rak/releases).

</details>

## Quick start

Open a terminal in a project you know. Try a question before asking for changes.

```bash
rak                                    # a chat; the first run sets itself up
rak "explain what this project does"   # one request, then exit
rak -c "and now add the tests"         # continue this folder's last chat
```

1. **Run `rak`.** The first time, it asks for a provider (Ollama on your machine comes first when it is running, and needs no key), the provider's key (hidden as you type, saved readable by you only, checked before your first message), and a model from the provider's own list.
   Ollama on another machine? Run `export OLLAMA_HOST=host:port` before `rak setup` (or `rak`), and rak looks for Ollama there.
2. **Type `/init` in a project.** rak looks around and writes its notes in `rak/`, so every later session starts already knowing the project. A project with no notes reminds you with one line for its first three chats.

For a first task, pick a failing test. Tell rak what you want fixed and what to check. For example, in the calculator project above:

```text
/goal Fix the two bugs in calc.py. Run all three tests in test_calc.py.
```

Press `c` to see the proposed commands in full. For a first run, choose `s` so rak asks before each edit and command.

<details>
<summary>Switch models, manage keys, add tools or update rak</summary>

**Type `/`** for every chat command. The ones you will want first:

| To | Type |
|---|---|
| Add an MCP server by name, from its page or its JSON | `rak mcp add canva`, or `/mcp add` in a chat |
| Sign in to an MCP server that asks for it | `rak mcp login NAME` |
| Add a skill by name | `rak skills add pdf` |
| Switch provider, model or key | `rak setup` |
| See which keys are set, or add one | `rak keys`, `rak keys set NAME`, or `/keys` in a chat |
| Use your ChatGPT plan instead of an API key | `rak login chatgpt` |
| Get the newest release | `rak update` |

</details>

The full walkthrough, every chat command and every option are in [docs/usage.md](docs/usage.md). New to rak? [The rak Manual](https://github.com/ayman3000/rak/releases/download/v1.0.0/The-rak-Manual.pdf) (PDF, covers 1.0.0) goes through every feature step by step, from the first install to teams of agents.

## How rak checks a goal

1. **Agree on the checks.** The model reads the project and proposes what to check and how. Ask for changes before starting. If the model later proposes changing a check, rak waits for your approval.
2. **Run the checks.** When the model says it's done, rak runs the agreed commands. If one fails, rak sends the output back to the model for another attempt.
3. **Read the result.** rak says "Goal reached" only after all the commands pass. After three rounds without more checks passing, it stops and lists the failures. Anything a command can't verify is left for you to review.

A passing check tells you only what it tested. Read the proposed commands before you start: if they run only a new test, ask for the full suite too.

A goal can run for hours and use a lot of tokens. It can continue past 30 model calls while work progresses. Set `--max-calls` to pause at a limit you choose, or press Esc to stop. [How goals pause and resume](docs/usage.md#goals)

For ordinary requests, put a test command under `## Gate` in `rak/rules.md`. After edits, rak requires that command to **run**. That's different from requiring every agreed goal check to **pass**.

## Permissions

By default, you see the command or diff before approving it. For a goal, `s` keeps those prompts. **`y` lets edits and commands run without further prompts until the goal pauses or ends.** MCP tools still ask. When your phone follows the chat, everything asks.

Unattended commands have restrictions, with [limits on Linux](#status). Read [what the command fence covers](docs/safety.md) before giving a goal one approval.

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

Some of the results, each with the build and model it was measured on. None has been run again on 1.0.0 yet.

| What was measured | Build and model | Result |
|---|---|---|
| Six small tasks, two attempts each, before and after a change to cut wasted calls | `main` of 2026-12-11, kimi-k2.6 | Hidden checks 79/82 → 81/82; model calls 112 → 83; input tokens 465,640 → 327,999 |
| The same change | `main` of 2026-12-11, deepseek-v4.1-flash | 82/82 both times; model calls 87 → 83; **input tokens went up**, 457,728 → 473,447 |
| A CSV ledger task in an 8K context window, three attempts (an outside test) | alpha.71, Qwen4 35B | **Did badly:** 34 of 45 hidden checks, a median of 54 model calls and 22 summaries |
| The same ledger task with a normal window | alpha.71, kimi-k2.6 and deepseek-v4.1-flash | 40/45 and 45/45, in a median of 5 and 6 model calls |
| Six small tasks after adding the honesty rule | 2026-11-11, kimi-k2.6 | **9/12 on the first run,** 12/12 on the second |

## Features

Use `rak -c` to continue a chat, `/undo` to take back file changes from the last request, or `/usage` to see token counts. For larger tasks, you can split the work between agents.

<details>
<summary>Try a builder and a reviewer in two terminals</summary>

**Let two agents work together.** In two terminals in the same folder, start a builder and a reviewer (add `-m MODEL` to give each its own model; two different models catch more):

```bash
rak --talk --name A --role builder                # type the task: "Add a CSV export to src/report.py"
rak --talk --name B --role reviewer --check-only  # its request is already typed: press Enter
```

The builder does the work, sends it to B, and fixes what comes back. The reviewer runs the tests and answers PASS or NEEDS CHANGES, with file and line, without editing. `rak talk log` in a third terminal shows the conversation. See [Agents that talk to each other](docs/talk.md).

</details>

### Any model, your way

<details>
<summary>Providers, your ChatGPT plan, fallback, effort, settings and keys</summary>

- **Seven providers tested with real requests,** and more set up from their documentation ([the list](#providers)). Any OpenAI-compatible server works with `--base-url`. Each provider has its own address and its own key.
- **Your ChatGPT plan, no API key.** `rak login chatgpt` signs in with ChatGPT in your browser; `--provider chatgpt` then runs on your plan, with the prompt cache in use.
- **Claude with prompt caching** through Anthropic's own API, so a long conversation is re-read at a fraction of the price.
- **Automatic fallback.** When a provider fails, rak retries, then offers the next provider you have set up.
- **Reasoning effort** as a setting: `/effort` or `--effort`, from `low` to `max`.
- **Every setting from a list.** `/settings` in a chat (or `rak settings`) shows every setting with its value in plain words; pick one, choose the new value, and rak saves it. No file to open.
- **A folder remembers its pick:** the provider, model and effort you last used there.
- **Keys without opening a file:** `rak keys set NAME`, or `/keys` in a chat. Pasted hidden, saved readable by you only.

</details>

### Works on real projects

<details>
<summary>Code map, search, plans, helpers, saved chats, images, workflows, brainstorming and your phone</summary>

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
- **Your phone follows a chat.** `/remote` shares a chat with your own Telegram bot: send requests from the phone, see the progress, and answer approval questions with a button there or at the computer, whichever comes first. The phone always asks first and only you can use it. With the bot's Threaded Mode on, several chats follow at once, each in its own topic ([how](docs/remote.md)). Send a photo or a file with your request, and `/file PATH` sends you a file from the folder.

</details>

### A chat that is pleasant to use

<details>
<summary>Streaming answers, the prompt, the command menu, stopping a request and usage</summary>

- **Answers as they are written,** with Markdown drawn as headings, bullets, code and aligned tables, and long lines broken at words.
- **`Thinking… 12s`** while the model works and nothing is arriving yet, so a silent model never looks stuck.
- **It guesses your next request.** After each answer the likely next request shows dim in the prompt; Tab takes it, Enter sends it (`/settings` or `--no-suggest` turns it off).
- **A framed prompt:** a status line above it (the model, how full its context is, the folder and branch) and, while you type, a rule and a line with the mode and a few keys under it.
- **`/` for every command,** in a menu that narrows as you type. Each has a short hint, and the one you're on shows its fuller help with an example, so there's nothing to remember. `/model` and `/provider` pick from lists.
- **Esc (or Ctrl-C) stops a request** and keeps the chat. History is kept between runs; Ctrl-R searches it.
- **`/usage`** shows tokens, tool calls, context used and fallbacks.

</details>

### Edits you can trust

<details>
<summary>Patches, the write check, flagged tests, the full suite and long plans</summary>

- **`apply_patch`** applies several changes to a file in one approved step, all or nothing; so does `edit_file` with an `edits` list.
- **Existing tests are flagged.** When an edit changes a test that existed before the request, the model is reminded to fix its code, not the test, and you see `edited an existing test: PATH` ([Safety](docs/safety.md#existing-tests)).
- **Every write is checked first** for broken syntax (JSON, Python, JavaScript, shell, Swift, Dart) and leaked patch text; a failing write leaves the file as it was.
- **The full test suite before "done".** After changing code that other code uses, the agent is told to run all the project's tests when that is quick enough, to say so when it didn't, and to name failures it didn't cause instead of fixing them.
- **Multi-phase plans in ordinary chat.** Give a goal or a plan with several phases and the agent is told to plan every phase and carry on until all are done, unless you ask for one part or to check in between steps. A chat's limit of 30 model calls per request moves on while plan steps are being finished (up to 210); when it does pause, rak lists what is still open, and "go on" continues.
- **Explicit goals.** Try `/goal build what PLAN.md describes` to [agree on checks](#how-rak-checks-a-goal) first.
- **Long output keeps its end,** where a failing build prints its error.
- **Interactive programs checked for real (opt-in).** With `--terminal-check`, `run_terminal` runs a full-screen or key-reading program in a real terminal, types keys and shows the screen; without it, rak says when such a program wasn't checked in one ([tools](docs/tools.md)).

</details>

### Learns as it goes

<details>
<summary>Project notes, skills, your profile and routines</summary>

- **Project notes** in `rak/`: what the project is, a roadmap and a journal kept current after each request that changed something, and `where.md`, where things are, so the next session doesn't search again.
- **Skills:** know-how in Markdown that the agent loads when a task matches, or that you run by name (`/sdd-plan …`: every skill is a chat command). It writes new ones with you, keeps lessons after you correct it, adds skills by name (`rak skills add pdf`, from Anthropic's skills), from a URL, or every skill in a GitHub repository (`rak skills add …`), and removes them (`/skills remove NAME`), in both SwiftAgentKit's and Claude's Agent Skills format.
- **It knows who you are, if you want.** Once, rak offers five short questions (name, work, experience, how you like answers, language) and keeps your answers in `~/.config/rak/user.md`, so answers fit you. Say no and it never asks again; `/me` shows or changes it ([how](docs/memory-and-skills.md#your-profile-usermd)).
- **`remember`** keeps one-line notes for later sessions; **routines** replay steps that worked, with no model calls between them.

</details>

### Stays in your control

<details>
<summary>Approvals, folder trust, keys, what the agent may touch and the fence</summary>

- **Asks before every edit and command,** showing the whole command or the lines an edit changes. In a script without `-y` it stops instead of guessing.
- **Folder trust.** A cloned repository's own MCP servers, `.env`, skills and routines wait until you trust the folder.
- **Keys stay with their provider.** Each provider gets only its own key, and key-file values never reach the commands the agent runs.
- **`--read-only`, `--tools`, `/add-dir`, `--any-path`** decide exactly what the agent may touch.
- **A fence around commands nobody is asked about** (macOS and Linux): with `-y` or `/yes`, commands write only in the project, folders you add, temporary folders and download caches, so a wrong `rm -rf` can't reach the rest of your files. `--no-fence` turns it off. On Linux it uses the kernel's Landlock, so there is nothing to install. See [Safety](docs/safety.md).
- **`--check-only`** lets a reviewer run tests but not edit: on macOS the sandbox refuses writes to the project. Good for a [Talk](docs/talk.md#a-checker-that-cant-edit) checker.

</details>

### Extends and embeds

<details>
<summary>Your own tools, MCP servers, scripts and CI, the Rust library and updates</summary>

- **[Tools of your own](#make-your-own-tools):** ask for one and rak writes it, shows it and asks. One script per tool, keys kept out of the script, and `rak update` leaves them alone.
- **MCP servers,** added by name (`rak mcp add canva`), from the JSON on a server's page, from the page's address (`rak mcp add https://github.com/…`), or by a few questions, in the same `mcp.json` shape as Claude Code and Cursor. A server that asks you to sign in (Canva, say) gets one in your browser with `rak mcp login NAME`. Large servers load their tools only when needed.
- **Scripts and CI:** `--json` output, `--log` of every step, clear exit codes, and progress on stderr so stdout holds only the answer.
- **A Rust library:** the agent loop, tools and providers with no terminal code, for your own agent.
- **Update notices.** A chat says in one line when a newer release is out, from a check every few hours that never delays the prompt; `rak update` installs it.

</details>

## Make your own tools

<details>
<summary>Walk through a custom tool</summary>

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

## Documentation

| Guide | What's in it |
|---|---|
| [The rak Manual (PDF)](https://github.com/ayman3000/rak/releases/download/v1.0.0/The-rak-Manual.pdf) | The whole of rak step by step for 1.0.0: install, the chat, goals, providers, project notes, your own tools, brainstorming with another model, skills, MCP servers, helpers, talk mode, your phone and workflows |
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

## What's new

**v1.0.0** (2027-01-01): the first stable release. What 94 alphas added up to: goals that rak checks itself, a fence around commands on macOS and Linux, seven tested providers including your ChatGPT plan, your own tools, skills and MCP servers, helpers, agents that talk to each other, workflows, and your phone as a remote. Since alpha.94 it adds two fixes: Brainstorm and workflows find a model by its Ollama cloud name too. `rak update` moves an alpha to it like any other release.

The [changelog](CHANGELOG.md) lists every release, including the alphas.

## Status

rak (Rust Agent Kit) 1.0 is the first stable release, after 94 alphas. It runs on Linux and macOS; Windows is not supported yet.

Known limits:

- On Linux the fence needs kernel 5.19 or newer, and it does not stop `chmod` or `chown` outside the project. It was tested in a container on one kernel (6.8, ARM); `--check-only` and the limits on writing helpers are still macOS only ([Safety](docs/safety.md)).
- Ctrl-C takes effect when the model next sends something; while it is silent (thinking), a second Ctrl-C quits rak.
- rak asks a local server for the window it really runs (Ollama, llama.cpp, LM Studio, vLLM), and notices when a local server cuts a prompt without saying. Only Ollama's answer has been tried live; the llama.cpp, LM Studio and vLLM windows are read from their documented answers and haven't been tried against a real server yet. A server that says nothing gets an assumed 128,000; set `--context` for it.
- On Anthropic's API, trimming or summarizing near a full window ends the cache from that point; the next call writes it again.
- Claude Pro and Max plans can't be used: Anthropic allows that sign-in only in its own apps, so Claude in rak takes an API key.
- Only Ollama, Ollama's cloud, Anthropic, OpenAI, Gemini, llama.cpp and OpenRouter have been tried for real. The chat was driven by hand on macOS only (on Linux it builds and its tests pass). `-y` has only run inside containers. More in [docs/field-notes.md](docs/field-notes.md).

rak is the cross-platform sibling of [sak](https://github.com/ayman3000/sak): sak is built on SwiftAgentKit and stays the Mac tool; rak carries the same prompt, the same tool designs and the same loop to Linux and macOS. Two things sak has that rak doesn't yet: a "still running" note during a long tool call, and Gemini's own API (`--provider gemini` uses its OpenAI-compatible endpoint).

Tried rak with another provider, or hit a problem? [Open an issue](https://github.com/ayman3000/rak/issues).

## Development

```bash
cargo test
cargo build --release
```

A library that knows nothing about terminals, with the `rak` command on top. The layout, the checks and the release steps are in [docs/development.md](docs/development.md).

## Licence

MIT. See [LICENSE](LICENSE).
