Two changes to rak's file tools.

## 1. `edit_file` takes several changes to one file in one call

Today a model that wants to change three places in a file makes three `edit_file` calls. Let it send them
together:

    {"path": "app.py", "edits": [
        {"old_text": "x = 1", "new_text": "x = 10"},
        {"old_text": "y = 2", "new_text": "y = 20", "replace_all": true}
    ]}

- Each item has `old_text`, `new_text` and an optional `replace_all`, with the same meaning as today's single
  form (exactly one occurrence unless `replace_all`; trailing whitespace tolerated as today).
- The edits are applied in order, each to the result of the ones before it: a later edit sees what the earlier
  ones changed (it can match text an earlier edit wrote, and no longer finds text an earlier edit replaced).
- All or nothing: if any edit's `old_text` isn't found, or occurs more than once without `replace_all`, the file
  is not written at all and the call fails. When the list has two or more edits, the error names the failing
  one as `edit N of M` (e.g. `edit 2 of 3`) and says `Nothing was changed`.
- An empty `edits` list is an error, and changes nothing.
- The single `old_text`/`new_text` form keeps working exactly as before: same behaviour, same result text
  (`Replaced 1 occurrence in a.py.`, `Replaced 2 occurrences in a.py.`), same errors.
- Update the tool's description and parameters so a model knows `edits` exists.

## 2. A reminder when the model changes a test that existed before the request

Models sometimes "fix" a failing test by editing the test. When `edit_file`, `write_file` (overwrite or append)
or `apply_patch` successfully changes a test file that existed before the current request, its result gets one
extra line after the usual text, exactly:

    Note: {path} is a test that existed before this request. If it fails because of your change, fix your code, not the test — unless the request asks you to change this test, or the test is wrong (then say so in your answer).

`{path}` is the file's path relative to the project folder (e.g. `tests/test_cart.py`), however the tool was
given the path (relative or absolute). The note never blocks anything: the change is made as usual. A call that
fails gets no note.

Which files are tests, judged by the path relative to the project:
- any file with a folder named `tests`, `test`, `__tests__` or `spec` on its path inside the project (a folder
  with such a name *above* the project folder doesn't count);
- or a file named `test_*.py`, `*_test.py`, `conftest.py`, `*_test.go`, `*.test.js` / `.ts` / `.jsx` / `.tsx` /
  `.mjs` / `.cjs`, `*.spec.` with the same extensions, `*Test.java`, `*Tests.java`, `*Test.kt`, `*Tests.kt`,
  `*Tests.swift`, `*_spec.rb`, `*_test.rb`, `*Test.php`.

Names that merely contain "test" (`contest.py`, `latest.py`, `src/testing.rs`, `docs/test-plan.md`,
`testdata/x.py`) are not tests. Files outside the project folder never get the note.

"Existed before this request" means the file was there when the current request started. rak's undo journal
(`src/undo.rs`) already starts a step for each request and records each file's state before the request first
writes it; use that. So:
- a test file the current request created gets no note, however often the request edits, patches or rewrites
  it afterwards;
- a test that existed when the request started gets the note on every change in that request;
- once a new request begins, a test file created by an earlier request counts as existing.

Keep existing tests passing; don't change existing tests; add tests for the new behaviour.
