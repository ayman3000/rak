# Workflows

A workflow is a routine in one Markdown file: a name, a few header lines and
numbered steps in plain words. rak reads the same files Naseem writes, so one
file runs in either.

The easiest way to make one is to ask in a chat: "every morning at 8, check the
reports folder and tell me on my Mac if anything is missing". rak asks only
what it can't guess, shows a summary, and saves the file (and its schedule)
when you approve.

```
rak workflow "Morning check.md"
```

## A workflow file

```markdown
# Morning check
Summary: Looks at the reports folder each morning.
Model: glm-5
Folder: ~/reports
Send to: Mac
Quiet: yes

1. **Read the reports** — list every new report and its date. → report_list
2. **Check them** — compare report_list with last week (model: kimi-k2.6) → findings
3. Repeat until every finding has a note (at most 3 rounds, 1 hours):
   a. Write a note for each finding without one.
   b. Check the notes (model: gpt-6.3-astra)
4. Send the summary to the team (ask me first)
```

- **`# Name`**: the first line.
- **Header lines**, before the steps:
  - **`Model:`** is the model for every step that names none.
  - **`Folder:`** is where the steps work; the first one becomes the project folder, and others can be reached too.
  - **`Summary:`** is one line on what the workflow does.
  - **`Send to:`** takes `Mac` (a notification) and/or `Telegram` (your paired bot, see [remote.md](remote.md)). It sends the result, or why the run stopped.
  - **`Quiet: yes`** means you hear only when something needs your attention. The last step ends with `ALL CLEAR` or `ATTENTION`, and only `ATTENTION` is sent.
  - **`New files in:`** gives each run the files added to a folder since the last finished run. With nothing new, the workflow doesn't run.
  - **`When:`** is when `--schedule` starts it (see [On a schedule](#on-a-schedule)).
  - Arabic headers work too: `متى`, `النموذج`, `المجلد`, `أرسل إلى`, `بهدوء`, `الوصف`.
- **Steps:** `1.` or `1)` at the start of a line. Indented lines under a step belong to it.
  - **`(model: NAME)`** runs that step on another model.
  - **`→ name`** (or `->`) names the step's result. A later step that mentions that name gets the result in its message. A name with a space in it is not a result, the same as in Naseem.
  - **`(ask me first)`**: rak first asks the model for a draft only, shows it, and waits:
    - `y` approves it;
    - `e` opens it in `$EDITOR` to change before approving;
    - `n` asks what should change, and the model makes a new draft (three at most);
    - `s` stops the run.

    With nobody at the terminal, the run stops before that step and waits for you.
- **Loops:** `Repeat until <finish line> (at most N rounds, H hours):` with `a.`, `b.` steps indented under it. After each round, the model checks the finish line by looking at the files, and the loop ends at `DONE`. It also stops at its round or hour limit.
  - A `$` limit, which Naseem uses, is read but not counted: rak counts no money.

## Running one

| Command | What it does |
|---|---|
| `rak workflow FILE` | runs every step |
| `rak workflow FILE --check` | checks the file and finds each model; runs nothing |
| `rak workflow FILE --dry-run` | also prints the message each step would get |
| `rak workflow FILE --continue` | goes on from the step where the last run stopped, with its results |
| `rak workflow FILE --step 4` | runs step 4 alone, to try it; no run is recorded |
| `rak workflow FILE --schedule` | starts it by itself at its When: time; run again after changing When: |
| `rak workflow FILE --unschedule` | takes that schedule away |
| `rak workflow list` | the workflows in this project and for every project, and their schedules |
| `--use MODEL=PROVIDER` | says which provider runs a model, when rak can't tell |

Every step runs in one conversation, as in Naseem, so a step can build on what an earlier one did as well as on the named results.

Other rak options apply to every step, for example `-y`, `--max-turns`, `--time-limit`, `--log FILE`, `-q`, `--no-mcp` and `--tools`.

Without `-y`, a step asks before each change, as a one-off run does. A run nobody watches therefore needs `-y`, or a step that wants to change something stops the run. `--continue` then picks it up.

### Which provider runs a model

Before anything runs, rak finds a provider for every model the file names, in this order:

1. `--use MODEL=PROVIDER`;
2. a provider whose model you last picked is that one;
3. the providers you have set up, asked for their models: your default provider first, then your ChatGPT plan (when you're signed in), then the providers with keys.

A name without its tag finds the tagged model, so `deepseek-v4.1-flash` finds `deepseek-v4.1-flash:cloud`.

If a model can't be found, the file has a mistake, or a folder is missing, rak says which line and runs nothing.

### On a schedule

`rak workflow FILE --schedule` reads the When: line and has the computer start the workflow by itself: a launchd job on macOS (`~/Library/LaunchAgents/com.rak.workflow.*.plist`, and it runs after a restart too), crontab lines on Linux.

| When: | Starts |
|---|---|
| `every day 08:00` (or `every day 08:00 and 18:00`) | every day at each time |
| `weekdays 07:30` | Monday to Friday |
| `every Monday 09:00` | once a week |
| `every hour` | every hour, on the hour |
| `on launch` | when you log in |
| `when a file appears in ~/Inbox` | when the folder changes (macOS); the run works on the new files there |

- **Times:** they are in the computer's own time. A time zone named in the line, such as `Africa/Cairo`, must be that time zone; otherwise rak says so and schedules nothing.
- **Approvals:** a scheduled run approves its steps' changes itself (`-y`). Steps marked `(ask me first)` still wait for you: the run stops there and tells your Mac, and `rak workflow FILE --continue` in a terminal shows the draft.
- **When a run stops:** a scheduled run that stops says so with a Mac notification, even without `Send to: Mac`.
- **Output:** each run's output goes to `~/.config/rak/workflow-runs/<id>.log`.

## Workflows from a chat

In a chat, rak has a `workflow` tool:

- **Making one:** it reads how a workflow is written and which models are set up here, asks only about real gaps, and shows a summary.
- **Saving it:** it saves the file when you say yes. A file that names a When: time is scheduled too.
- **Where files go:** a project's workflows go in `.rak/workflows/`, or in `naseem/workflows/` when the project already has that folder, so Naseem sees them. A workflow for every project goes in `~/.config/rak/workflows/`.
- **The rest:** it can also list workflows, change one (the file is rewritten), schedule or unschedule one, and remove one (its schedule is taken away and the file goes to the Trash).

Saving, scheduling and removing each ask your approval first, like any change. A run with `-y` has no such tool, so a workflow can't make or remove workflows.

## The record of runs

Each run is kept in `~/.config/rak/workflow-runs/`, the newest 50 per file. A run records its steps, their models, their times and tokens, the named results, and where it stopped. `--continue` reads it from there.

rak exits with 0 when the run finished, and 1 when it stopped or is waiting for your OK.
