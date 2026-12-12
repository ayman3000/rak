# Checking interactive programs in a real terminal

Date: 2026-12-12. Status: built on branch terminal-check; run_terminal opt-in after measurement.

**Outcome (2026-12-12):** measured on kimi (bench/terminal/README.md): 89 of 90 hidden checks with the check, 86 of 90
without (the difference comes from two runs: rak-noterm todo #1 at 1/5 and rak browser #3 at 4/5), at 1.6x the
median input in the first comparison and 2.4x in the second. By the rule in "How it's checked", `run_terminal` is
**opt-in**: `--terminal-check` or `RAK_TERMINAL_CHECK=1` (section 5 below describes the original on-by-default
design). run_shell's note (section 4) stays for everyone, with the "say it wasn't checked" wording when the tool is off.

## The problem

rak checks its work before it answers: it builds, runs the tests, runs the program. For an interactive
terminal program (a full-screen monitor, a menu, a game, anything that reads keys) the only way it has is
`run_shell`, which gives the command no terminal: stdin is `/dev/null` (src/tools/shell.rs), so the model pipes
input in (`echo q | python monitor.py`). That checks almost nothing:

- curses and similar libraries fail or fall back without a terminal, so the screen is never drawn;
- arrow keys, resizing and a clean exit on `q` are never tried;
- a program that exits at once on piped input looks like one that "ran fine".

The prompt already says "say you ran, tested or verified something only if a command you ran did it ... Say
plainly what you could not check". The gap is that a piped run *looks* like a check, so the model counts it.

## The goal

When rak builds or changes an interactive terminal program, it runs it in a real pseudo-terminal, sends keys,
reads the screen and checks the program quits; or, when it can't, it says the program wasn't checked in a
terminal. Everything else works as today.

## The design

### 1. A tool: `run_terminal` (Unix)

Runs a command in a pseudo-terminal of a fixed size, sends a script of keys, and returns the screen.

Arguments:

- `command`: the shell command, run like `run_shell`'s (same folder, same environment, its own process group).
- `keys`: a list of steps, run in order. A step is text to type, a named key (`<enter>`, `<esc>`, `<tab>`,
  `<up>`, `<down>`, `<left>`, `<right>`, `<backspace>`, `<ctrl-c>`, `<ctrl-d>`, and `<ctrl-x>` for any letter),
  `<wait 500>` (milliseconds, at most 5,000), or `<screen>` (keep a snapshot of the screen at that point).
- `rows`, `cols`: default 24 × 80.
- `timeout_seconds`: default 10, at most 60.

What it returns:

- the final screen as plain text (trailing blanks trimmed, empty lines at the end dropped), and any `<screen>`
  snapshots, labelled;
- how it ended: exited with a code, or still running when the keys ran out (then killed, with the whole
  process group), or killed at the timeout;
- capped like every tool result (`result_cap`); in a small window, the small cap.

How:

- **The terminal:** `libc::openpty`, then a child with `setsid`, the pty as its controlling terminal
  (`TIOCSCTTY`) and as stdin, stdout and stderr, `TIOCSWINSZ` for the size, `TERM=xterm-256color`. libc is
  already a dependency; no new crate.
- **The screen:** a small built-in terminal emulator, enough for what full-screen programs print: printable
  text and UTF-8, CR, LF, backspace, tab, cursor movement and positioning (CSI A B C D E F G H d f), erase in
  display and line (J, K), insert/delete lines (L, M) and a scroll region (r), the alternate screen (1049, 47),
  save/restore cursor. Colours and other attributes (SGR) and OSC sequences are read and ignored. Anything it
  doesn't know is skipped, never an error. A curses program redraws only what changed, so a plain transcript
  of the output would be unreadable; the emulator turns it into what a person sees.
- **Timing:** after each step it waits until output has been quiet for 150 ms (at most 2 s) before the next
  step, so keys don't arrive before the program is ready.
- **Approval and modes:** the same rules as `run_shell` (asks when `run_shell` would; not offered in
  `--read-only`). Not offered on Windows.

### 2. Cost: offered only when it's needed

Most tasks never touch an interactive program, so the tool's definition isn't sent with every request. It is a tool group,
`terminal`, through the existing deferred groups (src/agent.rs `defer`): one line in the prompt ("terminal: run
an interactive program in a real terminal, send keys, read the screen"), and its definition is sent only after
the model loads it. A model that calls `run_terminal` directly without loading it still gets it run (that
already works for any deferred tool). In a small window it joins the groups small-window mode already hides.

### 3. Two prompt lines

- Added to the checking rules: "An interactive terminal program (full-screen, or reading keys) is checked only
  in a real terminal: use run_terminal (load the terminal group). Piping input into it checks neither the screen
  nor the keys."
- The existing line "Say plainly what you could not check, and why" stays as it is.

### 4. A note when a piped run hits a program that needs a terminal

When a `run_shell` result shows that the program wanted a terminal, rak adds one line to that result: "This
program needs a terminal, so this run didn't check it. Use run_terminal, or say it wasn't checked." The signs,
matched in the output only (high precision, as for the other checks): `not a tty`, `Inappropriate ioctl for
device`, `_curses.error`, `setupterm`, `Error opening terminal`, `termios.error`, `stdin is not a terminal`,
`Input is not a terminal`. Only the first time per conversation, so it can't repeat.

### 5. On by default, with a switch

- **Setting:** `RAK_TERMINAL_CHECK` in `~/.config/rak/.env`, an On/Off setting in `/settings` (on unless
  set to `0`).
- **Flag:** `--no-terminal-check` for one run.
- **When it's off:** the `terminal` group and its prompt line aren't there; the note in (4) says "This program
  needs a terminal, so this run didn't check it; say it wasn't checked." The honesty rule stays. Nobody can
  turn off being told what wasn't checked.

## Not in this change

- GUI and web programs (no window, no browser).
- Windows (no pty in this form).
- Recording a session or comparing screens over time; colours.
- Detecting "interactive" from the code the model wrote: the model decides, the note in (4) catches the miss.

## Side effects, and how each is handled

- **Fixed cost:** the group line and the checking line, plus `load_tools`'s definition when no other group (an MCP
  server) already brings it: measured on the first request with no MCP server: 910 characters (378 of prompt,
  532 of tool definitions: `load_tools` is the one tool sent that wasn't), about 300 tokens per request at 3 characters per
  token, and less after the prompt cache. With an MCP server configured `load_tools` is sent anyway, so the cost is the
  two lines alone (378 characters, about 125 tokens).
- **Normal behaviour:** tasks without interactive programs: the same tools sent, the two lines added; the
  small-task benchmark checks the results don't change.
- **A program that never exits:** the keys run out or the timeout hits; the whole process group is killed and
  the result says so.
- **A program that prints a lot:** the screen is at most rows × cols; snapshots and the final screen share the
  result cap.
- **Merging with small-window mode:** that branch's normal-window prompt test pins the prompt; whichever merges
  second updates the pinned hash on purpose, in its own commit.

## How it's checked

Unit tests:

- **The emulator,** from recorded byte fixtures: text and wrapping, CR/LF, cursor moves and positioning,
  erase in line/display, the alternate screen in and out, a scroll region, SGR ignored, an unknown sequence
  skipped, UTF-8.
- **Key steps:** each named key to its bytes; `<wait n>` capped; `<screen>` snapshots kept in order.
- **The pty, end to end** with a small test program (a test binary in the crate, so no Python is needed): it
  draws a menu, moves the selection on `<down>`, quits on `q` → the final screen shows the selection and the
  result says it exited 0; one that ignores keys → killed when the keys run out, with the screen; one that
  hangs → killed at the timeout; the child gets a controlling terminal (it reports `isatty`) and the size given.
- **The note in (4):** each sign adds the line once per conversation; ordinary output never does.
- **The switch:** on → the group and line present; `RAK_TERMINAL_CHECK=0` or `--no-terminal-check` → absent,
  the note's "off" wording; `--read-only` → not offered.

Measured, **working program first, tokens second**:

1. **Interactive tasks:** three small tasks (a curses todo list, a menu-driven quiz, a key-driven file
   browser), each with a hidden check that drives the delivered program in a pty. On kimi-k2.6:cloud, 3 runs
   each with the check on and off: does the program work (hidden check), did rak's answer claim more than it
   checked, tokens, calls, time.
2. **Normal tasks:** the small tasks once with the check on, to confirm the results match today's and to
   measure the fixed cost.
3. **The default stays on** if the interactive tasks work at least as often with it on. If it costs more and
   fixes nothing measured, it becomes opt-in and the README says nothing about it.

## Docs

- README "What's new" and the tools list: one line, once the measurement supports it.
- docs/tools.md: `run_terminal`, its keys, the switch.
