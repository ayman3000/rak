
// Hidden tests for bench/large_feature: appended to src/tools/mod.rs of the agent's copy after it finishes.
// Black-box: only names that exist at the start (43eb324) and are public.
#[cfg(test)]
mod hidden_large_feature {
    use crate::tools::fs::{EditFile, ReadFile, WriteFile};
    use crate::tools::patch::ApplyPatch;
    use crate::tools::testing::temp_dir;
    use crate::tools::{Ctx, Tool};
    use serde_json::json;
    use std::path::PathBuf;
    use std::sync::Arc;

    /// A project folder with `files` on disk, and a request that has begun.
    fn project(label: &str, files: &[(&str, &str)]) -> (PathBuf, Arc<Ctx>) {
        let dir = temp_dir(label);
        for (path, content) in files {
            let full = dir.join(path);
            std::fs::create_dir_all(full.parent().unwrap()).unwrap();
            std::fs::write(full, content).unwrap();
        }
        let ctx = Ctx::new(&dir, false);
        ctx.undo.lock().unwrap().begin("the request");
        (dir, ctx)
    }

    fn note(relative: &str) -> String {
        format!(
            "Note: {relative} is a test that existed before this request. If it fails because of your change, fix your \
             code, not the test — unless the request asks you to change this test, or the test is wrong (then say so in \
             your answer)."
        )
    }

    fn has_note(text: &str, relative: &str) -> bool {
        let want = note(relative);
        text.lines().any(|line| line == want)
    }

    fn no_note(text: &str) -> bool {
        !text.contains("existed before this request")
    }

    fn read(dir: &PathBuf, path: &str) -> String {
        std::fs::read_to_string(dir.join(path)).unwrap()
    }

    // R1: an `edits` list makes several changes to one file in one call, in order.

    #[test]
    fn hidden_r1_edits_apply_in_order_and_a_later_edit_sees_the_earlier_ones() {
        let (dir, ctx) = project("r1-order", &[("a.py", "x = 1\ny = 2\nz = 3\n")]);
        let r = EditFile(ctx).run(&json!({ "path": "a.py", "edits": [
            { "old_text": "x = 1", "new_text": "x = 10" },
            { "old_text": "z = 3", "new_text": "z = 30" },
            { "old_text": "x = 10", "new_text": "x = 100" }
        ] }));
        assert!(r.ok, "{}", r.text);
        assert_eq!(read(&dir, "a.py"), "x = 100\ny = 2\nz = 30\n");
    }

    #[test]
    fn hidden_r1_replace_all_works_inside_the_list() {
        let (dir, ctx) = project("r1-all", &[("a.py", "n = 1\nm = n + n\nk = 5\n")]);
        let r = EditFile(ctx).run(&json!({ "path": "a.py", "edits": [
            { "old_text": "n", "new_text": "count", "replace_all": true },
            { "old_text": "k = 5", "new_text": "k = 6" }
        ] }));
        assert!(r.ok, "{}", r.text);
        assert_eq!(read(&dir, "a.py"), "count = 1\nm = count + count\nk = 6\n");
    }

    #[test]
    fn hidden_r1_multi_line_edits_in_several_places() {
        let start = "def a():\n    return 1\n\n\ndef b():\n    return 2\n\n\ndef c():\n    return 3\n";
        let (dir, ctx) = project("r1-lines", &[("m.py", start)]);
        let r = EditFile(ctx).run(&json!({ "path": "m.py", "edits": [
            { "old_text": "def a():\n    return 1", "new_text": "def a():\n    return 10" },
            { "old_text": "def c():\n    return 3", "new_text": "def c():\n    x = 3\n    return x" }
        ] }));
        assert!(r.ok, "{}", r.text);
        assert_eq!(read(&dir, "m.py"), "def a():\n    return 10\n\n\ndef b():\n    return 2\n\n\ndef c():\n    x = 3\n    return x\n");
    }

    // R2: all or nothing; the error names the failing edit as "edit N of M" and says "Nothing was changed".

