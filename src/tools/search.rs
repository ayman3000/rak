//! `search_files`: find files by name and lines by text.
//!
//! Models search the way grep and globs taught them: `*.rs`, `a|b`, one file
//! as the place to look. Each of those is understood, because a search that
//! takes them as plain text says "no matches" about things that are there.

use super::{int_arg, str_arg, Ctx, Tool, ToolResult};
use regex_lite::{Regex, RegexBuilder};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

const FILE_SCAN_CAP: usize = 20_000;
/// Larger files are not searched for content: they are data, not source.
const CONTENT_SIZE_CAP: u64 = 2_000_000;
/// Lines shown from one file of a folder; the rest are counted.
const LINES_PER_FILE: usize = 20;
/// A longer line is cut around its match.
const LINE_WIDTH: usize = 200;
/// Folders that hold dependencies and build output, not the project's own code.
pub(crate) const SKIPPED_DIRS: [&str; 5] = [".git", "node_modules", "target", ".build", "__pycache__"];

fn caseless(pattern: &str) -> Option<Regex> {
    RegexBuilder::new(pattern).case_insensitive(true).build().ok()
}

/// What a file's name must be: part of it, or a glob for all of it.
enum NameTest {
    Part(String),
    Glob(Regex),
}

fn name_tests(raw: &str) -> Vec<NameTest> {
    raw.split('|')
        .map(|part| part.trim().trim_start_matches("./"))
        .filter(|part| !part.is_empty())
        .map(|part| {
            let glob = part.contains(['*', '?']) || (part.contains('{') && part.contains('}'));
            match glob.then(|| caseless(&glob_pattern(part))).flatten() {
                Some(regex) => NameTest::Glob(regex),
                None => NameTest::Part(part.to_lowercase()),
            }
        })
        .collect()
}

/// Pure — unit-tested. `*` and `?` stay inside one folder, `**` crosses
/// folders, `{a,b}` is either. `[id]` is itself: such file names are real.
fn glob_pattern(glob: &str) -> String {
    let mut out = String::from("^(?:.*/)?");
    let mut rest = glob;
    let mut braces = 0;
    while let Some(c) = rest.chars().next() {
        if let Some(after) = rest.strip_prefix("**/") {
            out.push_str("(?:.*/)?");
            rest = after;
            continue;
        }
        if let Some(after) = rest.strip_prefix("**") {
            out.push_str(".*");
            rest = after;
            continue;
        }
        rest = &rest[c.len_utf8()..];
        match c {
            '*' => out.push_str("[^/]*"),
            '?' => out.push_str("[^/]"),
            '{' if rest.contains('}') => {
                braces += 1;
                out.push_str("(?:");
            }
            '}' if braces > 0 => {
                braces -= 1;
                out.push(')');
            }
            ',' if braces > 0 => out.push('|'),
            c => out.push_str(&regex_lite::escape(c.encode_utf8(&mut [0; 4]))),
        }
    }
    out.push('$');
    out
}

/// `shown` is the path as the answer names it, with `/` between folders.
fn name_fits(tests: &[NameTest], shown: &str) -> bool {
    let file = shown.rsplit('/').next().unwrap_or(shown);
    tests.is_empty()
        || tests.iter().any(|test| match test {
            NameTest::Part(part) if part.contains('/') => shown.to_lowercase().contains(part),
            NameTest::Part(part) => file.to_lowercase().contains(part),
            NameTest::Glob(regex) => regex.is_match(shown),
        })
}

/// The text to look for: as it is, and as a pattern when it is written as one.
struct TextTest {
    plain: String,
    pattern: Option<Regex>,
}

impl TextTest {
    fn new(raw: &str) -> Self {
        // `foo(` and `a.b` are code far more often than patterns; these are not.
        let meant = raw.contains('|')
            || raw.contains('\\')
            || raw.starts_with('^')
            || raw.ends_with('$')
            || [".*", ".+", ".?", "]+", "]*", ")?"].iter().any(|sign| raw.contains(sign));
        // grep's own form of "or" is `a\|b`. A pattern that fits nothing at
        // all (`|x|`, `a || b`) would fit every line: that is code too.
        let pattern = meant.then(|| caseless(&raw.replace("\\|", "|"))).flatten().filter(|regex| !regex.is_match(""));
        TextTest { plain: raw.to_lowercase(), pattern }
    }

    /// Where in the line it is, in bytes; 0 when only the lowercase form has it.
    fn find(&self, line: &str) -> Option<usize> {
        if let Some(m) = self.pattern.as_ref().and_then(|regex| regex.find(line)) {
            return Some(m.start());
        }
        let at = line.to_lowercase().find(&self.plain)?;
        Some(if line.is_char_boundary(at) { at } else { 0 })
    }
}

