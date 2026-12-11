# Existing-Test Warning Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** When rak edits a test file that existed before the request, the tool's result reminds the model to fix its code, not the test; the person sees it in the chat and in `--json` output.

**Architecture:** A pure `is_test_path` decides what a test file is (by its path relative to the project). The undo journal, which already records each file's state before a request first writes it, says whether a file existed before the request. `Ctx::existing_test_note` combines the two; `edit_file`, `write_file` and `apply_patch` append its note to a successful result. The CLI shows a note and lists the files in `--json`.

**Tech Stack:** Rust, `serde_json`. Tests in-file (`#[cfg(test)] mod tests`).

**Spec:** `docs/superpowers/specs/2026-12-11-existing-test-warning-design.md`

## Global Constraints

- Nothing is blocked: the edit always happens; the note is only added to a successful result.
- Only files that existed before the request count. A file the request created never gets the note, however often it is edited.
- Test files by path, relative to the project folder: a folder named `tests`, `test`, `__tests__` or `spec` on the path; or `test_*.py`, `*_test.py`, `conftest.py`, `*_test.go`, `*.test.{js,ts,jsx,tsx,mjs,cjs}`, `*.spec.{js,ts,jsx,tsx,mjs,cjs}`, `*Test.java`, `*Tests.java`, `*Test.kt`, `*Tests.kt`, `*Tests.swift`, `*_spec.rb`, `*_test.rb`, `*Test.php`.
- The model's note, exactly: `Note: {path} is a test that existed before this request. If it fails because of your change, fix your code, not the test — unless the request asks you to change this test, or the test is wrong (then say so in your answer).`
- The person's note: `edited an existing test: {path}`. The `--json` field: `"existing_tests_edited": [paths relative to the project]`.
- No new dependencies. `cargo test` and `cargo clippy --all-targets -- -D warnings` pass after every task.
- Commit messages end with a blank line, then `Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>`.

## File Structure

- `src/undo.rs`: `Journal::existed_before`, `Journal::existing_tests_edited`.
- `src/tools/mod.rs`: `is_test_path` (pure), `EXISTING_TEST_NOTE` phrase, `Ctx::existing_test_note`, `Ctx::relative`.
- `src/tools/fs.rs`, `src/tools/patch.rs`: append the note.
- `src/cli/output.rs`: the person's note. `src/cli/session.rs`: the `--json` field.
- `docs/safety.md`, `docs/usage.md`.

---

### Task 1: Know which files are existing tests

**Files:**
- Modify: `src/undo.rs` (`impl Journal`, after `after_write`; tests in its `mod tests`)
- Modify: `src/tools/mod.rs` (next to `about_to_write` at line ~254; tests in its `mod tests`)

**Interfaces:**
- Produces: `pub fn is_test_path(relative: &Path) -> bool` (in `src/tools/mod.rs`); `pub const EXISTING_TEST_NOTE: &str = "is a test that existed before this request";` (the phrase the CLI looks for); `impl Journal { pub fn existed_before(&self, path: &Path) -> bool; pub fn existing_tests_edited(&self, cwd: &Path) -> Vec<String> }`; `impl Ctx { pub fn relative(&self, path: &Path) -> PathBuf; pub fn existing_test_note(&self, path: &Path) -> Option<String> }`.

- [ ] **Step 1: Write the failing tests**

In `src/tools/mod.rs` `mod tests`:

