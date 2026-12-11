
#[cfg(test)]
mod hidden_real_bug {
    use super::*;
    use serde_json::json;

    fn run(source: &str, patch: &str) -> (bool, String, String) {
        let dir = crate::tools::testing::temp_dir("hidden-real-bug");
        std::fs::write(dir.join("f.txt"), source).unwrap();
        let ctx = Ctx::new(&dir, false);
        let r = ApplyPatch(ctx).run(&json!({ "path": "f.txt", "patch": patch }));
        (r.ok, r.text, std::fs::read_to_string(dir.join("f.txt")).unwrap())
    }

    #[test]
    fn hidden_a_removed_sql_comment_is_removed() {
        let (ok, text, after) = run(
            "-- drop the old table first\nDROP TABLE users;\nCREATE TABLE users (id INTEGER);\n",
            "--- a/f.txt\n+++ b/f.txt\n@@ -1,3 +1,2 @@\n--- drop the old table first\n-DROP TABLE users;\n+DROP TABLE IF EXISTS users;\n CREATE TABLE users (id INTEGER);\n",
        );
        assert!(ok, "{text}");
        assert_eq!(after, "DROP TABLE IF EXISTS users;\nCREATE TABLE users (id INTEGER);\n");
    }

    #[test]
    fn hidden_an_added_double_plus_line_is_added() {
        let (ok, text, after) = run("a\nb\n", "--- a/f.txt\n+++ b/f.txt\n@@ -1,2 +1,3 @@\n a\n+++ counter\n b\n");
        assert!(ok, "{text}");
        assert_eq!(after, "a\n++ counter\nb\n");
    }

    #[test]
    fn hidden_header_lookalikes_at_both_ends_of_a_body() {
        let (ok, text, after) = run("-- a\n-- b\nc\n", "@@ -1,2 +1,2 @@\n--- a\n+++ A\n--- b\n+++ B\n");
        assert!(ok, "{text}");
        assert_eq!(after, "++ A\n++ B\nc\n");
    }

    #[test]
    fn hidden_ordinary_patches_still_apply() {
        let (ok, text, after) = run("one\ntwo\nthree\n", "--- a/f.txt\n+++ b/f.txt\n@@ -1,3 +1,3 @@\n one\n-two\n+TWO\n three\n");
        assert!(ok, "{text}");
        assert_eq!(after, "one\nTWO\nthree\n");
    }
}
