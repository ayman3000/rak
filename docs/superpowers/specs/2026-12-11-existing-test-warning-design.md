# Warn when an existing test is edited

Date: 2026-12-11. Status: proposed, waiting for the owner's yes.

## The problem

When a change breaks existing tests, a model often "fixes" the tests instead of its code. The tests then
pass and prove nothing: the behaviour they protected is gone, and the person is told everything works.

rak's prompt already forbids it ("Make the code pass the tests, never the tests pass the code"), and so do
most requests. Models break the rule anyway:

- **2026-12-11, the long benchmark** (bench/long/holds, kimi-k2.6:cloud, run 1): the request said "don't
  change existing tests". rak's change broke some; from step 16 to step 50 it edited `tests/helpers.py`,
  `tests/test_cli.py` (4 times) and `tests/test_report.py` (4 times), re-running the suite after each. About
  25 of its 63 calls went into that loop, and it failed the requirement. Pi, on the same task, fixed its code.
- **A friend's benchmark** (Qwen 35B, 2026-12-10): rak "rewrote the supplied tests in another run".

A rule in the prompt is far from the moment of the mistake, many steps earlier. The fix is a reminder at
that moment, from the tool that makes the edit.

## The goal

When rak edits a test that existed before the request, the model is reminded right away, in that tool's
result, and the person sees that it happened. Editing a test is still allowed: sometimes the request asks
for it, and sometimes a test really is wrong. Nothing is blocked.

## The design

### 1. What counts as an existing test

A file is an existing test when both hold:

- **It is a test file by its path.** Any folder on its path named `tests`, `test`, `__tests__` or `spec`; or
  a file name of the usual forms: `test_*.py`, `*_test.py`, `conftest.py`, `*_test.go`, `*.test.js` /
  `.ts` / `.jsx` / `.tsx` / `.mjs`, `*.spec.*` of the same, `*Test.java`, `*Tests.java`, `*Test.kt`,
  `*Tests.swift`, `*_spec.rb`, `*_test.rb`, `*Test.php`. One pure function, unit-tested.
- **It existed before this request.** rak's undo journal already records, for each file a request writes,
  how it was before (src/undo.rs: `Before::Missing` or its contents). A file the request created itself is
  not an existing test, so writing new tests stays free of notes, and so does changing them again.

Not covered: tests inside source files (Rust's `#[cfg(test)] mod tests`, Python doctests). Telling those
apart needs reading the edit's position in the file; left for later if it turns out to matter.

### 2. What the model sees

After a successful `edit_file`, `write_file` or `apply_patch` on an existing test, the tool's result ends
with one line:

> Note: tests/test_cli.py is a test that existed before this request. If it fails because of your change,
> fix your code, not the test — unless the request asks you to change this test, or the test is wrong (then
> say so in your answer).

Every time, not once: the loop in the benchmark was a run of edits, and each one is the moment to stop.
About 50 tokens, only on those edits.

### 3. What the person sees

The chat shows a note when it happens, like the other notes: `edited an existing test: tests/test_cli.py`.
A one-off run (`--json`) adds the list to its result: `"existing_tests_edited": ["tests/test_cli.py"]`, so
scripts and benchmarks can see it without reading the log.

### 4. Where it lives

- `src/tools/mod.rs`: `is_test_path(path) -> bool` (pure) and `Ctx::existing_test_note(path) -> Option<String>`,
  which asks the undo journal whether the file existed before this request.
- `src/undo.rs`: `Journal::existed_before(path) -> bool` for the current step.
- `src/tools/fs.rs` (`edit_file`, `write_file`) and `src/tools/patch.rs` (`apply_patch`): append the note to
  a successful result.
- The person's note and the `--json` field: from the tool results, in the CLI.

## Not in this change

- **Blocking.** A warning, as agreed: blocking would stop the legitimate cases (a request to update tests,
  a test that is wrong).
- **Edits through `run_shell`** (`sed -i`, a script). The note covers rak's own edit tools; a determined
  model can still get around it. It is a reminder, not a guard.
- **Tests inside source files.** See 1.
- **Plan quality.** In the same run, rak's plan listed files ("Update cli.py"), not requirements, so it
  couldn't catch the forgotten one. That is a separate problem, for a separate change once this one is
  measured.

## Side effects, and how each is handled

- **A request that asks to change tests** gets the note on every test edit. The note says "unless the request
  asks you to", so the model can go on; the cost is about 50 tokens per such edit.
- **A wrong guess about a test file.** A path like `docs/test-plan.md` doesn't match (no listed form); a
  `fixtures/` file under `tests/` does, which is fair (changing fixtures changes what tests check).
- **Nothing changes for files the request created,** for non-test files, or for runs that never touch tests.
- **Prompt cost:** none on ordinary calls; the note appears only in the results of those edits.

## How it's checked

Unit tests:

- `is_test_path`: each listed form matches; ordinary source files, `docs/test-plan.md`, `contest.py` and
  `latest.py` don't.
- `existed_before`: a file present at the request's start → true; a file the request created → false;
  a new request resets it.
- `edit_file` on an existing test → the result ends with the note; on a test the request created → no
  note; on a source file → no note. Same for `write_file` and `apply_patch`.
- The person's note and the `--json` field list the file.

Benchmarks (with the `fewer-wasted-calls` change as the base):

- **The long task** (bench/long/holds), kimi-k2.6:cloud and deepseek-v4.1-flash:cloud, 3 attempts each:
  runs that changed existing tests, requirement 9 met, calls and tokens. Kept if test edits go down and
  nothing else gets worse.
- **The small tasks** and **the real bug**, once each, to see nothing got worse where tests weren't touched.

## Docs

- docs/safety.md: what the note does and doesn't do.
- docs/usage.md: the `existing_tests_edited` field in `--json` output.