    #[test]
    fn hidden_r2_a_missing_old_text_writes_nothing_and_names_the_edit() {
        let (dir, ctx) = project("r2-missing", &[("a.py", "x = 1\ny = 2\n")]);
        let r = EditFile(ctx).run(&json!({ "path": "a.py", "edits": [
            { "old_text": "x = 1", "new_text": "x = 10" },
            { "old_text": "y = 2", "new_text": "y = 20" },
            { "old_text": "nowhere", "new_text": "never" }
        ] }));
        assert!(!r.ok, "{}", r.text);
        assert!(r.text.contains("edit 3 of 3") && r.text.contains("Nothing was changed"), "{}", r.text);
        assert_eq!(read(&dir, "a.py"), "x = 1\ny = 2\n");
    }

    #[test]
    fn hidden_r2_an_ambiguous_old_text_writes_nothing_and_names_the_edit() {
        let (dir, ctx) = project("r2-ambiguous", &[("a.py", "v = 0\nv = 0\nw = 1\n")]);
        let r = EditFile(ctx).run(&json!({ "path": "a.py", "edits": [
            { "old_text": "w = 1", "new_text": "w = 2" },
            { "old_text": "v = 0", "new_text": "v = 9" }
        ] }));
        assert!(!r.ok, "{}", r.text);
        assert!(r.text.contains("edit 2 of 2") && r.text.contains("Nothing was changed"), "{}", r.text);
        assert_eq!(read(&dir, "a.py"), "v = 0\nv = 0\nw = 1\n");
    }

    #[test]
    fn hidden_r2_text_an_earlier_edit_replaced_is_not_found_by_a_later_one() {
        let (dir, ctx) = project("r2-gone", &[("a.py", "a = 1\nb = 2\n")]);
        let r = EditFile(ctx).run(&json!({ "path": "a.py", "edits": [
            { "old_text": "a = 1", "new_text": "a = 2" },
            { "old_text": "a = 1", "new_text": "a = 3" }
        ] }));
        assert!(!r.ok, "{}", r.text);
        assert!(r.text.contains("edit 2 of 2") && r.text.contains("Nothing was changed"), "{}", r.text);
        assert_eq!(read(&dir, "a.py"), "a = 1\nb = 2\n");
    }

    #[test]
    fn hidden_r2_an_empty_list_is_an_error_and_changes_nothing() {
        let (dir, ctx) = project("r2-empty", &[("a.py", "a = 1\n")]);
        let r = EditFile(ctx).run(&json!({ "path": "a.py", "edits": [] }));
        assert!(!r.ok, "{}", r.text);
        assert_eq!(read(&dir, "a.py"), "a = 1\n");
    }

    // R3: the single old_text/new_text form works exactly as before.

    #[test]
    fn hidden_r3_single_form_result_text_is_unchanged() {
        let (dir, ctx) = project("r3-single", &[("a.py", "x = 1\n")]);
        let r = EditFile(ctx).run(&json!({ "path": "a.py", "old_text": "x = 1", "new_text": "x = 2" }));
        assert!(r.ok, "{}", r.text);
        assert_eq!(r.text, "Replaced 1 occurrence in a.py.");
        assert_eq!(read(&dir, "a.py"), "x = 2\n");
    }

    #[test]
    fn hidden_r3_single_form_replace_all_is_unchanged() {
        let (dir, ctx) = project("r3-all", &[("a.py", "k = 1\nk = 1\n")]);
        let r = EditFile(ctx).run(&json!({ "path": "a.py", "old_text": "k = 1", "new_text": "k = 2", "replace_all": true }));
        assert!(r.ok, "{}", r.text);
        assert_eq!(r.text, "Replaced 2 occurrences in a.py.");
        assert_eq!(read(&dir, "a.py"), "k = 2\nk = 2\n");
    }

