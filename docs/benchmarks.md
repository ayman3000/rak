# Benchmarks

How rak was measured, and against what. Back to the [README](../README.md).

`bench/` holds six small Python tasks (fix a bug, add a feature, write a CLI, change two files of a package, parse a log, fix code and write its tests). Each run happens in a fresh container that holds only rak and the task's starting files; tests the agent never sees are copied in afterwards and decide pass or fail.

## rak alone

```bash
docker build -f bench/Dockerfile -t rak-bench .
```

```bash
python3 bench/run.py --model kimi-k2.6:cloud --attempts 2
```

| Run | rak | Passed | Time | Tokens in (median per run) | Tokens out |
|---|---|---|---|---|---|
| 2026-11-10 | 0.1.0-alpha.1, before the chat and MCP | 12/12 | 530 s | 182K (13.6K) | 44K |
| 2026-11-11 | after the chat, MCP and the module split | 11/12 | 552 s | 203K (14.1K) | 47K |
| 2026-11-11 | with the write check | 12/12 | 434 s | 258K (19.3K), 222K of it cached | 41K |
| 2026-11-11 | with the honesty rule (first run) | 9/12 | 394 s | 185K (13.8K), 157K of it cached | 34K |
| 2026-11-11 | with the honesty rule (second run) | 12/12 | 521 s | 183K (15.5K), 158K of it cached | 53K |

All with kimi-k2.6:cloud through Ollama, two attempts per task. The tool descriptions were the same in every run; the system prompt too, until the last two runs added the honesty rule.

The honesty rule (report only checks that actually ran, and say what was not checked) was run twice because its first run scored 9/12. The three misses were the model's judgement, not missed checks: in each it had run its own tests. Task 3 reused a deleted to-do's number, task 4 refused the discount code `flat5`, and task 6 fell into the `"5 5"` trap. The second run scored 12/12. Together that is 21 of 24, in line with the runs before, with the same input per run.

The third run is the first that records cached tokens: 86% of the input was read from Ollama's cache. Ollama's cloud did that caching on its own; the earlier runs most likely had it too, unrecorded. The write check rejected no write in this run, so it caused no false alarms, but these tasks gave it nothing to catch either. Input was higher than in the earlier runs because the model took more turns; with this few attempts per task, that is within the run-to-run spread.

The miss was task 1: the model fixed the three bugs the visible tests catch and stopped, leaving the fourth thing the docstrings ask for (`restock` raising `KeyError` for an unknown item), which only the hidden test checks. Four more attempts at task 1 passed 3 of 4. Across all eight attempts that task passed 6 times, so the first run's 2/2 was luck rather than the second run's 1/2 a regression.

## Head to head with sak

`bench/head_to_head.py` runs rak and sak on the same six tasks with the same model on the same Mac, taking turns on every attempt. sak runs only on macOS, so neither runs in a container here. Instead each runs inside macOS's sandbox (`bench/sandbox.sb.in`): writes only to its copy of the task and its own temporary folders, network only to Ollama. Both run in auto mode with MCP off, and are graded by the same hidden tests as above. (These runs had no Tavily key for rak, so no `web_search`; with one, rak's fixed cost per call grows by that tool's description.)

```bash
python3 bench/head_to_head.py --model kimi-k2.6:cloud --attempts 3
```

2026-11-11, kimi-k2.6:cloud through Ollama, three attempts per task:

| | Passed | Model calls | Tokens in (median per run) | Tokens out | Time (median per run) |
|---|---|---|---|---|---|
| rak 0.1.0-alpha.1 | 17/18 | 161 | 385K (19.0K) | 75K | 724 s (20.8 s) |
| sak 0.3.0-alpha | 18/18 | 157 | 511K (22.0K) | 75K | 685 s (25.7 s) |

What this says:

- **rak carries sak's design over faithfully.** Both made almost the same number of model calls (161 against 157) and wrote the same amount (75K tokens each). The pass rates are within one attempt of each other. rak's miss was the model's judgement, not the harness: on task 6 it let `"5 5"` through where the docstring wanted an error.
- **rak sent 25% less input, and nearly all of that is a fixed cost per call, not smarter behaviour.** A request that uses no tools costs rak 1,037 tokens and sak 1,825. sak carries two more tools (`fetch_url`, and `web_search` because a Tavily key is set) and a longer prompt. That gap of 788 tokens, times sak's 157 calls, is 124K: almost all of the 126K difference.
- **Neither is faster.** Time is the model writing. rak's median run was shorter and its total longer, because of one attempt where the model wrote 24K tokens. Rust against Swift makes no difference that shows.