/// The line without its indent, cut around the match when it is long.
fn shown_line(line: &str, at: usize) -> String {
    let text = line.trim();
    if text.chars().count() <= LINE_WIDTH {
        return text.to_string();
    }
    let indent = line.len() - line.trim_start().len();
    let before = text.get(..at.saturating_sub(indent)).map_or(0, |s| s.chars().count());
    let start = before.saturating_sub(LINE_WIDTH / 4);
    let cut: String = text.chars().skip(start).take(LINE_WIDTH).collect();
    let more = start + LINE_WIDTH < text.chars().count();
    format!("{}{cut}{}", if start > 0 { "…" } else { "" }, if more { "…" } else { "" })
}

/// A file of keys: named when it matches, its lines not shown.
fn holds_keys(file_name: &str) -> bool {
    file_name.starts_with(".env") && ![".example", ".sample", ".template"].iter().any(|end| file_name.ends_with(end))
}

pub struct SearchFiles(pub Arc<Ctx>);

/// One search as it goes.
struct Search<'a> {
    ctx: &'a Ctx,
    names: Vec<NameTest>,
    text: Option<TextTest>,
    max: usize,
    per_file: usize,
    out: Vec<String>,
    results: usize,
    scanned: usize,
    named: usize,
    unread: usize,
}

impl Search<'_> {
    fn full(&self) -> bool {
        self.results >= self.max || self.scanned > FILE_SCAN_CAP
    }

    /// The path as `read_file` takes it: short inside the project.
    fn shown(&self, path: &Path) -> String {
        path.strip_prefix(&self.ctx.cwd).unwrap_or(path).to_string_lossy().replace('\\', "/")
    }

    fn file(&mut self, path: &Path) {
        self.scanned += 1;
        if self.scanned > FILE_SCAN_CAP {
            return;
        }
        let shown = self.shown(path);
        if !name_fits(&self.names, &shown) {
            return;
        }
        self.named += 1;
        let Some(text) = &self.text else {
            self.out.push(shown);
            self.results += 1;
            return;
        };
        if std::fs::metadata(path).map(|m| m.len() > CONTENT_SIZE_CAP).unwrap_or(true) {
            self.unread += 1;
            return;
        }
        let Some(body) = std::fs::read(path).ok().and_then(|bytes| String::from_utf8(bytes).ok()) else { return };
        let mut hits = body.lines().enumerate().filter_map(|(i, line)| text.find(line).map(|at| (i + 1, line, at)));
        let room = self.per_file.min(self.max - self.results);
        let shown_hits: Vec<_> = hits.by_ref().take(room).collect();
        if shown_hits.is_empty() {
            return;
        }
        let more = hits.count();
        self.results += shown_hits.len();
        self.out.push(shown);
        if holds_keys(&path.file_name().unwrap_or_default().to_string_lossy()) {
            self.out.push(format!("  ({} matching lines, not shown: this file holds keys)", shown_hits.len() + more));
            return;
        }
        self.out.extend(shown_hits.iter().map(|(number, line, at)| format!("  {number}: {}", shown_line(line, *at))));
        if more > 0 {
            self.out.push(format!("  (+{more} more matching lines in this file)"));
        }
    }

    fn folder(&mut self, root: &Path) {
        let mut pending = vec![root.to_path_buf()];
        while let Some(dir) = pending.pop() {
            // A closed folder inside an open one (the talk room).
            if self.ctx.block_reason(&dir).is_some() {
                continue;
            }
            let Ok(entries) = std::fs::read_dir(&dir) else { continue };
            let mut entries: Vec<_> = entries.flatten().collect();
            entries.sort_by_key(|e| e.file_name());
            let mut subdirs = Vec::new();
            for entry in entries {
                let Ok(kind) = entry.file_type() else { continue };
                if kind.is_dir() {
                    if !SKIPPED_DIRS.contains(&entry.file_name().to_string_lossy().as_ref()) {
                        subdirs.push(entry.path());
                    }
                } else if kind.is_file() {
                    // Links are not followed.
                    self.file(&entry.path());
                    if self.full() {
                        return;
                    }
                }
            }
            // Depth-first in name order.
            pending.extend(subdirs.into_iter().rev());
        }
    }
}