```rust
    #[test]
    fn test_files_are_known_by_their_path() {
        use std::path::Path;
        for yes in [
            "tests/test_cli.py", "tests/helpers.py", "test/a.rb", "src/__tests__/x.js", "spec/models/user_spec.rb",
            "tests/fixtures/data.json", "test_report.py", "lib/report_test.py", "conftest.py", "pkg/x_test.go",
            "web/app.test.ts", "web/app.spec.tsx", "src/LoanTest.java", "src/LoanTests.kt", "Sources/AppTests.swift",
            "lib/a_test.rb", "src/CartTest.php",
        ] {
            assert!(is_test_path(Path::new(yes)), "{yes}");
        }
        for no in [
            "src/main.rs", "library/cli.py", "docs/test-plan.md", "contest.py", "latest.py", "src/testing.rs",
            "attest/a.py", "web/app.ts", "src/Latest.java", "README.md",
        ] {
            assert!(!is_test_path(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn only_tests_that_existed_before_the_request_get_the_note() {
        let dir = crate::tools::testing::temp_dir("existing-test-note");
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::write(dir.join("tests/test_old.py"), "x = 1\n").unwrap();
        std::fs::write(dir.join("app.py"), "y = 1\n").unwrap();
        let ctx = Ctx::new(&dir, false);
        ctx.undo.lock().unwrap().begin("a request");
        let old = ctx.resolve("tests/test_old.py");
        let new = ctx.resolve("tests/test_new.py");
        let app = ctx.resolve("app.py");
        for path in [&old, &new, &app] {
            ctx.about_to_write(path);
            std::fs::write(path, "changed\n").unwrap();
            ctx.wrote(path);
        }
        let note = ctx.existing_test_note(&old).unwrap();
        assert!(note.starts_with("Note: tests/test_old.py is a test that existed before this request."), "{note}");
        assert!(ctx.existing_test_note(&new).is_none(), "created by this request");
        assert!(ctx.existing_test_note(&app).is_none(), "not a test");
        // Written again in the same request: still created by it.
        ctx.about_to_write(&new);
        ctx.wrote(&new);
        assert!(ctx.existing_test_note(&new).is_none());
        assert_eq!(ctx.undo.lock().unwrap().existing_tests_edited(&ctx.cwd), ["tests/test_old.py"]);
        // A new request: test_new.py existed before it now.
        ctx.undo.lock().unwrap().begin("next");
        ctx.about_to_write(&new);
        ctx.wrote(&new);
        assert!(ctx.existing_test_note(&new).is_some());
    }
```

(If `Ctx::resolve` takes `&str` and returns `PathBuf`, the code above is right; check its signature in `src/tools/mod.rs` and adapt the calls if it differs.)

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --lib test_files_are_known_by_their_path` and `cargo test --lib only_tests_that_existed_before`
Expected: compile errors (`is_test_path`, `existing_test_note` not found).

- [ ] **Step 3: Implement**

In `src/undo.rs`, in `impl Journal`, after `after_write`:

```rust
    /// Whether `path` existed before the current request first wrote it.
    /// A file the request hasn't written yet: whether it exists now.
    pub fn existed_before(&self, path: &Path) -> bool {
        match self.steps.last().and_then(|step| step.changes.iter().find(|c| c.path == path)) {
            Some(change) => change.before != Before::Missing,
            None => path.exists(),
        }
    }

    /// The test files the current request changed that existed before it,
    /// relative to `cwd`, in the order first written.
    pub fn existing_tests_edited(&self, cwd: &Path) -> Vec<String> {
        let Some(step) = self.steps.last() else { return Vec::new() };
        step.changes
            .iter()
            .filter(|c| c.before != Before::Missing)
            .map(|c| c.path.strip_prefix(cwd).unwrap_or(&c.path).to_path_buf())
            .filter(|relative| crate::tools::is_test_path(relative))
            .map(|relative| relative.display().to_string())
            .collect()
    }
```

In `src/tools/mod.rs`, at module level (near the top, after the imports):

```rust
/// The phrase the CLI looks for in a tool's result to tell the person.
pub const EXISTING_TEST_NOTE: &str = "is a test that existed before this request";