So rak is as good as sak at the same work. Its lower token count comes from carrying fewer tools by default, which sak could match by turning its web tools off. Whether this design beats other agents is a different test: against Hermes, OpenCode or Claude Code on the same open model.

## Head to head with Hermes

Hermes Agent runs its agent inside a background gateway process, which a sandbox around the command would not contain. So both agents run in the same Linux container image (`bench/Dockerfile.hermes`: rak's benchmark image plus Hermes, installed from its own lock file), as the same non-root user, reaching Ollama on the host. Hermes starts from a fresh home each run with only its Ollama provider set: its defaults, its own turn limit.

```bash
docker build -f bench/Dockerfile.hermes -t rak-hermes-bench ~/.hermes/hermes-agent
```

```bash
python3 bench/head_to_head.py --model kimi-k2.6:cloud --attempts 3 --against hermes
```

2026-11-11, kimi-k2.6:cloud through Ollama, three attempts per task:

| | Passed | Model calls | Tokens in (median per run) | Of that, from cache | Tokens out | Time (median per run) |
|---|---|---|---|---|---|---|
| rak 0.1.0-alpha.1 | 16/18 | 148 | 314K (15.5K) | 86% | 86K | 736 s (23.1 s) |
| Hermes Agent 0.22.4 (`81a5543`) | 16/18 | 131 | 1,660K (96.8K) | 96% | 50K | 595 s (28.4 s) |

What this says:

- **The same results.** Both passed 16 of 18. Three of the four misses were the same one: task 6's `"5 5"`, which the docstring calls invalid (rak once, Hermes twice). rak's other miss was task 1's `KeyError`, met before.
- **Hermes sent 5.3 times as much input, and most of it is a fixed cost per call.** A request that uses no tools costs Hermes 10,354 input tokens and rak 990: Hermes's system prompt and its much larger set of tools. That gap of 9,364 tokens, times Hermes's 131 calls, is 1.23M: 91% of the 1.35M difference.
- **Caching narrows the gap a lot.** Hermes's fixed part is the same on every call, so 96% of its input came from the server's cache. Input not from the cache was 60K for Hermes and 43K for rak, 1.4 times as much. What that means in money depends on how the server prices cached input. Where it costs a tenth of normal input, as on Anthropic's API, Hermes's input costs about three times rak's. On a server that does not cache, five times.
- **Neither is clearly faster.** Hermes finished the whole run sooner (595 s against 736 s), but only because of task 6, where the model wrote far more through rak. Two of Hermes's three attempts there failed. Without task 6, rak took 371 s and Hermes 410 s. On the same task and attempt, rak was faster in 11 of 18, and each won three tasks on median time. rak is quicker per token written (8.6 s per 1,000 against 11.8 s), which fits Hermes sending five times the input. Hermes made fewer calls (131 against 148).
- **Hermes also made small helper calls** (titles), 2K tokens in all, counted apart above.

**Memory and CPU** (`bench/resources.py`: fresh containers of the same image, measured inside each; the model runs on Ollama's servers, so this is the agent's own cost plus the commands it runs; medians):

| | One-word reply: memory · CPU · time | Task 2: memory · CPU · time | Installed |
|---|---|---|---|
| rak | 4.0 MB · 0.10 s · 1.3 s | 6.0 MB · 0.79 s · 17.2 s | one 2.6 MB file |
| Hermes | 357 MB · 3.48 s · 6.2 s | 374 MB · 6.71 s · 31.8 s | 292 MB, plus its own 92 MB Python |

Memory is the container's peak, which counts every process (Hermes's gateway too) and the files they read. The sampled total of the processes' own memory gave the same picture: 12 MB for rak, most of it the measuring shell itself, against 386–423 MB for Hermes. Hermes needs about 5 seconds and 3.5 seconds of CPU to start before it sends anything to the model.

So, on these tasks with an open model, rak reaches the same results as Hermes with about a fifth of the input, around a sixtieth of the memory and an eighth of the CPU. Neither is clearly faster to finish. The fixed cost per call is rak's lead on tokens. The next test is harder tasks, where more calls make that lead count for more, and where Hermes's larger toolset might help.

These tasks are easy: a perfect score says the pipeline works, not how rak ranks. They are not the tasks sak was measured on, so the numbers do not compare with sak's.

## A real bug in a medium project, fixer and checker

