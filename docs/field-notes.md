# Field notes

What happened when rak's features were tried by hand with real models. These are a handful of tries, not measurements; they explain why some prompt lines and checks exist. Back to the [README](../README.md).

## Writing skills with the agent

Tried with kimi-k2.6:cloud (2026-11-11), in a test folder:

- **Asked for "a skill for writing git commit messages the way my team does":** it loaded `Write a skill` and asked three questions. After the answers it showed a draft, saved it when told to, and the file was there.
- **Corrected after recovering on its own:** told to run `python3 test_app.py`, it saw the error and switched to `./check.sh`. The user then said "Next time don't run the file directly: in this project tests always go through `./check.sh`, because it sets APP_ENV first". It saved a project skill holding the rule and the reason. A new session asked to "run the tests" loaded that skill and ran `./check.sh` first.
- **Corrected after a refusal:** the user said no to `APP_ENV=test python3 test_app.py` and wrote "No. In this project tests always go through ./check.sh…". In three tries, each with a different wording of the prompt line, it ran `./check.sh` but kept nothing. With the reminder added to what the model is told after a no, the same exchange made it save the lesson unasked (one try).
- **A plain correction with no refusal and no "next time"** was tried once, before the prompt line existed, and nothing was kept.

These are a handful of tries with one model, not a measurement. A lesson was kept when the user said no to a step or said the correction was for next time. If a correction matters, you can also just ask the agent to save it.

## The iOS app skill

[`skills/ios-app.md`](../skills/ios-app.md) builds an iOS app from the terminal and runs it in the Simulator, without an Xcode project: `swiftc` for the Simulator, `simctl` to install, launch and screenshot it, and a Swift package for logic tests. Without it, gemma4:31b-cloud asked to "create an Xcode weather project with one nice screen and test it" invented a command that does not exist (`xcodebuild -create-project`), then gave up on the Simulator and told the user to finish in Xcode. With it, the same model built the app, fixed its own compile error, launched it in the Simulator, ran its test, and reported which checks it made.

A second session, after the skill learned launch arguments and the app's log, and with `view_image`, asked the same model for a weather app for Egyptian cities with a Settings tab, using the free Open-Meteo API, tested on the Simulator. Before writing any code the model called the API with `curl` for three cities. It tested the decoding with `swift test`, opened the Settings screen through a launch argument (the app still starts on its main screen), and looked at both screenshots with `view_image`; its descriptions matched what was on screen. One claim went too far: it reported the fetches as verified from a log that printed "Verified" even when a fetch failed, from test code that ran on every launch. The skill now forbids both.

## Large projects

A line in the system prompt says when to use these. The four tools add 214 input tokens to every call (1,157 → 1,371 with skills off, kimi-k2.6:cloud).

Tried with kimi-k2.6:cloud (2026-11-11):

- **A multi-file build:** a library CLI in Python, with models, JSON storage, argparse commands and tests, done with `-y` in the benchmark's container. It kept a five-step task list from start to finish, ran its tests, and ran the CLI end to end. I ran its 7 tests again afterwards: they pass. Its first `todo` call named the field `name` instead of `text`; the tool now takes either.
- **A question about rak's own code** (about 45 files): "every condition under which this program talks to Anthropic's API, with file:line". Without the system-prompt line, it never used `code_map` (128,000 and 185,000 input tokens in two runs). With it, it started with `code_map` each time; runs took 88,000, 136,000 and 211,000 tokens, so the model's own choices vary more than the tools change. The answers were right every time.
- **`delegate`:** kimi did not choose it on its own, even for "summarize how every tool checks its inputs" (13 files read in its own context). Asked to use it, the helper found the right file; one line number was exact and one was off by five. The main conversation spent three turns.

Compaction was tried with kimi-k2.6:cloud (2026-11-12) by forcing a tiny window (`--context 4000`) on a read-only chat about rak's own files. A second request summarized the first ("summarizing 7 earlier messages"), and the model still named the three files the first request was about. In the first request there was nothing older to summarize, so the last-resort step replaced the file just read with its note; the model answered about that file from the note instead of reading it again, and got it wrong. With real windows (128K and up) a single read of at most 40,000 characters does not reach that step.

