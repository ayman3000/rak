# Project notes and skills

How rak remembers a project between sessions, and how it learns know-how it can load when a task needs it. Back to the [README](../README.md).

**Contents:** [Your profile: `user.md`](#your-profile-usermd) · [Project notes: the `rak/` folder](#project-notes-the-rak-folder) · [Skills](#skills)

## Your profile: `user.md`

A few lines about you, so rak's answers fit you: your name, what you work on, how much experience you have, how you like answers, and the language to answer in.

- **Asked once, only with your yes.** The first chat asks *"Tell rak about yourself, so answers fit you? 5 short questions. [y/N]"*. Press Enter to skip any question; you see the result and save it with a yes. Say no and rak never asks again. It doesn't ask with a request already given, in talk mode, with `--remote`, or when input isn't a terminal.
- **Kept in `~/.config/rak/user.md`,** readable by you only. It's plain Markdown, one `- Label: answer` line each, so you can edit it by hand.
- **Used in every chat and run,** in every project. It is sent to your model with each request, like your project notes, and kept under 1,500 characters. A profile saved during a chat is used from the next request.
- **The agent never writes it.** Notes the agent keeps go to `memory.md` with `remember`; your profile is yours.

| Command | What it does |
|---|---|
| `/me` | Show your profile |
| `/me edit` | Ask the five questions again |
| `/me forget` | Delete it (rak won't ask again) |

## Project notes: the `rak/` folder

rak keeps a project's notes in a visible `rak/` folder inside it: plain Markdown to read, edit and commit. (The hidden `.rak/` folder is a different thing: it holds rak's own files for the project, such as your tools, skills, routines and MCP settings.)

| File | What it holds |
|---|---|
| `rak/project.md` | What the project is, who it is for, the stack, how to build and test. |
| `rak/roadmap.md` | `## Done`, `## In progress`, `## Next`, `## Known issues`. |
| `rak/journal.md` | One dated line per request that changed something: `- 2026-11-13 20:51 [fix] — asked → what changed`. Past 30 lines the oldest move to `journal-archive.md`. |
| `rak/rules.md` | Your instructions for this project (read along with `AGENTS.md` and `CLAUDE.md`), with an optional `## Gate`. |
| `rak/memory.md` | Notes kept with `remember`. |
| `rak/where.md` | Where things are: `- src/auth.rs: login and token refresh (fn refresh)`. After a request that had to search, rak adds up to 3 lines; it keeps only paths that exist in the project, leaves out line numbers, and keeps at most 40 lines. A path that is gone is marked in the prompt. Edit it freely. |

How it works:

- **A reminder at first.** In a project with no notes, rak says so in one line above the prompt for the first three chats there.
- **Start with `/init`.** The agent looks at the project (map, README, build and test files, git log) and writes `project.md` and `roadmap.md`, each write approved. Run it again later to bring them up to date. rak never creates the folder on its own.
- **Loaded, not read.** Every session starts with the rules, `project.md` and the roadmap's open sections in its instructions, so it starts oriented instead of spending its first steps reading.
- **Kept current.** After a request that changed a file or ran a command, one small model call writes the journal line and moves or adds roadmap cards. rak applies those edits itself: a card it can't find is skipped and said so, and nothing is ever deleted. A plain question costs nothing extra.
- **The gate.** A `## Gate` section in `rak/rules.md` (or `AGENTS.md`) with a fenced command:

  ````markdown
  ## Gate
  ```
  cargo test && cargo clippy -- -D warnings
  ```
  ````

  A request that edited files isn't done until that command has run after the last edit. If the agent says "done" without running it, rak sends it back (twice at most).

`--no-notes` turns the after-request update off; read-only mode never writes. Notes kept with `remember` for all projects live in `~/.config/rak/memory.md`; `--no-memory` leaves both memory files out.

## Skills

A skill is know-how in Markdown: how to build an iOS app from the terminal, how this team deploys, how a library is meant to be used. The prompt lists each skill as one line, and the agent loads the full instructions with `use_skill` when a task matches.

- **Where:** `.rak/skills/` in the project, then `~/.config/rak/skills/`; a project's skill wins over one with the same name.
- **Two formats:** `NAME.md` as in SwiftAgentKit and sak (`# Name`, `Description:`, then the instructions), or a folder with a `SKILL.md` as in Claude's Agent Skills. Files a skill ships go beside it.
- **Built in:** `iOS app` (macOS only: builds an app with `swiftc` and runs it in the Simulator) and `Write a skill`. A skill of yours with the same name replaces a built-in one; `--no-skills` leaves all out.
- **The agent writes skills too.** Ask for one and it interviews you, shows the draft and saves it with `save_skill` once you agree. After you correct it, it may keep the lesson as a skill. Every save asks first and shows the whole skill.

**Adding skills from elsewhere:**

```bash
rak skills add pdf                                         # one of Anthropic's skills, by name
rak skills add https://github.com/anthropics/skills/tree/main/skills/pdf
rak skills add https://github.com/anthropics/skills        # every skill in a repository, one at a time
rak skills add ./deploy.md --project
rak skills                    # list them
rak skills remove pdf
```

**Pick one from a list.** `/skills` in a chat shows your skills; choose with ↑/↓ and Enter, or type a few letters to narrow the list. The prompt then starts with that skill's command, and you type what you want done (or press Enter to run it as it is). `/skills list` prints them with where each is kept.

**Switch one off.** A skill you don't want used, but don't want to delete: `/skills off NAME` in a chat (and `/skills on NAME` to bring it back), or press Tab on it in the `/skills` list, or say it in words ("turn off the sdd-yolo skill"; the agent asks before it does). An off skill keeps its file. The agent no longer sees it in its list, cannot load it, and it has no chat command, in this chat and every later one. `/skills list` and `rak skills` show the ones that are off. Built-in skills can be switched off too. The names are kept in `~/.config/rak/skills-off`.

**Each skill is a command.** In a chat, `/sdd-plan` (the skill's name, with dashes for spaces) asks the agent to load that skill and follow it; what you type after it is the request. The agent still loads a skill by itself when a task matches its description; the command is for when you want one for sure, or for step-by-step sets where you choose the step. A skill named like one of rak's own commands gets no command and is loaded by asking for it.

In a chat, `/skills add URL` and `/skills remove NAME` do the same. `/skills remove` asks before deleting, and finds the skill whether it is this project's or yours; a skill built into rak can't be removed.

`rak skills add` takes a web address (a GitHub file or skill folder, with the files it ships), a file, or a name alone: `pdf`, `docx`, `xlsx`, `frontend-design` and the others in [Anthropic's skills](https://github.com/anthropics/skills) need no address. A GitHub repository's own page, or a folder holding several skill folders, stands for every skill in it: rak lists them, then shows and asks about each in turn. Before saving it shows the skill and points out lines worth reading first: commands piped into a shell, deletions, `~/.ssh`, `.env`, text telling the agent to ignore you. That list is a hint, not a verdict: read the skill.