impl Tool for SearchFiles {
    fn name(&self) -> &'static str {
        "search_files"
    }
    fn description(&self) -> &'static str {
        "Find files by `name` and/or lines by `contains`, case-insensitive. Gives matching lines with their numbers. \
         Skips .git, node_modules, target, .build."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "directory": { "type": "string", "description": "Folder or file to search." },
                "name": { "type": "string", "description": "Part of the filename, or a glob (*.rs)." },
                "contains": { "type": "string", "description": "Text or regex (a|b), within one line." },
                "max_results": { "type": "integer", "description": "Default 100." }
            },
            "required": ["directory"]
        })
    }
    fn run(&self, args: &Value) -> ToolResult {
        let Some(raw) = str_arg(args, "directory").filter(|s| !s.is_empty()) else {
            return ToolResult::err("search_files requires a `directory`.");
        };
        let root = self.0.resolve(raw);
        if let Some(reason) = self.0.block_reason(&root) {
            return ToolResult::err(format!("Refusing to search {raw}: {reason}."));
        }
        let name = str_arg(args, "name").filter(|s| !s.trim().is_empty());
        let contains = str_arg(args, "contains").filter(|s| !s.is_empty());
        if name.is_none() && contains.is_none() {
            return ToolResult::err("Provide `name` and/or `contains` to search for.");
        }
        let one_file = root.is_file();
        if !one_file && !root.is_dir() {
            return ToolResult::err(format!("Cannot search {raw}: no such file or folder."));
        }
        if contains.is_some_and(|text| text.trim_end_matches('\n').contains('\n')) {
            return ToolResult::err("`contains` is looked for within one line: search for one line of that text.");
        }
        let max = int_arg(args, "max_results").unwrap_or(100).max(1) as usize;
        let mut search = Search {
            ctx: &self.0,
            // A file named outright needs no name test.
            names: if one_file && contains.is_some() { Vec::new() } else { name.map(name_tests).unwrap_or_default() },
            text: contains.map(|text| TextTest::new(text.trim_end_matches('\n'))),
            max,
            per_file: if one_file { max } else { LINES_PER_FILE },
            out: Vec::new(),
            results: 0,
            scanned: 0,
            named: 0,
            unread: 0,
        };
        if one_file {
            search.file(&root);
        } else {
            search.folder(&root);
        }

        // "No matches" is taken as a fact about the code, so it says what was
        // looked at.
        if search.results == 0 {
            search.out.push(match (name, contains) {
                (Some(name), Some(_)) if search.named == 0 && !one_file => {
                    format!("No matches under {raw}: no file there is named like `{name}`, so no text was searched.")
                }
                (_, Some(_)) => {
                    let files = search.named - search.unread;
                    format!("No matches under {raw} ({files} file{} searched).", if files == 1 { "" } else { "s" })
                }
                _ => {
                    let files = search.scanned;
                    format!("No matches under {raw} ({files} file name{} checked).", if files == 1 { "" } else { "s" })
                }
            });
        }
        if search.unread > 0 {
            search.out.push(format!("… [{} files over 2 MB not searched]", search.unread));
        }
        if search.scanned > FILE_SCAN_CAP {
            search.out.push(format!("… [scan capped at {FILE_SCAN_CAP} files: search a smaller folder]"));
        } else if search.results >= max {
            search.out.push(format!("… [stopped at {max} results; there may be more]"));
        }
        ToolResult::ok(search.out.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::testing::temp_dir;

    fn project(label: &str, files: &[(&str, &str)]) -> SearchFiles {
        let ctx = Ctx::new(&temp_dir(label), false);
        for (path, text) in files {
            let path = ctx.cwd.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        SearchFiles(ctx)
    }

    fn found(s: &SearchFiles, args: Value) -> String {
        let r = s.run(&args);
        assert!(r.ok, "{}", r.text);
        r.text
    }

    #[test]
    fn finds_by_name_and_content_and_skips_dependency_folders() {
        let s = project(
            "search",
            &[
                ("src/deep/net.rs", "one\n    use URLSession here\n"),
                ("src/other.rs", "nothing"),
                ("node_modules/lib/net.rs", "urlsession"),
            ],
        );
        assert_eq!(
            found(&s, json!({ "directory": ".", "name": ".RS", "contains": "urlsession" })),
            "src/deep/net.rs\n  2: use URLSession here"
        );
        assert_eq!(found(&s, json!({ "directory": ".", "name": "net" })), "src/deep/net.rs");
        assert_eq!(found(&s, json!({ "directory": ".", "name": "zzz" })), "No matches under . (2 file names checked).");
        assert!(!s.run(&json!({ "directory": "." })).ok);
        assert!(!s.run(&json!({ "directory": "gone", "contains": "x" })).ok);
    }

    #[test]
    fn globs_in_the_name_are_globs() {
        let s = project(
            "search-glob",
            &[("src/a.rs", "run_one"), ("src/cli/b.rs", "run_one"), ("src/c.rst", "run_one"), ("app/[id].tsx", "x"), ("app/d.ts", "x")],
        );
        let names = |dir: &str, name: &str| found(&s, json!({ "directory": dir, "name": name }));
        assert_eq!(names("src", "*.rs"), "src/a.rs\nsrc/cli/b.rs");
        assert_eq!(names(".", "src/*.rs"), "src/a.rs");
        assert_eq!(names(".", "src/**/*.rs"), "src/a.rs\nsrc/cli/b.rs");
        assert_eq!(names("src", "**/*.rs"), "src/a.rs\nsrc/cli/b.rs");
        assert_eq!(names(".", "*.{ts,tsx}"), "app/[id].tsx\napp/d.ts");
        assert_eq!(names(".", "?.ts|a.rs"), "app/d.ts\nsrc/a.rs");
        assert_eq!(names(".", "[id]*"), "app/[id].tsx");
        assert_eq!(names(".", "cli/b"), "src/cli/b.rs");
        assert_eq!(
            found(&s, json!({ "directory": "src", "name": "*.rs", "contains": "run_one" })),
            "src/a.rs\n  1: run_one\nsrc/cli/b.rs\n  1: run_one"
        );
    }

    #[test]
    fn a_pattern_is_a_pattern_and_code_is_code() {
        let fits = |text: &str, line: &str| TextTest::new(text).find(line).is_some();
        assert!(fits("run_one|Outcome::", "x = Outcome::Done"));
        assert!(fits("run_one\\|other", "fn run_one()"));
        assert!(fits("fn\\s+run_\\w+\\(", "pub fn  run_one(s)"));
        assert!(fits("fn .*one", "fn run_one"));
        assert!(fits("^use ", "use std") && !fits("^use ", "  // use it"));
        // Not patterns, though they hold a pattern's signs.
        assert!(fits("foo(", "foo(1)") && !fits("a.b", "axb"));
        assert!(fits("|x|", "map(|x| x + 1)") && !fits("|x|", "no closure"));
        assert!(fits("a || b", "if a || b {") && !fits("a || b", "if a {"));
        assert!(fits("arr[0]", "arr[0] = 1") && !fits("arr[0]", "arr0"));
        assert!(fits("ÉCOLE", "une école"));
    }

    #[test]
    fn one_file_can_be_searched_and_a_name_does_not_get_in_the_way() {
        let s = project("search-file", &[("src/a.rs", "x\nrun_one\n"), ("src/b.rs", "run_one")]);
        assert_eq!(found(&s, json!({ "directory": "src/a.rs", "contains": "run_one", "name": "*.py" })), "src/a.rs\n  2: run_one");
        assert_eq!(found(&s, json!({ "directory": "src/a.rs", "contains": "zzz" })), "No matches under src/a.rs (1 file searched).");
    }

    #[test]
    fn no_matches_says_what_was_searched() {
        let s = project("search-none", &[("a.rs", "x"), ("b.rs", "y")]);
        assert_eq!(found(&s, json!({ "directory": ".", "contains": "zzz" })), "No matches under . (2 files searched).");
        let none = found(&s, json!({ "directory": ".", "name": "*.py", "contains": "x" }));
        assert!(none.contains("no file there is named like `*.py`"), "{none}");
        assert!(!s.run(&json!({ "directory": ".", "contains": "a\nb" })).ok, "never a false no");
    }

    #[test]
    fn many_matches_are_cut_and_counted() {
        let s = project("search-many", &[("a.txt", &"hit\n".repeat(50)), ("b.txt", "hit\n")]);
        let all = found(&s, json!({ "directory": ".", "contains": "hit" }));
        assert!(all.contains("  20: hit\n  (+30 more matching lines in this file)\nb.txt\n  1: hit"), "{all}");
        let file = found(&s, json!({ "directory": "a.txt", "contains": "hit" }));
        assert!(file.ends_with("  50: hit"), "{file}");
        let few = found(&s, json!({ "directory": ".", "contains": "hit", "max_results": 2 }));
        assert!(few.ends_with("… [stopped at 2 results; there may be more]") && !few.contains("b.txt"), "{few}");
    }

    #[test]
    fn a_long_line_is_cut_around_its_match() {
        let line = format!("{}é needle {}", "a".repeat(5_000), "b".repeat(5_000));
        let at = TextTest::new("needle").find(&line).unwrap();
        let shown = shown_line(&line, at);
        assert!(shown.contains("needle") && shown.chars().count() <= LINE_WIDTH + 2, "{shown}");
    }

    #[test]
    fn keys_and_the_talk_room_are_not_shown() {
        let s = project(
            "search-keys",
            &[(".env", "API_KEY=secret123"), (".env.example", "API_KEY="), (".rak/talk/m.txt", "API_KEY in the room")],
        );
        let r = found(&s, json!({ "directory": ".", "contains": "api_key" }));
        assert!(r.contains(".env\n  (1 matching lines, not shown") && r.contains(".env.example\n  1: API_KEY="), "{r}");
        assert!(!r.contains("secret123") && !r.contains("room"), "{r}");
    }
}