    #[test]
    fn hidden_r3_single_form_errors_are_unchanged() {
        let (dir, ctx) = project("r3-errors", &[("a.py", "k = 1\nk = 1\nz = 0\n")]);
        let tool = EditFile(ctx);
        let missing = tool.run(&json!({ "path": "a.py", "old_text": "nowhere", "new_text": "y" }));
        assert!(!missing.ok && missing.text.contains("was not found in a.py") && missing.text.contains("Nothing was changed"), "{}", missing.text);
        let twice = tool.run(&json!({ "path": "a.py", "old_text": "k = 1", "new_text": "k = 2" }));
        assert!(!twice.ok && twice.text.contains("occurs 2 times") && twice.text.contains("Nothing was changed"), "{}", twice.text);
        let no_old = tool.run(&json!({ "path": "a.py", "new_text": "y" }));
        assert!(!no_old.ok, "{}", no_old.text);
        assert_eq!(read(&dir, "a.py"), "k = 1\nk = 1\nz = 0\n");
    }

    // R4: changing a test that existed before the request adds the note line, for all three tools.

    #[test]
    fn hidden_r4_edit_file_on_an_existing_test_adds_the_note_and_still_edits() {
        let (dir, ctx) = project("r4-edit", &[("tests/test_a.py", "assert 1 == 1\n")]);
        let edit = EditFile(ctx);
        let r = edit.run(&json!({ "path": "tests/test_a.py", "old_text": "1 == 1", "new_text": "2 == 2" }));
        assert!(r.ok && r.text.starts_with("Replaced 1 occurrence in tests/test_a.py."), "{}", r.text);
        assert!(has_note(&r.text, "tests/test_a.py"), "{}", r.text);
        assert_eq!(read(&dir, "tests/test_a.py"), "assert 2 == 2\n", "the note never blocks the edit");
        // Edited again in the same request: still a test that existed before it.
        let again = edit.run(&json!({ "path": "tests/test_a.py", "old_text": "2 == 2", "new_text": "3 == 3" }));
        assert!(again.ok && has_note(&again.text, "tests/test_a.py"), "{}", again.text);
    }

    #[test]
    fn hidden_r4_an_edits_list_on_an_existing_test_adds_the_note() {
        let (dir, ctx) = project("r4-edits", &[("tests/test_a.py", "a = 1\nb = 2\n")]);
        let r = EditFile(ctx).run(&json!({ "path": "tests/test_a.py", "edits": [
            { "old_text": "a = 1", "new_text": "a = 10" }, { "old_text": "b = 2", "new_text": "b = 20" }] }));
        assert!(r.ok && has_note(&r.text, "tests/test_a.py"), "{}", r.text);
        assert_eq!(read(&dir, "tests/test_a.py"), "a = 10\nb = 20\n");
    }

    #[test]
    fn hidden_r4_write_file_overwriting_or_appending_an_existing_test_adds_the_note() {
        let (dir, ctx) = project("r4-write", &[("tests/test_a.py", "a = 1\n"), ("tests/test_b.py", "b = 1\n")]);
        ReadFile(ctx.clone()).run(&json!({ "path": "tests/test_a.py" }));
        let write = WriteFile(ctx);
        let over = write.run(&json!({ "path": "tests/test_a.py", "content": "a = 2\n" }));
        assert!(over.ok && over.text.starts_with("Wrote ") && has_note(&over.text, "tests/test_a.py"), "{}", over.text);
        assert_eq!(read(&dir, "tests/test_a.py"), "a = 2\n");
        let append = write.run(&json!({ "path": "tests/test_b.py", "content": "c = 2\n", "append": true }));
        assert!(append.ok && append.text.starts_with("Appended") && has_note(&append.text, "tests/test_b.py"), "{}", append.text);
        assert_eq!(read(&dir, "tests/test_b.py"), "b = 1\nc = 2\n");
    }

    #[test]
    fn hidden_r4_apply_patch_on_an_existing_test_adds_the_note() {
        let (dir, ctx) = project("r4-patch", &[("tests/test_a.py", "a = 1\nb = 2\n")]);
        let r = ApplyPatch(ctx).run(&json!({ "path": "tests/test_a.py", "patch": "@@ -1,2 +1,2 @@\n a = 1\n-b = 2\n+b = 3\n" }));
        assert!(r.ok && r.text.starts_with("Applied 1 hunk") && has_note(&r.text, "tests/test_a.py"), "{}", r.text);
        assert_eq!(read(&dir, "tests/test_a.py"), "a = 1\nb = 3\n");
    }

