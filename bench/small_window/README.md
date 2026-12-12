# Small-window comparison: command sheet

Two rak binaries on the same ledger task, same model, an 8,192-token window: **alpha.72** (the current
release) and **the small-window build** (this branch, which sends fewer tools, caps tool results to the window
and keeps room for the reply). The question is whether the new build does the task at least as well, and then
whether it needs fewer calls.

**Completion first, efficiency second.** A run is judged by the hidden checks it passes (15 per run). Fewer
model calls, summaries or seconds count only if the hidden checks passed are at least as many. Every run is
reported, not the best ones.

## The binaries

Linux aarch64, static (musl), both built for the same target. `--version` prints `rak 0.1.0-alpha.72` for
both: the branch has not changed the version, so tell them apart by the file name and the sha256.

| File (in `bin/`) | sha256 |
| --- | --- |
| `rak-alpha.72-linux-aarch64` (the v0.1.0-alpha.72 release asset, unpacked) | `5805856f6f325465ecddbfdf27c4df3a6407116e5bf69ec735fae57fb8685fa0` |
| `rak-branch-linux-aarch64` (branch `small-window-mode` at 00e2794, built with the release workflow's target and flags) | `e008bf7bac161989f18b5272f622e73599dc722732a8f98ae780fe39227012a3` |

```sh
sha256sum bin/rak-*-linux-aarch64        # must match the table
chmod +x bin/rak-*-linux-aarch64
bin/rak-alpha.72-linux-aarch64 --version
bin/rak-branch-linux-aarch64 --version
```

(x86_64 would need the same build for `x86_64-unknown-linux-musl`; ask for it if needed.)

## Run

Use a fresh copy of your bundle folder, so the new `rak-1`, `rak-2`, ... directories do not meet the old
runs. Same setup as before: Qwen4-35B-A3B on `127.0.0.1:18990` with an 8,192-token window, llama.cpp slots
endpoint, Bubblewrap. Your runner passes `--context 8192` and selects the binary with `RAK_BIN`, and writes
rak's log to `/home/bench/rak.jsonl` in the run's sandbox home, which ends up as `rak-<n>/home/rak.jsonl`.

Your `run_benchmark.py` runs a fixed order of one binary, so `run_ab.py` (next to this file) calls its
`run("rak", n)` once per run and points it at one binary and then the other, alternating, and flipping which
goes first every round (alpha.72, branch, branch, alpha.72, alpha.72, ...). It changes nothing in the runner's
sandbox, prompt, proxy or grading.

```sh
cp -r your-bundle-folder ab && cd ab
python3 run_benchmark.py --probe      # as before (needs RAK_BIN set), only to check the endpoint
python3 /path/to/run_ab.py --alpha72 /path/to/bin/rak-alpha.72-linux-aarch64 \
                           --branch  /path/to/bin/rak-branch-linux-aarch64 --runs 3
```

`--runs` is the number of runs **per binary**: 3 to 5 (6 to 10 runs in all). The last lines it prints are per
run and then totals per binary. `ab-scores.json` says which binary each `rak-<n>` directory was.
If the copy still has `rak-<n>` folders from earlier runs, they are left alone and the new runs are numbered
after them (it says so first); a fresh copy keeps `analyze.py rak-*` to this comparison. A run that fails
(a grading timeout, say) is printed as such and counts as 0 out of 15, and the other runs go on.

(By hand instead: `RAK_BIN=/path/rak-alpha.72-linux-aarch64` for one run, the other binary for the next, and
so on; give each run its own `rak-<n>` directory. `score_benchmark.py` as it is groups by agent name, so it
would mix the two binaries; use `run_ab.py`'s numbers, or score the `rak-<n>` directories one by one.)

Then, for the logs:

```sh
python3 analyze.py rak-*/home/rak.jsonl            # a row per run, then totals
python3 analyze.py --reads rak-*/home/rak.jsonl    # also every read_file call and its class
```

`ab-scores.json` names the binary of each `rak-<n>`; the analyze rows are in the same order as the
directories (`rak-1`, `rak-10`, `rak-2`, ... as the shell sorts them: list them by number if you run more
than nine).

## What to send back

For **every run** (do not drop bad ones, and do not send only the best):

- which binary, and the hidden checks passed **out of 15** (your scorer's `hidden_passed`),
- model calls, context summaries, refused requests (a 400 "exceeds the available context"), seconds,
- the `analyze.py` output (its rows: calls, summaries, dropped/shortened notes, refused, stopped too small, reads and their
  classes: first, next part, re-read after a summary, re-read, other).

Then the **totals per binary, labelled as totals**, out of **15 x the number of runs** (45 for three runs per
binary, 75 for five). Your scorer's `hidden_tests_passed` is that total. Also the median calls and the total
summaries per binary.

Reading it: completion first. If the new build passes fewer hidden checks in total, fewer calls do not make it
better. If it passes at least as many, then fewer calls, fewer summaries and no refused requests are the gain.