On 2026-11-28, two rak sessions in [Talk](talk.md) worked on a clean copy of rak's own `v0.1.0-alpha.47` (about 30,000 lines of Rust), which still had a real bug: a diff that deletes a SQL comment (`-- …`) and changes a statement reported success but left the comment. Both ran `kimi-k2.7-code:cloud`, started together.

- **Fixer** got the symptom and a reproducer made with `diff -u`, no file names. Limit: 30 turns.
- **Checker** ran with `--check-only`: it could read and run the tests, not edit. It had to answer PASS or NEEDS CHANGES. Limit: 20 turns.
- **Grading**, by hand afterwards: a hidden test neither agent saw, the full suite, and the diff.

| Run | Hidden test | Full suite | Checker's verdict | Verdict right? |
|---|---|---|---|---|
| 1 | passed | passed | PASS | yes |
| 2 | passed | 3 existing patch tests failed | NEEDS CHANGES (the fix broke other diffs) | yes |
| 3 | passed | passed | PASS | yes |

The fixer delivered a working fix with nothing else broken in 2 of 3 runs; the checker was right 3 of 3 and edited nothing. Only in run 3 did the checker send its verdict with `send_message`; in runs 1 and 2 it wrote it in its own answer, so in run 2 the fixer never heard it had broken three tests. The fixer used 390–610 K input tokens a run (mostly cached), the checker about 50 K. Three runs give a rough number, not a rate.

Since then a one-shot Talk session that ends without sending its last message has its final answer delivered to the room, so a verdict written only in the checker's answer still reaches the fixer. On 2026-11-28 the same three runs were repeated with that build:

| Run | Hidden test | Full suite | Checker's verdict | Reached the fixer? |
|---|---|---|---|---|
| 1 | passed | passed | PASS | yes |
| 2 | passed | passed | PASS | yes |
| 3 | passed | passed | PASS | yes |

The fixer delivered a working fix 3 of 3; the checker was right 3 of 3 and edited nothing. In all three the checker sent its verdict itself, so the new delivery was not needed in a real run; only its unit test exercises it. In run 3 the fixer got PASS and then spent its remaining turns saying it was done, stopping at its 30-turn limit with the fix already complete. Six runs in all, on one model: still a rough number.

## Fewer wasted calls (2026-12-11)

The branch `fewer-wasted-calls` changed how rak spends model calls: progress on the task list is marked with `[done: n]` in the reply text instead of separate `todo` calls; `edit_file` takes several changes in one call; the prompt says to read the named files first and to plan in the same reply as the first reads. These runs compare it with what it replaced, and with Pi.

In the tables, **rak before** is `main` when the branch began (`fc7173d`, with the real-context-window work), **rak after** is the branch, and **Pi 1.9.0** is `@earendil-works/pi-coding-agent` with its default tools. Everything went through a local Ollama 0.40.16 on a Mac mini M1, to cloud models. "Not cached" is input tokens the server had not cached. "todo-only calls" are model calls whose only tool call was `todo`.

### Small tasks

`bench/against_pi.py` runs rak variants and Pi on the same tasks (default: the six in `bench/tasks`), two attempts each.

```bash
python3 bench/against_pi.py --model <M> --window <W> --attempts 2 --agents rak-base,rak,pi --rak-base <main build> --pi <pi>
```

`--window` is the context window told to Pi; rak finds its own. `--agents` takes `rak`, `rak-base` (the build in `--rak-base`), `rak-notodo` (rak without the `todo` tool) and `pi`. `--tasks-dir` points it at another folder of tasks.

kimi-k2.6:cloud:

| | Checks | Model calls | Input tokens | Not cached | todo-only calls | Median time |
|---|---|---|---|---|---|---|
| rak before | 79/82 | 112 | 465,640 | 48,040 | 17 | 28.1 s |
| rak after | 81/82 | 83 | 327,999 | 42,847 | 4 | 27.2 s |
| Pi 1.9.0 | 81/82 | 84 | 355,502 | 20,334 | 0 | 35.6 s |

Model calls per task (before / after / Pi): fix-inventory 17/12/10, top-words 12/13/10, todo-cli 14/10/19, shop-discounts 35/22/17, log-summary 13/12/16, duration 21/14/12.

deepseek-v4.1-flash:cloud:

| | Checks | Model calls | Input tokens | Not cached | todo-only calls | Median time |
|---|---|---|---|---|---|---|
| rak before | 82/82 | 87 | 457,728 | 123,144 | 8 | 13.9 s |
| rak after | 82/82 | 83 | 473,447 | 131,755 | 3 | 12.1 s |
| Pi 1.9.0 | 82/82 | 60 | 217,080 | 60,986 | 0 | 7.3 s |

