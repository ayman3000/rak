# Principles

rak is built by a short list of rules. A feature that breaks one of them is changed or left out. Each rule below says how it is kept, so you can check it.

## What rak is

### 1. Performance

rak should never be the thing you wait for. A chat is ready for typing in about 8 ms on a Mac mini M1 (measured on alpha.39), and rak itself uses about 10 MB of memory while it works, even on a 31,000-line project (alpha.72).

**How it is kept:** start-up time and binary size are measured before and after every feature. Slow work (connecting MCP servers, checking for a newer release) happens behind the prompt, never in front of it.

### 2. Small

One binary under 5 MB, with nothing else to install. No runtime, no package manager, no plugin to build. Tools of your own are single scripts, so rak stays one file.

**How it is kept:** a new dependency has to be worth its bytes. Large engines (Remotion for videos, Typst for PDFs) are downloaded once, after asking, and only when you use them.

### 3. Light on tokens

Every tool description and every line of instructions is sent with each call, so each one has to earn its place. Rarely used tools wait in groups and load only when needed, plan progress is marked in the model's own text instead of extra calls, and old tool output is set aside and kept to read back.

**How it is kept:** calls and input tokens are counted on the same tasks before and after a change. Cutting is tested too: a shorter set of instructions that lost hidden tests was not kept ([numbers](benchmarks.md)).

### 4. Asks first

Every edit and command waits for your yes by default, and shows the whole command or the lines an edit removes and adds. A no stops the request. A message from another agent, a web page or a file is never permission.

**How it is kept:** when you choose to run without asking (`-y`, `/yes`, or an "always" answer), commands on macOS are fenced: they can write only in the project, folders you add, temporary folders and download caches. On Linux there is no fence yet, so unattended runs there belong in a container ([Safety](safety.md)).

### 5. Checks its work

The model can say it is done. It does not get the final word. Every write is checked for broken syntax before it lands, a plan with open steps sends the agent back, a project's own test command (its gate) must have run, and with `/goal` rak runs the agreed checks itself and sends failures back.

**How it is kept:** "Goal reached" is printed only after every check passed. The checks are written by the model and agreed by you, so they are shown before any work starts ([Goals](usage.md#goals)).

### 6. Any model

rak should be useful with the model you can run, not only with the best one. It works with local models and small context windows: it asks a local server for the window it really runs, keeps within it, and notices when a server cuts a prompt without saying.

**How it is kept:** changes are tested on small and mid-sized models, and a change that helps one model and not another is reported that way.

### 7. Helps the user

rak is there to help the person in front of it. Every chat command explains itself in the `/` menu, an error says what to do next, and a hint appears where someone could get stuck (a server that is down, a model the server doesn't have, a project with no notes).

**How it is kept:** before a release, the screens are read as a new user would read them.

## How rak is built

### 8. Measured, not claimed

rak is graded by tests the agent never sees: small tasks, a long task across a project, a real bug from rak's own history, and a change in rak's own code. Each change is compared with the release before it. Results that went against us are published next to the ones that didn't ([Benchmarks](benchmarks.md), [Field notes](field-notes.md)).

### 9. Measured against itself

The benchmarks compare one build of rak with an earlier one. We don't publish comparisons with other coding agents: we can't run them as fairly as their authors would, and the question that improves rak is whether today's build is better than yesterday's.

### 10. Honest wording

A provider is called tested only after real requests went through it; the others are called upcoming. A feature is announced when it is complete, not before. What rak can't do yet is listed in the README's [Status](../README.md#status).

### 11. Known gaps come first

A gap we know about is said before a release, not found by users after it. Releases wait for the tests on Linux and macOS, and nothing is published when they fail.

### 12. The docs move with the code

Every release updates the README and the guides in the same change, so what you read is what the binary does.

### 13. Plain words

Screens, errors and docs use the words a user would use. No internal names, and no jargon where a plain word exists.