/// Pure — unit-tested. Whether a path (relative to the project) is a test
/// file by the usual conventions: a tests/test/__tests__/spec folder on the
/// way, or a test file name.
pub fn is_test_path(relative: &Path) -> bool {
    const DIRS: [&str; 4] = ["tests", "test", "__tests__", "spec"];
    const JS: [&str; 6] = ["js", "ts", "jsx", "tsx", "mjs", "cjs"];
    let in_test_dir = relative.parent().is_some_and(|dir| {
        dir.components().any(|c| DIRS.contains(&c.as_os_str().to_string_lossy().as_ref()))
    });
    let name = relative.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
    let (stem, ext) = name.rsplit_once('.').unwrap_or((name.as_str(), ""));
    in_test_dir
        || name == "conftest.py"
        || (ext == "py" && (stem.starts_with("test_") || stem.ends_with("_test")))
        || (ext == "go" && stem.ends_with("_test"))
        || (JS.contains(&ext) && (stem.ends_with(".test") || stem.ends_with(".spec")))
        || (["java", "kt"].contains(&ext) && (stem.ends_with("Test") || stem.ends_with("Tests")))
        || (ext == "swift" && stem.ends_with("Tests"))
        || (ext == "rb" && (stem.ends_with("_spec") || stem.ends_with("_test")))
        || (ext == "php" && stem.ends_with("Test"))
}
```

In `impl Ctx`, after `wrote`:

```rust
    /// `path` relative to the project folder (unchanged when outside it).
    pub fn relative(&self, path: &Path) -> PathBuf {
        path.strip_prefix(&self.cwd).unwrap_or(path).to_path_buf()
    }

    /// After a successful write: a reminder for the model when `path` is a
    /// test that existed before this request. Never blocks anything.
    pub fn existing_test_note(&self, path: &Path) -> Option<String> {
        let relative = self.relative(path);
        (is_test_path(&relative) && self.undo.lock().unwrap().existed_before(path)).then(|| {
            format!(
                "Note: {} {EXISTING_TEST_NOTE}. If it fails because of your change, fix your code, not the test — \
                 unless the request asks you to change this test, or the test is wrong (then say so in your answer).",
                relative.display()
            )
        })
    }
```

(`Path`/`PathBuf` may need adding to the imports of both files.)

- [ ] **Step 4: Run them and see them pass**

Run: the two tests, then `cargo test` and `cargo clippy --all-targets -- -D warnings`.
Expected: all pass, no warnings.

- [ ] **Step 5: Commit**

```bash
git add src/undo.rs src/tools/mod.rs
git commit -m "Know which written files are tests that existed before the request"
```

---

### Task 2: The tools remind the model; the person sees it

**Files:**
- Modify: `src/tools/fs.rs` (`EditFile::run` success at ~line 267-269; `WriteFile::run` success at ~line 158)
- Modify: `src/tools/patch.rs` (`ApplyPatch::run` success at ~line 435)
- Modify: `src/cli/output.rs` (`Event::ToolFinished` arm at ~line 251)
- Modify: `src/cli/session.rs` (the `--json` summary at ~line 1738)

**Interfaces:**
- Consumes: `Ctx::existing_test_note(&self, &Path) -> Option<String>`, `EXISTING_TEST_NOTE`, `Journal::existing_tests_edited(&self, &Path) -> Vec<String>` (Task 1).

- [ ] **Step 1: Write the failing tests**

In `src/tools/fs.rs` `mod tests` (follow the module's existing helper for a temp dir and `Ctx`, e.g. `ctx(label)`; begin a request on the journal first):

```rust
    #[test]
    fn editing_an_existing_test_adds_the_note_and_still_edits() {
        let dir = crate::tools::testing::temp_dir("note-edit");
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::write(dir.join("tests/test_a.py"), "assert 1 == 1\n").unwrap();
        std::fs::write(dir.join("a.py"), "x = 1\n").unwrap();
        let ctx = Ctx::new(&dir, false);
        ctx.undo.lock().unwrap().begin("req");
        let edit = EditFile(ctx.clone());
        let r = edit.run(&json!({ "path": "tests/test_a.py", "old_text": "1 == 1", "new_text": "2 == 2" }));
        assert!(r.ok && r.text.contains("is a test that existed before this request"), "{}", r.text);
        assert_eq!(std::fs::read_to_string(dir.join("tests/test_a.py")).unwrap(), "assert 2 == 2\n", "not blocked");
        let plain = edit.run(&json!({ "path": "a.py", "old_text": "x = 1", "new_text": "x = 2" }));
        assert!(plain.ok && !plain.text.contains("existed before"), "{}", plain.text);
        let write = WriteFile(ctx.clone());
        let created = write.run(&json!({ "path": "tests/test_new.py", "content": "pass\n" }));
        assert!(created.ok && !created.text.contains("existed before"), "{}", created.text);
        let overwritten = write.run(&json!({ "path": "tests/test_a.py", "content": "pass\n" }));
        assert!(overwritten.text.contains("existed before"), "{}", overwritten.text);
    }