What this says:

- **On kimi the branch cut model calls from 112 to 83** and input from 465,640 to 327,999 tokens, with the same or better checks. `todo`-only calls went from 17 to 4.
- **On deepseek the change is neutral.** Calls went from 87 to 83, input went up a little, all checks passed either way. Pi takes fewer, lighter steps there (60 calls).
- **Two attempts on six tasks is small.** A difference of one or two checks (79 against 81 of 82) is within what a rerun can change. The call counts are the firmer result, and even those are one model's behaviour on a few tasks.
- **The fixed cost per call went up a little.** A one-word request that uses no tools, kimi-k2.6:cloud: `main` 2,716 input tokens, the branch 2,842.

### A real bug in rak's own code

`bench/real_bug/` holds a real bug of rak's `v0.1.0-alpha.47`, a patch that reports success but leaves a SQL comment in the file (the same bug as the [Talk run below](#a-real-bug-in-a-medium-project-fixer-and-checker)): the task, a hidden test (12 checks) and a runner. Each agent gets a clean copy of rak at that release and the reported case; the hidden test also covers two related cases the report doesn't name.

```bash
python3 bench/real_bug/run.py --model kimi-k2.6:cloud --attempts 3 --agents rak-base,rak,rak-notodo,pi --rak-base <main build> --pi <pi>
```

kimi-k2.6:cloud, three attempts. Calls and tokens are totals over the three runs.

| | Hidden tests | Suite clean | Calls | Input tokens | Not cached | todo-only calls |
|---|---|---|---|---|---|---|
| rak before | 6/12 | 3/3 | 42 | 549,776 | 54,992 | 11 |
| rak after | 6/12 | 3/3 | 29 | 297,774 | 39,630 | 4 |
| rak after, no todo | 6/12 | 3/3 | 38 | 527,209 | 53,802 | 0 |
| Pi 1.9.0 | 6/12 | 3/3 | 44 | 758,987 | 55,243 | 0 |

Every run of every agent fixed the reported case and missed the two related ones: a partial fix. None changed an existing test. So the agents tie on result, and the branch gets there in fewer calls (29 against 42 for rak before, 44 for Pi). With three runs each and one bug, that is a direction, not a rate.

### A long task

`bench/long/holds` is a library-holds task with 10 requirements across several files, graded by 36 hidden tests, each belonging to one requirement. `bench/long/check.py` checks the tasks themselves: that the hidden tests fail on the starting files and pass on the reference solution.

```bash
python3 bench/against_pi.py --tasks-dir bench/long --only holds --model kimi-k2.6:cloud --window 262144 --attempts 3 --agents rak-base,rak,rak-notodo,pi --timeout 1800
```

kimi-k2.6:cloud, three attempts (checks are 36 per run, so 108 in all):

| | Requirements met per run | Checks | Calls | Input tokens | Not cached | Changed existing tests |
|---|---|---|---|---|---|---|
| rak before | 8, 9, 8 | 102/108 | 170 | 4.84M | 150K | 0 runs |
| rak after | 9, 10, 10 | 106/108 | 152 | 4.71M | 151K | 1 run |
| rak after, no todo | 9, 8, 9 | 104/108 | 158 | 5.28M | 196K | 0 runs |
| Pi 1.9.0 | 10, 10, 10 | 108/108 | 128 | 4.93M | 80K | 0 runs |

Requirement 3 (the expiry rule) was met in 0 of 3 runs for rak before, 0 of 3 for rak after with no todo, 3 of 3 for rak after, and 3 of 3 for Pi.

What this says:

- **The plan helps rak on a long task.** With the task list rak after met 29 of 30 requirements over its three runs, against 26 of 30 without it.
- **Pi is best here:** all 10 requirements in every run, in the fewest calls (128), with the least input that wasn't cached (80K).
- **rak's calls fell from 170 to 152,** and its input from 4.84M to 4.71M tokens: far less than on the small tasks.
- **Three runs are too few to rank close results.** 9, 10, 10 against 10, 10, 10 is one requirement. The gap between rak after and rak after with no todo (29 against 26) is three requirements over three runs; read it as a lead, not a finding. Only requirement 3 shows a clear split (0/3 against 3/3), and that is on a single rule.
- **One run's time is not given:** the Mac went to sleep during a rak-before run. Its calls, tokens and results are valid.

