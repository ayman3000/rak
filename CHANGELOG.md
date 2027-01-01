# Changelog

Every release of rak, newest first. The archives are on the [releases page](https://github.com/ayman3000/rak/releases).

**v1.0.0** (2027-01-01): the first stable release. It is alpha.94 with two fixes: Brainstorm and workflows now find a model by its Ollama cloud name too (`…:cloud`, `…:1214-cloud`), keeping a pinned version. `rak update` and the install command move an alpha to it like any other release.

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

**v0.1.0-alpha.84** (2026-12-23): a fence around commands nobody is asked about (macOS). With `-y`, `/yes` or an "always" answer, commands can write only in the project, folders you add, temporary folders and download caches, so a wrong `rm -rf` can't reach the rest of your files. When it stops something, rak says so: `/add-dir PATH` allows a folder, `--no-fence` turns it off for a run, and `/settings` for good. Commands you approve yourself run as before. See [Safety](docs/safety.md).

**v0.1.0-alpha.83** (2026-12-23): better search. `search_files` now understands `*.rs`, `src/**/*.ts` and `a|b`, can look inside one file, and shows each matching line with its number; when it finds nothing, it says how many files it checked. `read_file` numbers its lines. On two questions about rak's own code, models needed 4 to 7 calls instead of 18 to 38. Matching lines in `.env` files are not shown. See [Search that works like grep](docs/benchmarks.md#search-that-works-like-grep-2026-12-23).

**v0.1.0-alpha.82** (2026-12-19): fixes from testing. On a fresh install, a request typed at the first-run question ("Tell rak about yourself?") now runs instead of being lost. When a model writes a tool call as plain text instead of making it, rak asks it once to make the call, and a model that ends twice with nothing gets a clear "no final answer" instead of an empty one. With `--json` or `--quiet`, a switch to another model now says why: on stderr, and in `fell_back_why` in the JSON.

**v0.1.0-alpha.81** (2026-12-18): smaller calls. Rarely used tools (helpers, the web, images, brainstorm, patches, saving skills and tools) now wait in groups and are sent only once the model needs them, and the tools sent every time have shorter descriptions. Each call is about 42% smaller in a one-off run and 54% in a chat; on our benchmarks correctness is unchanged and input per task is about a third lower. `/tools` shows which groups are loaded. See [Tool groups](docs/tools.md#tool-groups).

**v0.1.0-alpha.80** (2026-12-16): brainstorming at every decision. `/brainstorm on kimi k2.6` has the chat's model talk real decisions through with that model first, for this conversation, then tell you what it said; the line under the prompt shows `brainstorm with kimi-k2.6`. `/brainstorm off` stops it. See [Brainstorming at every decision](docs/tools.md#brainstorming-at-every-decision).

**v0.1.0-alpha.79** (2026-12-16): brainstorm with another model. Say "brainstorm with opus 5.5 about X" in a chat: rak talks it through with any model you've set up for a few rounds, then tells you its ideas, where they agree and disagree, and what it recommends. The other model has no tools and sees only what it's sent. `RAK_BRAINSTORM_MODEL` sets a default partner. See [Brainstorm with another model](docs/tools.md#brainstorm-with-another-model).

**v0.1.0-alpha.78** (2026-12-16): workflows. `rak workflow FILE` runs a workflow file as Naseem writes it: numbered steps in one conversation, each on its own model, results passed on by name, loops checked against their finish line, and "(ask me first)" steps that show their draft and wait for your OK. It checks the file and finds every model before it starts; `--continue` goes on from where a run stopped. `--schedule` has the computer start it at its When: time (launchd on macOS, cron on Linux). Or ask in a chat: rak writes the workflow with you, and saves, schedules or removes it when you approve. See [Workflows](docs/workflows.md).

**v0.1.0-alpha.77** (2026-12-16): some fixes and enhancements.

**v0.1.0-alpha.76** (2026-12-15): Ollama's cloud now takes three requests at once (measured again today), so a chat on it runs two background helpers while you keep talking.

**v0.1.0-alpha.75** (2026-12-15): helpers in the background. Ask for work "in the background" and keep chatting: a read-only helper does it, and its answer comes back by itself when you're not typing (or with your next message when you are). `/helpers` lists and stops them. Helpers can also run on a model of their own (`--helper-model`, or Helpers in `/settings`), say a cheaper cloud model while you chat with a strong one. See [Background helpers](docs/tools.md#background-helpers). Also: keys typed while a reply runs show at the next prompt at once.

**v0.1.0-alpha.74** (2026-12-13): an easier first ten minutes. `rak setup` finds Ollama on another machine through `OLLAMA_HOST`; a server that is down or unreachable is reported in seconds, saying where its address came from and what to do; a chat started with a model the server doesn't have opens the model picker at once; a run before setup points to `rak setup`; a model that stays silent for a minute gets a hint; and approval prompts say they end with Enter.

**v0.1.0-alpha.73** (2026-12-12): rak can check an interactive terminal program (a full-screen app, a menu, a game) in a real terminal: `run_terminal` starts it, types keys, and returns the screen a person would see, even after a curses app quits. It is opt-in (`--terminal-check`, or Terminal check in `/settings`), because on our tests it cost more tokens without more working programs ([numbers](bench/terminal/README.md)). For everyone, when a piped run shows a program needed a terminal, rak says it wasn't checked in one.

**v0.1.0-alpha.72** (2026-12-11): rak uses the context window a local server really runs (Ollama, llama.cpp, LM Studio, vLLM) and notices a prompt that was cut without a word, so a small window no longer loses the conversation's start; fewer wasted model calls: task-list steps are marked done with `[done: n]` in the reply instead of a `todo` call each, and `edit_file` takes several changes to one file in one call; editing a test that existed before the request carries a reminder to fix the code instead (nothing is blocked). On a kimi task set, calls fell from 112 to 83 ([numbers](docs/benchmarks.md#fewer-wasted-calls-2026-12-11)).

**alpha.71:** a model the server doesn't have is named as such, and a chat offers that provider's models to pick from right away.

**alpha.70:** some fixes and enhancements.

**alpha.69:** `/settings` (or `rak settings`) changes any setting from a list, so you never open the settings file; the next-request guess can now be turned off for good.

**alpha.68:** rak guesses your next request and shows it dim in the prompt: Tab takes it, Enter sends it.

**alpha.67:** the prompt sits in a frame, with the mode under it; your phone following a chat is no longer experimental; some fixes and enhancements.

**alpha.66:** `rak/where.md` remembers where things are in your project, so the next session goes straight there instead of searching again.

**alpha.65:** some fixes and enhancements.

**alpha.64:** llama.cpp and OpenRouter join the tested providers; OpenRouter models show their real context window; a `<thinking>` block at the start of an answer is left out; a wrong server address is explained.

**alpha.63:** `code_map` covers every folder of a big project (level by level, up to 100,000 files) and names those it had no room for; after a long session is summarized, the files to read again are listed; several tool results in one step each say which call they answer.

**alpha.62:** gpt-6.2-sol and other newer OpenAI models work with `OPENAI_API_KEY`: rak sends OpenAI's own API the Responses way, so tools and a reasoning effort work together.

**alpha.61:** `/engines` is a list to pick from: Enter starts the prompt with "Use the Typst engine to make a PDF: " (or Remotion for a video), and each row says whether the engine is installed or how big it is.

**alpha.60:** PDFs with Typst: ask for a report, CV, invoice or letter and rak writes it in Typst and compiles a PDF, Arabic and right-to-left included; Typst (about 45 MB) is downloaded once, after asking, and checked against its SHA-256.

**alpha.59:** videos with Remotion: ask for one and rak writes it as React code and renders an MP4 in your project; the engine is downloaded once, after asking, and shared by every project (`/engines`).

**alpha.58:** Esc stops a request; `/undo` takes back the last request's files; Ctrl-R searches your history; photos and files from your phone (`/file` sends one back).

**alpha.57:** topics work when Telegram says they're off: rak tries the topic anyway, and shows Telegram's answer when it refuses (with the fix for "the chat is not a forum").

**alpha.56:** several chats on your phone, each in its own topic: turn on the bot's Threaded Mode and `/remote` in each folder opens a topic for it; topics are kept and reused, and one chat reads Telegram for all. See [Several chats at once](docs/remote.md#several-chats-at-once).

**alpha.55:** rak gets to know you: once, with your yes, five short questions (name, work, experience, how you like answers, language) kept in `~/.config/rak/user.md`; `/me` shows, edits or deletes it. `rak update` also asks GitHub which release is Latest.

**alpha.54:** connect your phone in five steps: the Telegram setup written as ordered steps in the README, the guide and the manual; `rak telegram setup` says when messages sent before it were skipped. See [Your phone follows a chat](docs/remote.md).

**alpha.53:** every command explains itself: the `/` menu shows a short hint per command, the selected one's fuller help with an example under the list, and the keys always; `/help` prints the same help.

**alpha.52:** your phone follows a chat (experimental): `/remote` or `rak --remote` shares a chat with your own Telegram bot; questions go to both sides with buttons, the first answer counts. See [Your phone follows a chat](docs/remote.md).

**alpha.51:** see before you say yes: an edit's approval shows the lines it removes and adds; in talk mode a builder that started before its reviewer still sends its work for review and waits for the PASS.

**alpha.50:** easier to use: MCP servers by name (`rak mcp add canva`), skills by name (`rak skills add pdf`), talk roles with a job (`--role builder`, `--role reviewer`), errors that say what to do next. See [Adding one](docs/mcp.md#adding-one).

**alpha.49:** sign in to MCP servers in your browser: `rak mcp login NAME` (and adding a server that asks for it) opens the browser, tokens are kept readable by you only and renewed by themselves, `rak mcp logout NAME` forgets one. Tried with Canva: 44 tools connected. See [Signing in](docs/mcp.md#signing-in).

**alpha.48:** sub-agents that do the work: helpers with `writes` edit and run commands in their own paths only; a summary line per helper; `--check-only` for a reviewer that can't edit; the agent knows when to split work. See [Writing helpers](docs/tools.md#writing-helpers).

**alpha.47:** agents that talk to each other: `rak --talk --name A` and `--name B` in two terminals, with `send_message` and `wait_message`; `rak talk log`, `who` and `say` to watch and join in; a message is never permission. See [Agents that talk to each other](docs/talk.md).

**alpha.46:** a chat says in one line when a newer rak is out, without slowing start-up (`RAK_UPDATE_CHECK=0` turns it off); switch a skill off without deleting it (`/skills off NAME`, or just say it); a binary 17% smaller.

**alpha.45:** the notes question from alpha.43 became a one-line tip, so the prompt is ready at once in a project with no notes.

**alpha.44:** `/skills` is a list to pick from (↑/↓, Enter, type to filter); the prompt then starts with the skill's command and you type only the request.

**alpha.43:** the first chat in a project offers to set up its notes; a chat continued with `rak -c` remembers what you allowed (`A`, `a`, `s`) for 24 hours, says so, and `RAK_ALLOW_HOURS` changes the length.

**alpha.42:** a key pressed early can no longer answer an approval question, and an answer rak doesn't recognise is asked about again where it used to count as a no. Update if you use an earlier release.

**alpha.41:** [tools of your own](README.md#make-your-own-tools): say "I need a tool that …" or type `/make-tool`; rak writes a small script, shows it, and asks before saving. Keys stay out of scripts (`/key NAME`), and `/tools remove NAME` deletes one.

**alpha.40:** add an MCP server from its page: `rak mcp add https://github.com/…` reads the JSON, shows what will run and asks; `rak mcp add` alone takes pasted JSON or three questions; `/mcp add` does it inside a chat.

**alpha.39:** a chat shows its prompt at once and connects MCP servers behind it: on a Mac mini M1 (24 GB) with one MCP server, the time until typed text appears went from 811 ms to about 8 ms.

**alpha.38:** a `--tools` list holds for helper agents too; the agent no longer sends you to `/add-dir` for folders it can never open, and uses `past_chats` for earlier chats; fixes to Sign in with ChatGPT and to adding skills from very large repositories.

**alpha.37:** every skill is a chat command: `/sdd-plan add a login page` asks the agent to load that skill and follow it for your request.

**alpha.36:** `rak skills add … -y` sums each skill up in a few lines, and a repository of skills costs GitHub two requests, not one more per skill.

**alpha.35:** add every skill in a GitHub repository (`rak skills add https://github.com/OWNER/REPO`), remove one from a chat (`/skills remove NAME`), and skill descriptions written over several lines are read whole.

**alpha.34:** a ChatGPT plan uses the prompt cache: on two real tasks the cached share went from 24% to 90% and from 1% to 84%.

**alpha.33:** Sign in with ChatGPT: `rak login chatgpt` and the `chatgpt` provider run requests on your ChatGPT plan, with no API key ([how it works](docs/providers.md#your-chatgpt-plan)). Also `/add-dir PATH` and `--add-dir PATH`, to let the agent work in one more folder.

**alpha.32:** saving a chat no longer opens every other saved chat (about ten times faster with large chats).

**alpha.31:** the `Thinking…` line, the `past_chats` tool, and answers that wrap at words.

**alpha.30:** a folder remembers its provider, model and effort.

**alpha.29:** add keys without opening the key file: `rak keys set NAME`, `/key`, and `/provider` asks for a missing key.

**alpha.28:** reasoning effort as a setting (`/effort`, `--effort`, `RAK_EFFORT`); chats start at medium.

**alpha.26 and alpha.27:** `rak update`, which only goes forward unless you name a release.