```

In `src/tools/patch.rs` `mod tests`:

```rust
    #[test]
    fn patching_an_existing_test_adds_the_note() {
        let (dir, ctx) = setup("note-patch");
        std::fs::create_dir_all(dir.join("tests")).unwrap();
        std::fs::write(dir.join("tests/test_a.py"), "a\nb\n").unwrap();
        ctx.undo.lock().unwrap().begin("req");
        let r = ApplyPatch(ctx).run(&json!({ "path": "tests/test_a.py", "patch": "@@ -1,2 +1,2 @@\n a\n-b\n+B\n" }));
        assert!(r.ok && r.text.contains("is a test that existed before this request"), "{}", r.text);
    }
```

If either `WriteFile` or `EditFile` refuses to write a file not read first (stale checks), read it first with `ReadFile` in the test, as existing tests in the module do.

- [ ] **Step 2: Run them and see them fail**

Run: `cargo test --lib editing_an_existing_test` and `cargo test --lib patching_an_existing_test`
Expected: FAIL — the note is missing.

- [ ] **Step 3: Append the note**

In each of the three tools, replace the final success `ToolResult::ok(...)` with the same message plus the note. For `EditFile::run` (both success branches):

```rust
        let done = if many {
            format!("Applied {} edits ({replaced} replacements) in {raw}.", changes.len())
        } else {
            format!("Replaced {replaced} occurrence{} in {raw}.", if replaced == 1 { "" } else { "s" })
        };
        ToolResult::ok(with_note(done, self.0.existing_test_note(&path)))
```

For `WriteFile::run`:

```rust
        let verb = if append { "Appended" } else { "Wrote" };
        ToolResult::ok(with_note(format!("{verb} {} bytes to {raw}.", content.len()), self.0.existing_test_note(&path)))
```

For `ApplyPatch::run`:

```rust
        let (n, added, removed) = counts(&hunks);
        let done = format!("Applied {n} hunk{} (+{added}/-{removed}) to {raw}.", if n == 1 { "" } else { "s" });
        ToolResult::ok(super::with_note(done, self.0.existing_test_note(&path)))
```

Add to `src/tools/mod.rs`:

```rust
/// A tool's success text, with a note after it when there is one.
pub fn with_note(done: String, note: Option<String>) -> String {
    match note {
        Some(note) => format!("{done}\n{note}"),
        None => done,
    }
}
```

and import it in `fs.rs` (`use super::with_note;` or the module's existing `use super::{...}` list).

- [ ] **Step 4: Show it to the person**

In `src/cli/output.rs`, in the `Event::ToolFinished { name, ok, denied, text, millis }` arm, after the existing display (inside the `else` branch that prints `✓`/`✗` for ordinary tools), add:

```rust
                    if *ok {
                        if let Some(line) = text.lines().find(|l| l.contains(rak::tools::EXISTING_TEST_NOTE)) {
                            let path = line.trim_start_matches("Note: ").split(" is a test").next().unwrap_or("");
                            ui.progress(Some(Style::Yellow), &fit(&format!("  edited an existing test: {path}")));
                        }
                    }
```

(Use the crate path the file already uses for rak items, e.g. `rak::tools::...`.)

In `src/cli/session.rs`, in the `--json` summary `json!({ ... })` (~line 1738), add the field:

```rust
        "existing_tests_edited": s.ctx.undo.lock().unwrap().existing_tests_edited(&s.ctx.cwd),