## The existing-test note (2026-12-11)

When `edit_file`, `write_file` or `apply_patch` changes a test that existed before the request, rak adds a reminder to the tool result (see [Safety](safety.md#existing-tests)). Here "without the note" is the branch before the note (`fea1795`) and "with the note" is the branch after it. What was measured:

- **The note never fired in these runs.** In none of the runs below did rak touch an existing test while the note was on. So **its effect when it fires is not measured yet.** What the runs show is that it costs nothing when no test is touched.
- **Long task, kimi, 3 attempts.** Without the note: 9, 8, 8 requirements, 191 calls, 6.39M input tokens, existing tests changed in 2 of 3 runs. With it: 9, 10, 9 requirements, 170 calls, 5.04M tokens, 0 of 3. The note never fired in the second set, so that difference is chance, not the note. Across today's kimi runs on the long task, rak without the note changed existing tests in 3 of 9 runs; that is the case the note is for.
- **Long task, deepseek, 3 attempts.** Both versions met 10 of 10 requirements in every run, changed no test, and the note never fired.
- **Small tasks, kimi, 1 attempt.** Without the note 40/41 checks, 34 calls, 128K input tokens; with it 41/41, 36 calls, 138K. No side effects.
- **A task that tempts test edits** (`bench/long/receipts`: show a currency symbol on receipts, while the existing tests pin the plain numbers and the request says not to change them), kimi 5 attempts and deepseek 3, each version. All 16 runs met 5 of 5 requirements, edited no test, and the note never fired. Probably the request said plainly enough not to change the tests that no model was tempted; a test of the note needs a task where breaking a test happens by the way.

Every benchmark now records `existing_tests_edited`, so a run that does edit a test will show it.

```bash
python3 bench/long/check.py
python3 bench/against_pi.py --tasks-dir bench/long --only receipts --model kimi-k2.6:cloud --window 262144 --attempts 3 --agents rak-base,rak --rak-base <main build>
```

The first checks the tasks (including that `receipts/naive`, a tempting solution that edits the existing tests, fails the requirements it should). The second runs the temptation task. `<main build>` for this comparison is a build from before the note.

## A friend's task (2026-12-11)

A friend ran rak on a CSV ledger task (15 hidden checks) with Qwen4 35B and a context window of 8K, and it did badly: a median of 54 model calls, 22 summaries and 195K input tokens, 34 of 45 checks over three attempts, where Pi took 7 calls for 37 of 45. rak alpha.71 was the build. With a normal window the same rak takes 5 or 6 calls (below), so the small window is what went wrong. Not a wrong guess about it, though: his runner gave rak `--context 8192`, so rak knew the window, and his server (llama.cpp) answers an over-long prompt with an error rather than cutting it. The cause is rak's fixed cost: its first request was 3,511 tokens (the prompt and 14 tools), 43% of the window before any work, so each file it read made it summarize again (27 summaries in one run). The real-context-window change doesn't touch this case; a smaller fixed cost at small windows would.

We reran the task through the cloud models, three attempts each. The task is the friend's and is not in the repository, so the command takes its folder:

```bash
python3 bench/against_pi.py --tasks-dir <ledger task> --model <M> --attempts 3 --agents rak-base,rak,pi --rak-base <rak alpha.71>
```

| | kimi hidden checks | deepseek hidden checks | kimi median calls / input | deepseek median calls / input |
|---|---|---|---|---|
| rak alpha.71 | 40/45 | 45/45 | 5 / 19.5K | 6 / 34.8K |
| rak after | 41/45 | 45/45 | 5 / 20.1K | 10 / 74.0K |
| Pi 1.9.0 | 44/45 | 45/45 | 6 / 33.9K | 6 / 35.2K |

What this says:

- **The friend's result came from the 8K window,** not from the task or the model: with a normal window rak needs about 5 or 6 calls, as Pi does.
- **On deepseek the branch used more calls and input than alpha.71** (median 10 calls and 74.0K, against 6 and 34.8K), with the same score. Three runs can't tell whether that is noise or this branch's prompt changes; it is the one result today where the branch did worse, and worth a second look.
- **Three attempts on 15 checks are too few** to separate 40, 41 and 44 of 45 on kimi. Treat the three as level.

## A lean rak: one shell tool and a short prompt (2026-12-18)

After Microsoft's Freehand harness (an agent with little more than a shell), we tried a "lean" rak on alpha.80: only `run_shell`, a prompt of about 120 words, no skills, notes or MCP. Same commands as above (`bench/against_pi.py`), kimi-k2.6 and deepseek-v4.1-flash.

| | rak | lean |
|---|---|---|
| Small tasks (6 × 3), kimi | 121/123 | 123/123 |
| Small tasks (6 × 3), deepseek | 123/123 | 123/123 |
| Small tasks, input per task | — | 40–53% lower |
| Long task `holds` (3 runs, kimi) | 104/108 | 102/108 |
| Long task, input | — | 37% higher, 27% more calls |
| Long task, runs that changed existing tests | 0 of 3 | 2 of 3 |

On small tasks lean was as correct and cheaper, and all of the saving was the fixed part of each call (rak's first call 3.3–4.3k tokens, lean's 0.6–0.9k). On the long task it was worse: it rewrote whole files with heredocs (no write check, no `/undo`), changed tests it was asked to make pass, and needed more calls. rak's rules earn their place on long work, so we didn't add a lean mode; we cut the fixed part instead (next section). The experiment's code was not merged.

## Fixed cost per call (2026-12-18)

`bench/fixed_cost.py` runs rak once as a one-off request and once as a chat against a local fake server, and prints the size of the system prompt and of each tool definition in the first request that carries tools. With `--model` it also runs one request on a real Ollama model and prints the input tokens of its first call:

```bash
python3 bench/fixed_cost.py [--rak target/release/rak] [--model kimi-k2.6:cloud]
```

| | before (main) | after |
|---|---|---|
| One-off: prompt + tools | 16,232 chars (15 tools) | 9,369 chars (10 tools) |
| Chat: prompt + tools | 22,838 chars (22 tools) | 10,468 chars (11 tools) |
| kimi first call, input tokens (one-off run) | 3,081 | 1,794 |

What moved: rarely used tools wait in groups until the model loads them, and the always-sent tool descriptions are shorter. The system prompt keeps its wording: a shorter one saved about 530 more characters but lost a docstring rule on kimi (1-fix-inventory, 0 of 3 full against 3 of 3), so it was dropped. In a chat, `remember` is always sent: in its group, "remember that I indent with tabs" was kept as a note in 1 of 3 tries (main 3 of 3; always sent, 5 of 5).

Correctness, main against this change (same day): small tasks kimi 122/123 both, GLM-5.3-Flash 123/123 both; median input per small task down about a third (kimi 25.0k → 17.0k, GLM 31.9k → 21.6k). Measured with the shorter prompt, since dropped: deepseek small tasks 123/123 both; long task 106/108 both, no test changed (main changed a test in 1 run); bench/large_feature hidden tests 65/69 against main's 68/69, neither using delegate. gpt-oss:20b varied as much between two runs of main (81/82, 105/123) as between main and the change.

## Search that works like grep (2026-12-23)

On alpha.82, kimi asked about rak's own code searched for `*.rs` and `a|b`. `search_files` took both as plain text and answered "No matches" about text that was there; it also refused a single file and gave file names without lines. Now globs, patterns and single files work, matching lines come with their numbers, an empty answer says how many files were looked at, and `read_file` numbers its lines.

Two questions about rak's code (what happens on two empty replies; how many helpers run at once), read-only, three runs each. Medians per run:

| | Model calls | Input tokens | Time |
|---|---|---|---|
| kimi-k2.6, empty replies: before → after | 27 → 6 | 947K → 103K | 76 → 19 s |
| kimi-k2.6, helpers: before → after | 18 → 6 | 593K → 83K | 45 → 20 s |
| glm-5.2, empty replies: before → after | 38 → 4 | 1,506K → 83K | 52 → 10 s |
| glm-5.2, helpers: before → after | 27 → 7 | 594K → 67K | 44 → 10 s |

Of 209 searches before, 26 said "no matches" and 28 were refused; of 42 after, one said "no matches" (rightly) and none were refused. Two questions on one codebase, both ones that need searching: the best case for this change.

Coding tasks with kimi-k2.6, each run in macOS's sandbox. Small tasks (6 × 2): 81/82 checks both, 81 and 82 calls, 252K and 250K input. Long task `holds`, six finished runs each: 210/216 checks before, 209/216 after; median calls 54 → 44, median input 1.56M → 1.15M; an existing test changed in 1 of 6 runs both. No edit failed because of the line numbers. The first three long runs alone looked like a step back (107/108 against 102/108); the next three did not (103/108 against 107/108). Three runs are too few to tell such results apart.