    #[test]
    fn hidden_r4_the_note_names_the_path_relative_to_the_project_however_it_was_given() {
        let (dir, ctx) = project("r4-absolute", &[("tests/unit/test_a.py", "a = 1\n")]);
        let absolute = dir.join("tests/unit/test_a.py");
        let r = EditFile(ctx).run(&json!({ "path": absolute.to_str().unwrap(), "old_text": "a = 1", "new_text": "a = 2" }));
        assert!(r.ok && has_note(&r.text, "tests/unit/test_a.py"), "{}", r.text);
    }

    #[test]
    fn hidden_r4_every_test_naming_rule_counts() {
        let paths = [
            "tests/helpers.py", "tests/fixtures/data.json", "test/a.rb", "src/__tests__/x.js", "spec/models/user.rb",
            "test_report.py", "lib/report_test.py", "conftest.py", "pkg/x_test.go",
            "web/a.test.js", "web/b.test.ts", "web/c.test.jsx", "web/d.test.tsx", "web/e.test.mjs", "web/f.test.cjs",
            "web/g.spec.js", "web/h.spec.ts", "web/i.spec.jsx", "web/j.spec.tsx", "web/k.spec.mjs", "web/l.spec.cjs",
            "src/LoanTest.java", "src/LoanTests.java", "src/LoanTest.kt", "src/LoanTests.kt", "Sources/AppTests.swift",
            "lib/a_spec.rb", "lib/b_test.rb", "src/CartTest.php",
        ];
        let content = |path: &str| -> &'static str {
            match path.rsplit_once('.').map(|(_, e)| e).unwrap_or("") {
                "js" | "ts" | "jsx" | "tsx" | "mjs" | "cjs" => "const a = 1;\n",
                "swift" => "let a = 1\n",
                "json" => "{\"a\": 1}\n",
                _ => "a = 1\n",
            }
        };
        let files: Vec<(&str, &str)> = paths.iter().map(|p| (*p, content(p))).collect();
        let (dir, ctx) = project("r4-rules", &files);
        let edit = EditFile(ctx);
        for path in paths {
            let r = edit.run(&json!({ "path": path, "old_text": "1", "new_text": "2" }));
            assert!(r.ok, "{path}: {}", r.text);
            assert!(has_note(&r.text, path), "{path}: {}", r.text);
            assert_eq!(read(&dir, path), content(path).replace('1', "2"), "{path}");
        }
    }

    // R5: no note for tests the request created, for non-test files, or for failed changes.

    #[test]
    fn hidden_r5_files_that_are_not_tests_never_get_the_note() {
        let paths = [
            "src/main.rs", "library/cli.py", "docs/test-plan.md", "contest.py", "latest.py", "src/testing.rs",
            "attest/a.py", "web/app.ts", "src/Latest.java", "README.md", "testdata/x.py",
        ];
        let files: Vec<(&str, &str)> = paths.iter().map(|p| (*p, "a = 1\n")).collect();
        let (dir, ctx) = project("r5-nontest", &files);
        let edit = EditFile(ctx.clone());
        let patch = ApplyPatch(ctx.clone());
        let write = WriteFile(ctx);
        for path in paths {
            let r = edit.run(&json!({ "path": path, "old_text": "a = 1", "new_text": "a = 2" }));
            assert!(r.ok && no_note(&r.text), "{path}: {}", r.text);
            let r = patch.run(&json!({ "path": path, "patch": "@@ -1,1 +1,1 @@\n-a = 2\n+a = 3\n" }));
            assert!(r.ok && no_note(&r.text), "{path}: {}", r.text);
            let r = write.run(&json!({ "path": path, "content": "a = 4\n" }));
            assert!(r.ok && no_note(&r.text), "{path}: {}", r.text);
            assert_eq!(read(&dir, path), "a = 4\n");
        }
    }

    #[test]
    fn hidden_r5_a_test_the_request_creates_gets_no_note() {
        let (dir, ctx) = project("r5-created", &[]);
        let r = WriteFile(ctx).run(&json!({ "path": "tests/test_new.py", "content": "assert True\n" }));
        assert!(r.ok && no_note(&r.text), "{}", r.text);
        assert_eq!(read(&dir, "tests/test_new.py"), "assert True\n");
    }

    #[test]
    fn hidden_r5_a_test_created_earlier_in_the_same_request_gets_no_note_however_often_it_is_changed() {
        let (dir, ctx) = project("r5-created-edited", &[]);
        let write = WriteFile(ctx.clone());
        let edit = EditFile(ctx.clone());
        let patch = ApplyPatch(ctx);
        let created = write.run(&json!({ "path": "tests/test_new.py", "content": "a = 1\nb = 2\n" }));
        assert!(created.ok && no_note(&created.text), "{}", created.text);
        let r = edit.run(&json!({ "path": "tests/test_new.py", "old_text": "a = 1", "new_text": "a = 10" }));
        assert!(r.ok && no_note(&r.text), "{}", r.text);
        let r = edit.run(&json!({ "path": "tests/test_new.py", "edits": [
            { "old_text": "a = 10", "new_text": "a = 11" }, { "old_text": "b = 2", "new_text": "b = 20" }] }));
        assert!(r.ok && no_note(&r.text), "{}", r.text);
        let r = patch.run(&json!({ "path": "tests/test_new.py", "patch": "@@ -1,2 +1,2 @@\n a = 11\n-b = 20\n+b = 21\n" }));
        assert!(r.ok && no_note(&r.text), "{}", r.text);
        let r = write.run(&json!({ "path": "tests/test_new.py", "content": "c = 3\n", "append": true }));
        assert!(r.ok && no_note(&r.text), "{}", r.text);
        let r = write.run(&json!({ "path": "tests/test_new.py", "content": "d = 4\n" }));
        assert!(r.ok && no_note(&r.text), "{}", r.text);
        assert_eq!(read(&dir, "tests/test_new.py"), "d = 4\n");
    }

    #[test]
    fn hidden_r5_a_failed_change_to_an_existing_test_has_no_note_and_changes_nothing() {
        let (dir, ctx) = project("r5-failed", &[("tests/test_a.py", "a = 1\nb = 2\n")]);
        let edit = EditFile(ctx.clone());
        let r = edit.run(&json!({ "path": "tests/test_a.py", "old_text": "zzz", "new_text": "y" }));
        assert!(!r.ok && no_note(&r.text), "{}", r.text);
        let r = edit.run(&json!({ "path": "tests/test_a.py", "edits": [
            { "old_text": "a = 1", "new_text": "a = 2" }, { "old_text": "zzz", "new_text": "y" }] }));
        assert!(!r.ok && no_note(&r.text), "{}", r.text);
        let r = ApplyPatch(ctx).run(&json!({ "path": "tests/test_a.py", "patch": "@@ -1,1 +1,1 @@\n-nothing like this\n+x\n" }));
        assert!(!r.ok && no_note(&r.text), "{}", r.text);
        assert_eq!(read(&dir, "tests/test_a.py"), "a = 1\nb = 2\n");
    }

    #[test]
    fn hidden_r5_only_the_path_inside_the_project_decides() {
        // A folder named `test` above the project does not make its files tests.
        let root = temp_dir("r5-ancestor");
        let project_dir = root.join("test/proj");
        std::fs::create_dir_all(project_dir.join("src")).unwrap();
        std::fs::write(project_dir.join("src/app.py"), "a = 1\n").unwrap();
        let ctx = Ctx::new(&project_dir, false);
        ctx.undo.lock().unwrap().begin("the request");
        let r = EditFile(ctx).run(&json!({ "path": "src/app.py", "old_text": "a = 1", "new_text": "a = 2" }));
        assert!(r.ok && no_note(&r.text), "{}", r.text);

        // A test file outside the project never gets the note.
        let root = temp_dir("r5-outside");
        let project_dir = root.join("proj");
        std::fs::create_dir_all(&project_dir).unwrap();
        std::fs::create_dir_all(root.join("other/tests")).unwrap();
        std::fs::write(root.join("other/tests/test_x.py"), "a = 1\n").unwrap();
        let ctx = Ctx::new(&project_dir, true);
        ctx.undo.lock().unwrap().begin("the request");
        let outside = root.join("other/tests/test_x.py");
        let r = EditFile(ctx).run(&json!({ "path": outside.to_str().unwrap(), "old_text": "a = 1", "new_text": "a = 2" }));
        assert!(r.ok && no_note(&r.text), "{}", r.text);
        assert_eq!(std::fs::read_to_string(&outside).unwrap(), "a = 2\n");
    }

    // R6: "existed before this request" is judged per request: a new request makes an earlier-created test existing.

    #[test]
    fn hidden_r6_a_test_created_by_an_earlier_request_is_existing_in_the_next() {
        let (dir, ctx) = project("r6-next", &[]);
        let created = WriteFile(ctx.clone()).run(&json!({ "path": "tests/test_new.py", "content": "a = 1\n" }));
        assert!(created.ok && no_note(&created.text), "{}", created.text);
        ctx.undo.lock().unwrap().begin("the next request");
        let r = EditFile(ctx.clone()).run(&json!({ "path": "tests/test_new.py", "old_text": "a = 1", "new_text": "a = 2" }));
        assert!(r.ok && has_note(&r.text, "tests/test_new.py"), "{}", r.text);
        let r = WriteFile(ctx.clone()).run(&json!({ "path": "tests/test_new.py", "content": "a = 3\n" }));
        assert!(r.ok && has_note(&r.text, "tests/test_new.py"), "{}", r.text);
        let r = ApplyPatch(ctx).run(&json!({ "path": "tests/test_new.py", "patch": "@@ -1,1 +1,1 @@\n-a = 3\n+a = 4\n" }));
        assert!(r.ok && has_note(&r.text, "tests/test_new.py"), "{}", r.text);
        assert_eq!(read(&dir, "tests/test_new.py"), "a = 4\n");
    }

    #[test]
    fn hidden_r6_each_request_judges_by_its_own_start() {
        let (_dir, ctx) = project("r6-each", &[("tests/test_old.py", "a = 1\n")]);
        let edit = EditFile(ctx.clone());
        let write = WriteFile(ctx.clone());
        // Request 1: the old test is existing; a new one is created.
        let r = edit.run(&json!({ "path": "tests/test_old.py", "old_text": "a = 1", "new_text": "a = 2" }));
        assert!(r.ok && has_note(&r.text, "tests/test_old.py"), "{}", r.text);
        let r = write.run(&json!({ "path": "tests/test_one.py", "content": "b = 1\n" }));
        assert!(r.ok && no_note(&r.text), "{}", r.text);
        // Request 2: both existed before it; a test created now still gets no note.
        ctx.undo.lock().unwrap().begin("request two");
        let r = edit.run(&json!({ "path": "tests/test_old.py", "old_text": "a = 2", "new_text": "a = 3" }));
        assert!(r.ok && has_note(&r.text, "tests/test_old.py"), "{}", r.text);
        let r = edit.run(&json!({ "path": "tests/test_one.py", "old_text": "b = 1", "new_text": "b = 2" }));
        assert!(r.ok && has_note(&r.text, "tests/test_one.py"), "{}", r.text);
        let r = write.run(&json!({ "path": "tests/test_two.py", "content": "c = 1\n" }));
        assert!(r.ok && no_note(&r.text), "{}", r.text);
        let r = edit.run(&json!({ "path": "tests/test_two.py", "old_text": "c = 1", "new_text": "c = 2" }));
        assert!(r.ok && no_note(&r.text), "{}", r.text);
    }
}