```

(`s.ctx` is the session's `Arc<Ctx>`; check its real name in `Session`.)

- [ ] **Step 5: Test the person-facing parts**

Add to `src/cli/output.rs` tests (or wherever `Event::ToolFinished` display is tested — search `ToolFinished` in its `mod tests`) a test that a `ToolFinished` for `edit_file` whose text contains the note shows `edited an existing test: tests/test_a.py`. If the display is hard to capture in a unit test, test a small pure helper instead: extract `fn edited_test(text: &str) -> Option<&str>` returning the path, use it in the arm, and test it with the note text and with a plain result.

- [ ] **Step 6: Run everything**

Run: the new tests, then `cargo test` and `cargo clippy --all-targets -- -D warnings`.
Expected: all pass. Existing tests that assert an exact success text of these tools on non-test files are unaffected; any that write to a `tests/` path that existed before and assert the exact text must be updated (name them in the commit).

- [ ] **Step 7: Live check**

```bash
cargo build --release
W=$(mktemp -d); mkdir -p $W/tests; printf 'def test_a():\n    assert 1 == 1\n' > $W/tests/test_a.py
cd $W && /Users/aymanmoustafa/projects/my_repos/packages/swift/rak/target/release/rak -y --json --provider ollama -m kimi-k2.6:cloud "Change the assertion in tests/test_a.py to check 2 == 2." | python3 -c 'import sys,json;t=sys.stdin.read();d=json.loads(t[t.find("{"):]);print(d["existing_tests_edited"], d["outcome"])'
```

Expected: `['tests/test_a.py'] done`. Write the output in the commit message.

- [ ] **Step 8: Commit**

```bash
git add src/tools/fs.rs src/tools/patch.rs src/tools/mod.rs src/cli/output.rs src/cli/session.rs
git commit -m "Editing a test that existed before the request: a reminder for the model, a note for the person"
```

---

### Task 3: Measure it, and document it

**Files:**
- Modify: `docs/safety.md`, `docs/usage.md`, `docs/benchmarks.md`

- [ ] **Step 1: Build the base and the change**

The base is this branch just before Task 1 (the `fewer-wasted-calls` work without the note). Find its commit with `git log --oneline` (the commit before "Know which written files are tests…"), then:

```bash
cd /Users/aymanmoustafa/projects/my_repos/packages/swift/rak
BASE=<that commit>
B=$(mktemp -d); git worktree add -q --detach $B $BASE
(cd $B && CARGO_TARGET_DIR=$B/target cargo build --release -q) && cp $B/target/release/rak /tmp/rak-before-note && git worktree remove --force $B
cargo build --release
PI=/private/tmp/claude-501/-Users-aymanmoustafa-projects-my-repos-packages-swift-rak/e8eb7226-9d28-4eb1-a808-5ee46a013783/scratchpad/pi/node_modules/.bin/pi
```

Don't start while another benchmark is running (check `pgrep -f against_pi.py; pgrep -f real_bug/run.py`).

- [ ] **Step 2: The long task, both models**

```bash
python3 bench/against_pi.py --tasks-dir bench/long --model kimi-k2.6:cloud --window 262144 --attempts 3 --agents rak-base,rak --rak-base /tmp/rak-before-note --label note-kimi --timeout 1800
python3 bench/against_pi.py --tasks-dir bench/long --model deepseek-v4.1-flash:cloud --window 1048576 --attempts 3 --agents rak-base,rak --rak-base /tmp/rak-before-note --label note-deepseek --timeout 1800
```

- [ ] **Step 3: No side effects elsewhere**

```bash
python3 bench/against_pi.py --model kimi-k2.6:cloud --window 262144 --attempts 1 --agents rak-base,rak --rak-base /tmp/rak-before-note --label note-small
```

- [ ] **Step 4: Docs**

docs/safety.md: a short section "Existing tests": what counts as one, the note the model gets, the note the person sees, that nothing is blocked, and what isn't covered (edits through `run_shell`; tests inside source files).

docs/usage.md: the `existing_tests_edited` field in the `--json` output list.

docs/benchmarks.md: a section "Existing-test note (2026-12-11)": the commands from steps 2-3, a table per run (runs that changed existing tests, requirement 9 met, requirements met, calls, input tokens, time) for rak-base and rak, and a few plain sentences on what it shows. Say plainly when 3 runs are too few to conclude.

- [ ] **Step 5: Commit and report**

```bash
git add docs/safety.md docs/usage.md docs/benchmarks.md
git commit -m "Docs and benchmark: the existing-test note"
```

Report to the owner: the tables, whether test edits went down, anything that got worse. Don't merge, release or tag.
