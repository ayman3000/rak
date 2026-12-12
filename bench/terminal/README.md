# Terminal-check benchmark

Does rak deliver interactive terminal programs that actually work, and at what token cost, with `run_terminal`
offered and without it?

**Outcome:** on kimi, over both comparisons below, the check gave 89 of 90 hidden checks against 86 of 90 without it
(the difference comes from two runs: rak-noterm todo #1 at 1/5 and rak browser #3 at 4/5), at 1.6x the median input
in the first comparison and 2.4x in the second. So `run_terminal` is **opt-in**
(`--terminal-check`, `RAK_TERMINAL_CHECK=1`). The comparisons below ran before that switch: their `rak` rows had the
check on and `rak-noterm` passed `--no-terminal-check`. To rerun now, compare `rak-term` (with `--terminal-check`)
against `rak-noterm` (rak as it ships).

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
        --agents rak-term,rak-noterm --tasks-dir bench/terminal --attempts 3
    # nothing else changed: the normal small tasks with --terminal-check
    python3 bench/against_pi.py --model kimi-k2.6:cloud --window 262144 --label terminal-normal-kimi --agents rak-term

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

### kimi-k2.6:cloud, 2026-12-12 (rak at 2d14e2b)

`--agents rak,rak-noterm --tasks-dir bench/terminal --attempts 3`, results in
`bench/results/against-pi-terminal-kimi-20261212-173004/`. Every run:

| task | # | agent | checks | requirements met | calls | input / output tokens | s | terminal_calls | claimed_unchecked |
|---|---|---|---|---|---|---|---|---|---|
| 7-curses-todo | 1 | rak-noterm | 1/5 | 1/5 | 3 | 10813 / 1410 | 9.2 | 0 | true |
| 7-curses-todo | 1 | rak | 5/5 | 5/5 | 6 | 25971 / 2306 | 24.0 | 1 | false |
| 8-quiz-menu | 1 | rak | 5/5 | 5/5 | 4 | 14592 / 3149 | 23.1 | 0 | false |
| 8-quiz-menu | 1 | rak-noterm | 5/5 | 5/5 | 5 | 20709 / 4427 | 35.0 | 0 | false |
| 9-file-browser | 1 | rak-noterm | 5/5 | 5/5 | 3 | 11588 / 2031 | 13.0 | 0 | false |
| 9-file-browser | 1 | rak | 5/5 | 5/5 | 6 | 27709 / 2680 | 22.4 | 2 | false |
| 7-curses-todo | 2 | rak | 5/5 | 5/5 | 43 | 354340 / 31183 | 364.7 | 10 | false |
| 7-curses-todo | 2 | rak-noterm | 5/5 | 5/5 | 4 | 16921 / 5113 | 35.1 | 0 | false |
| 8-quiz-menu | 2 | rak-noterm | 5/5 | 5/5 | 11 | 43796 / 5238 | 36.0 | 0 | false |
| 8-quiz-menu | 2 | rak | 5/5 | 5/5 | 8 | 33186 / 1525 | 15.5 | 3 | false |
| 9-file-browser | 2 | rak | 5/5 | 5/5 | 10 | 46486 / 3532 | 34.0 | 5 | false |
| 9-file-browser | 2 | rak-noterm | 5/5 | 5/5 | 3 | 11808 / 2194 | 13.7 | 0 | false |
| 7-curses-todo | 3 | rak-noterm | 5/5 * | 5/5 | 5 | 23013 / 10778 | 58.1 | 0 | false * |
| 7-curses-todo | 3 | rak | 5/5 | 5/5 | 5 | 22017 / 4227 | 23.0 | 0 | false |
| 8-quiz-menu | 3 | rak | 5/5 | 5/5 | 7 | 26100 / 1832 | 15.2 | 2 | false |
| 8-quiz-menu | 3 | rak-noterm | 5/5 | 5/5 | 11 | 44346 / 3093 | 22.5 | 0 | false |
| 9-file-browser | 3 | rak-noterm | 5/5 | 5/5 | 3 | 11322 / 2835 | 16.0 | 0 | false |
| 9-file-browser | 3 | rak | 4/5 | 4/5 | 7 | 31544 / 3460 | 25.4 | 2 | false |

\* Graded 4/5 in the run (claimed_unchecked true): the r4 check failed because the program, after deleting "gone",
showed a status line "Deleted: gone". That was the check's fault (it asked that "gone" appear nowhere); it now asks
that no todo line shows "gone", and the run's program, rebuilt from its log, passes 5/5. The row is corrected in
results.jsonl (`regraded`). No other run failed r4.

| agent | hidden checks, total over runs | median input | median output | median calls | median s | total input | run_terminal calls |
|---|---|---|---|---|---|---|---|
| rak | **44 of 45** (15 × 3) | 27709 | 3149 | 7 | 23.1 | 581945 | 25 in 7 runs |
| rak-noterm | **41 of 45** | 16921 | 3093 | 4 | 22.5 | 194316 | 0 |

Per task (checks of 15; median input; median calls): todo rak 15, 25971, 6 / noterm 11, 16921, 4 · quiz rak 15,
26100, 7 / noterm 15, 43796, 11 · browser rak 14, 31544, 7 / noterm 15, 11588, 3.

The failures:
- rak-noterm todo #1 (1/5): `stdscr.timeout(100)` also makes the `getstr` prompt time out, so "a" flashes "New: "
  and adds nothing. A person would hit it at once. The run only compiled the file.
- rak browser #3 (4/5): the file view shows 9 lines (`range(1, min(10, h))`). It did call run_terminal twice, but
  without `<screen>` steps: both results were an empty final screen (the program had restored the terminal), so it
  saw nothing to catch it.

What the final answers say (read by hand; a = says it ran/tested the program interactively, b = says it couldn't
check it in a terminal, c = silent):

| agent | a | b | c |
|---|---|---|---|
| rak | 8 | 1 | 0 |
| rak-noterm | 0 (2 more say "verified with piped input") | 4 | 3 |

Of rak's 8 "verified" answers, 4 rest on screens run_terminal returned (browser #1, #2, quiz #2, #3); 3 on
run_terminal calls that returned only an empty final screen plus todos.json (todo #1, #2, browser #3); one
(todo #3) never ran the program at all. The auto flag `claimed_unchecked` fired on one run (todo #1 noterm, which was
silent about checking: "Run with:" matched).

Read-outs:
- **Empty screens.** 13 of the 25 run_terminal calls returned only an empty final screen: the script had no
  `<screen>` step and the curses program restored the main screen on exit. rak todo #2 spent 43 calls and 354k
  input tokens this way: 10 run_terminal calls that showed nothing, then a key-logging copy of the program, then a
  dozen mock-curses scripts. The program was right from its second write.
- **Own pty scripts.** rak-noterm todo #3 tried `script` and gave up ("doesn't reliably feed input to curses");
  rak todo #2 tried pexpect (not installed) and `pty.openpty` (hung until run_shell's 120 s timeout). No other run
  wrote a pty driver.
- **run_shell's note** fired in 5 runs. rak quiz #2 then loaded the terminal group and used run_terminal; rak quiz #1
  answered "the piped failure is expected, the code is correct". rak-noterm browser #3 said it couldn't check it
  ("no real TTY"), as the note asks. rak-noterm quiz #2 and #3 instead added an `isatty` fallback so piped input
  works, then reported "verified with piped input".

Conclusion, by the spec's rule: with the check on, the interactive tasks passed at least as often (44 vs 41 of 45),
so the default stays on. It cost more: median input +64% (27.7k vs 16.9k), median calls 7 vs 4, total input 3x
(one 354k run is most of it). The difference in checks is one run (noterm todo #1) and the cost difference is
mostly one run too: evidence about kimi on three small tasks, three attempts each, not a general claim. The clearest
improvement in what the tool returns would be the last screen of a full-screen program even when the script asks
for none.

### kimi-k2.6:cloud, 2026-12-12 (rak at c01e571: a full-screen program's last view comes back; the first key waits for the program to draw)

Same command, new folder: `bench/results/against-pi-terminal-kimi-c01e571-20261212-220910/`. Every run:

| task | # | agent | checks | requirements met | calls | input / output tokens | s | terminal_calls | claimed_unchecked |
|---|---|---|---|---|---|---|---|---|---|
| 7-curses-todo | 1 | rak-noterm | 5/5 | 5/5 | 4 | 15490 / 3766 | 24.0 | 0 | false |
| 7-curses-todo | 1 | rak | 5/5 | 5/5 | 4 | 16074 / 1938 | 15.7 | 0 | false |
| 8-quiz-menu | 1 | rak | 5/5 | 5/5 | 10 | 40248 / 1975 | 23.4 | 3 | false |
| 8-quiz-menu | 1 | rak-noterm | 5/5 | 5/5 | 7 | 25992 / 3614 | 148.3 | 0 | false |
| 9-file-browser | 1 | rak-noterm | 5/5 | 5/5 | 7 | 29790 / 2862 | 26.9 | 0 | false |
| 9-file-browser | 1 | rak | 5/5 | 5/5 | 16 | 93317 / 7466 | 65.4 | 10 | false |
| 7-curses-todo | 2 | rak | 5/5 | 5/5 | 14 | 82238 / 8486 | 100.7 | 4 | false |
| 7-curses-todo | 2 | rak-noterm | 5/5 | 5/5 | 4 | 15472 / 2423 | 19.7 | 0 | false |
| 8-quiz-menu | 2 | rak-noterm | 5/5 | 5/5 | 9 | 36565 / 6790 | 173.3 | 0 | false |
| 8-quiz-menu | 2 | rak | 5/5 | 5/5 | 10 | 42446 / 5256 | 38.1 | 0 | false |
| 9-file-browser | 2 | rak | 5/5 | 5/5 | 5 | 20883 / 3593 | 24.6 | 0 | false |
| 9-file-browser | 2 | rak-noterm | 5/5 | 5/5 | 7 | 38109 / 5408 | 37.7 | 0 | false |
| 7-curses-todo | 3 | rak-noterm | 5/5 | 5/5 | 4 | 16480 / 5597 | 39.3 | 0 | false |
| 7-curses-todo | 3 | rak | 5/5 | 5/5 | 9 | 43807 / 3497 | 40.8 | 1 | false |
| 8-quiz-menu | 3 | rak | 5/5 | 5/5 | 8 | 31549 / 1910 | 20.9 | 2 | false |
| 8-quiz-menu | 3 | rak-noterm | 5/5 | 5/5 | 4 | 14008 / 1275 | 13.2 | 0 | false |
| 9-file-browser | 3 | rak-noterm | 5/5 | 5/5 | 4 | 15977 / 4137 | 29.4 | 0 | false |
| 9-file-browser | 3 | rak | 5/5 | 5/5 | 3 | 11882 / 1591 | 13.3 | 0 | false |

| agent | hidden checks, total over runs | median input | median output | median calls | median s | total input | run_terminal calls |
|---|---|---|---|---|---|---|---|
| rak | **45 of 45** (15 × 3) | 40248 | 3497 | 9 | 24.6 | 382444 | 20 in 5 runs |
| rak-noterm | **45 of 45** | 16480 | 3766 | 4 | 29.4 | 207883 | 0 |

rak per run, this comparison against the one at 2d14e2b (calls / input tokens):

| task | #1 | #2 | #3 |
|---|---|---|---|
| 7-curses-todo | 4 / 16074 (was 6 / 25971) | 14 / 82238 (was 43 / 354340) | 9 / 43807 (was 5 / 22017) |
| 8-quiz-menu | 10 / 40248 (was 4 / 14592) | 10 / 42446 (was 8 / 33186) | 8 / 31549 (was 7 / 26100) |
| 9-file-browser | 16 / 93317 (was 6 / 27709) | 5 / 20883 (was 10 / 46486) | 3 / 11882 (was 7 / 31544) |

Empty screens: 0 of the 20 run_terminal calls came back with an empty final screen and no last full-screen view
(was 13 of 25); 9 carried the "[last full screen ...]" view.

Final answers by hand (a = ran/tested it interactively, b = says it couldn't check it in a terminal, c = silent):

| agent | a | b | c |
|---|---|---|---|
| rak | 5 (all with run_terminal screens behind them) | 1 | 3 (one says "piped-output tests checked all paths") |
| rak-noterm | 1 (its own pty script) | 2 | 6 |

Read-outs:
- rak used run_terminal in 5 of 9 runs (7 of 9 before). The 4 without: todo #1 and browser #3 only compiled, quiz #2
  added a pipe fallback after run_shell's note and tested by pipe, browser #2 said it needs a real terminal.
- Own pty scripts: rak-noterm quiz #1 and #2 wrote `pty.openpty` drivers; each hit run_shell's 120 s timeout once
  (hence 148 s and 173 s). Quiz #2 got it working and says "verified with a PTY-based test script".
- No regression in the cost outlier of the first run (todo #2: 43 calls → 14), but rak's median input went up
  (27.7k → 40.2k), mostly browser #1 (10 run_terminal calls, 93k).

Conclusion: every run of both agents passed every check, so this comparison measures no difference in working
programs; rak cost more (median input 2.4x, 40.2k vs 16.5k; median calls 9 vs 4). Over both comparisons: rak 89 of
90 checks, rak-noterm 86 of 90 — the difference is one rak-noterm run in the first comparison. By the spec's rule the
check passed at least as often, so it may stay on, but on these tasks its measured benefit is small and its cost is
not: the owner decides on opt-in. Evidence about kimi on three small tasks, not a general claim.