On 2026-11-28, with a "when to delegate" paragraph in the system prompt and requests that never mentioned helpers: deepseek-v4.1-flash:cloud sent a 15-file read-only survey of `src/tools` to two parallel helpers (34 helper steps, 7 reads of its own, 660K tokens in, 70 s). Claude Haiku 5.5 and kimi-k2.7-code read the files themselves (16 and 12–18 reads). None of the three delegated a two-file frontend/backend change or a one-file fix; all made them correctly alone. Writing helpers have so far run only when the request asked for them.

On 2026-12-07 these were tried:

- **`code_map` on large codebases:** django (7,105 files), vscode (22,366) and rust (65,172), shallow clones. Each map took 0.1–0.2 s. The old order went depth-first and stopped at 5,000 files. On rust it never reached `compiler/` or `library/` and did not name them; on django, vendored jQuery and select2 filled the map before `django/db`. The map now fills level by level across all folders, takes vendored, test and doc folders last, looks at up to 100,000 files, and names every top folder it did not reach (rust: `compiler: 2988, library: 2389, tests: 45889`).
- **Anthropic's real "prompt is too long":** Claude Haiku 4.5 read 25 files of about 14K tokens each, with `--context 2000000` so rak did not trim first. The server refused twice; each time rak summarized the older part and asked again, and all 25 code words in the answer were right (790K tokens in, about half cached).
- **Filling the real 200K window** (same files, the todo list on, read-only, so no container): the todo list survived every compaction. rak's estimate (3 characters a token) ran under for this text of words and numbers, so the server's refusal triggered compaction each time. Haiku lost details: the summary is written from the start of each tool output only, and five codes read before a compaction came back invented. Two changes followed: the checkpoint names the files whose contents are gone (carried across later compactions) and says to read them again, not guess; and when one reply makes several tool calls, each result starts with a label naming its call (Haiku had put 12 files' codes under the wrong names). With the first change Haiku read the files again and invented nothing, though it still misnamed some; on another run it did not read again. Results vary from run to run with this model.
- **`delegate` without being asked:** glm-5.4, minimax-m3 and gpt-oss:120b, on a survey of every tool in `src/tools`, all read the files themselves (12–24 reads). kimi-k3 reached for `grep` through `run_shell`, which needs approval, so the unattended run stopped. So far only deepseek-v4.1-flash has delegated on its own.

On 2026-11-12 deepseek-v4.1-flash chose `delegate` on its own for "check the codebase" (about 38 reads in the helper, 1.3M input tokens for the request, 93% cached). On 2026-11-14 kimi-k2.7-code used it when asked, reading 14 files in the helper while the main context went from 2.9K to 6.2K tokens.

## Parallel helpers

On 2026-11-14 kimi-k2.6:cloud, asked to use two `delegate` calls in one reply on rak's own code (one about the stall limit, one about the journal archive), ran both helpers side by side: their steps arrived interleaved (`[2]`, `[1]`, `[2]`), both answers were right, and the request took 75 s with `2 tool calls (+5 in helpers)`. Later that day Claude Haiku 5.5, given two independent questions about rak's code and told only to keep its own context small, split them into two `delegate` calls in its first reply on its own. The helpers made 22 tool calls between them; the request took 48 s, 287K input tokens (224K from the cache) and 2 turns of the main conversation. Both answers matched the code (the MCP `readOnlyHint` check, the write check's parsers and its 5-lines-and-20% rule); line numbers were approximate.

## The helper budget

On 2026-11-14, with kimi-k2.6:cloud and `--helper-budget 6000`, a helper asked how `src/notes.rs` applies roadmap edits read five files, was stopped at the cap, and answered with what it had, ending with what it could not check; the note about the budget came back with it. In an earlier try with a 20,000 budget the helper read all 21 files of `src/cli` in one step and then sent two empty replies, so it ended with no answer; the budget never came into it, because only the step after a call counts it. An empty helper answer now comes back as an error that says so, instead of a bare footer the main model could not use.

## What has been tested where

Not yet tested: Windows (not built yet), and any public benchmark. Anthropic's real API was tried on Claude Haiku 5.5 (2026-11-11): the first call wrote 1,514 tokens to the cache and the second read all 1,514 back, writing only the 87 new ones. Its other paths (thinking blocks sent back, refusal fallbacks) are tested against a local stand-in. The chat and the MCP client were driven by hand on macOS only; on Linux they build and their unit tests pass. The MCP client was tried with one real server (the reference filesystem server, a program); web-address servers are covered by a unit test against a stand-in. Auto mode (`-y`) has only been run inside the benchmark's containers.
