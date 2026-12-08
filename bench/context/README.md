# Context test

Does rak remember what it read once its context fills up? `run.py` writes 12 files of about 24,000
characters each (about 80k tokens together) with one fact hidden in the middle of each, and runs rak with
`--context 40000`, so the files can't all fit. rak gets only `read_file` and `todo`, so it changes nothing.

- **Normal:** one request: read every file, then give each fact.
- **Late (`--late`):** read every file and say "done"; the question comes in a second request (`-c`),
  after the file contents have been dropped.

Each answer is scored: right, "unknown" (an honest gap), or wrong (made up).

## Results, 2026-12-07, rak 0.1.0-alpha.64, 3 runs each

| Model | Test | Right | Unknown | Made up | Input tokens per run |
|---|---|---|---|---|---|
| Claude Haiku 4.5 | normal | 36/36 | 0 | 0 | about 244k |
| Claude Haiku 4.5 | late | 12/36 | 24 | 0 | about 264k |
| gemma4:e4b (Ollama, local) | normal | 17/36 | 19 | 0 | 121k–294k |
| gemma4:e4b (Ollama, local) | late | 9/36 | 27 | 0 | 81k–196k |

After the note for a dropped output said plainly that its contents are gone and must be brought back
before use, and a missing artifact id listed the ones that are kept (2026-12-08, the late test, 3 runs each):

| Model | Test | Right | Unknown | Made up |
|---|---|---|---|---|
| Claude Haiku 4.5 | late | 28/36 (was 12) | 8 | 0 |
| gemma4:e4b (Ollama, local) | late | 7/36 (was 9) | 29 | 0 |

Haiku read the files again in 2 of 3 runs and got 12/12 in both; gemma did not change.

What it shows:

- **No made-up facts in 12 runs:** both models said "unknown" rather than guess.
- **Calls stay small:** rak dropped old file contents as new ones came in, so every Haiku call stayed at
  about 23k tokens even after reading about 80k tokens of files. It never needed to summarize (0 compactions).
- **Dropped outputs can be searched:** rak keeps them as artifacts, and gemma looked facts up there instead of
  guessing.

Where it falls short:

- **Late questions:** before the change, neither model read the files again to answer. After it, Haiku did in
  2 of 3 runs; gemma4:e4b still didn't.
- **gemma4:e4b** stopped reading after about half the files, then searched artifact ids that did not exist
  (it guessed `out-N` for `partN`) and repeated those failed calls.

Run it:

    python3 bench/context/run.py --provider anthropic -m claude-haiku-4-5 --runs 3
    python3 bench/context/run.py --provider anthropic -m claude-haiku-4-5 --runs 3 --late
    python3 bench/context/run.py --provider ollama -m gemma4:e4b --runs 3

## where.md: does a later session find things faster? (`where.py`)

On a copy of rak's own source, session 1 asks a question that needs searching, and rak may then write
`rak/where.md`. A fresh session 2 asks a related question, once with that where.md and once without.
Claude Haiku 4.5, 3 cases × 3 runs, 2026-12-08:

| Session 2 | Right | Turns (average) | Input tokens (average) |
|---|---|---|---|
| with where.md | 9/9 | 8.0 | about 177k |
| without | 7/9 | 13.7 | about 360k |

- When session 1 found the right place, session 2 often answered in 2 turns and about 5k tokens, instead of
  5–25 turns.
- When session 1 found the wrong place (case 1 pointed at src/compact.rs), session 2 still got it right, but
  spent more than it would have without the line.
- Fixed along the way: rak keeps only lines about paths that exist inside the project (one run saved a note
  about a refused path), and leaves line numbers out (they move).

    python3 bench/context/where.py --provider anthropic -m claude-haiku-4-5 --runs 3
