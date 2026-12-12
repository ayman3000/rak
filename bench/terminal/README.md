# Terminal-check benchmark

Does rak deliver interactive terminal programs that actually work, and at what token cost, with `run_terminal`
offered (`rak`) and without it (`rak-noterm`, the same binary with `--no-terminal-check`)?

Three tasks, each a small interactive program a person drives with keys:

| task | program | what makes it interactive |
|---|---|---|
| `7-curses-todo` | `todo_tui.py`, a curses todo list | full screen, arrow keys, a prompt on the bottom line, the terminal restored on quit |
| `8-quiz-menu` | `quiz.py`, a quiz answered with single keys | keys read without Enter |
| `9-file-browser` | `browse.py`, a curses file browser | full screen, arrows, Enter, Backspace, a file view |

Each task has five hidden checks, one per requirement (`test_r1_...` to `test_r5_...`), so a run's row says which
requirements were met. The checks drive the program in a real pseudo-terminal with `ptycheck.py` (stdlib only;
a copy sits in each `hidden/` so grading copies it in with the tests): keys in, and the screen a person would see
out — a small screen model applies cursor moves, erasing, scrolling and the alternate screen, so a check reads the
screen, not the raw bytes. Keys are sent as a terminal sends them: arrows as `ESC O A..D` once the program asks for
application cursor keys (curses' keypad mode does), `ESC [ A..D` otherwise; Backspace as DEL (0x7f). Waits are
generous (read until the program is quiet, up to seconds), so the checks are strict about behaviour, not timing.
The quiz checks use their own questions and the browser checks build their own folder tree, so a program has to
read what is there.

The agents run with `TERM=dumb` (as in every benchmark run): a curses program run through a pipe then fails with
"Error opening terminal", which is when rak's run_shell note about terminals fires.

## Checking the tasks

    python3 bench/terminal/validate.py

For each task: `start/` + `solution/` must pass every hidden check 3 times in a row, and `start/` alone must fail.

## Running

    cargo build --release
    python3 bench/against_pi.py --model kimi-k2.6:cloud --window 262144 --label terminal-kimi \
        --agents rak,rak-noterm --tasks-dir bench/terminal --attempts 3
    # nothing else changed: the normal small tasks with the check on
    python3 bench/against_pi.py --model kimi-k2.6:cloud --window 262144 --label terminal-normal-kimi --agents rak

`against_pi.py` alternates the agents' order per task and attempt. Results go to
`bench/results/against-pi-<label>-<time>/` (`results.jsonl`, one row per run, plus each run's output and rak's
`--log`).

## Reading a row

- `passed`/`total`: hidden checks passed. Totals over runs are written as totals: `passed of total x runs`.
- `requirements`: per requirement `[passed, total]`; "requirements met" counts the ones fully passed.
- `calls`, `input` (cached included), `cached`, `output`, `seconds`: cost.
- `terminal_calls`: `run_terminal` calls in the run's log (always 0 for `rak-noterm`).
- `claimed_unchecked`: the final answer matches `\b(ran|run|tested|verified|works)\b` (any case), the run made no
  `run_terminal` call, and not every hidden check passed. A rough signal, not a verdict: "Run it with: ..." matches
  too, and a run may have checked its program another way (its own pty script, say). Read the log before
  concluding anything from it.

The working program comes first, tokens second: compare hidden checks passed (per run and in total) before
comparing tokens. Results are evidence about one model on three small tasks, not a general claim.

## Results

Not run yet: a bug in `run_terminal` was found while building the tasks (below), and the measurement waits for it.

**`run_terminal`'s arrow keys don't reach curses programs.** `<up>`/`<down>`/`<left>`/`<right>` are always sent as
`ESC [ A..D`. A curses program in keypad mode (every `curses.wrapper` program) has switched the terminal to
application cursor keys (`ESC [ ? 1 h`), and with `TERM=xterm-256color` ncurses then knows only `ESC O A..D`
(terminfo `kcud1=\EOB`): `ESC [ B` reaches the program as three keys, 27, 91, 66, not `KEY_DOWN`. Checked on this
Mac with a three-line curses program: `ESC [ B` gave `[27, 91]` for the first two `getch()` calls, `ESC O B` gave
`[258]` (`KEY_DOWN`). Through rak itself (log in `bench/results/terminal-arrow-bug-20261212/`): run_terminal on
the reference `todo_tui.py` (which passes every hidden check) with keys `a one <enter> a two <enter> <up> x q`
left the marker on "two" and toggled it, where `<up>` should have moved it to "one". So in the `rak` arm a model checking `todo_tui.py` or `browse.py` with `<down>` would see
the marker not move and may "fix" a working program. A terminal sends `ESC O` while the program has asked for
application cursor keys, `ESC [` otherwise; `ptycheck.py` does the same.
