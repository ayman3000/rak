//! The tools the model can call, and what they share: where the project is,
//! which paths are allowed, and which files this run has already seen.

pub mod chats;
pub mod fetch;
pub mod fs;
pub mod image;
pub mod map;
pub mod patch;
pub mod shell;
pub mod todo;
pub mod user;
pub mod verify;
pub mod web;

use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

/// A tool's success text, with a note after it when there is one.
pub fn with_note(done: String, note: Option<String>) -> String {
    match note {
        Some(note) => format!("{done}\n{note}"),
        None => done,
    }
}

/// The phrase the CLI looks for in a tool's result to tell the person.
pub const EXISTING_TEST_NOTE: &str = "is a test that existed before this request";

/// Pure — unit-tested. Whether a path (relative to the project) is a test
/// file by the usual conventions: a tests/test/__tests__/spec folder on the
/// way, or a test file name.
pub fn is_test_path(relative: &Path) -> bool {
    if relative.is_absolute() {
        return false;
    }
    const DIRS: [&str; 4] = ["tests", "test", "__tests__", "spec"];
    const JS: [&str; 6] = ["js", "ts", "jsx", "tsx", "mjs", "cjs"];
    let in_test_dir =
        relative.parent().is_some_and(|dir| dir.components().any(|c| DIRS.contains(&c.as_os_str().to_string_lossy().as_ref())));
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

pub struct ToolResult {
    pub ok: bool,
    pub text: String,
    /// An image for the model to look at (view_image).
    pub image: Option<Image>,
}

/// An image, base64-encoded, with its media type ("image/png").
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub media_type: String,
    pub data: String,
}

impl Image {
    /// The image as a data URL, the form chat-completions servers take.
    pub fn data_url(&self) -> String {
        format!("data:{};base64,{}", self.media_type, self.data)
    }
}

impl ToolResult {
    pub fn ok(text: impl Into<String>) -> Self {
        ToolResult { ok: true, text: text.into(), image: None }
    }
    pub fn err(text: impl Into<String>) -> Self {
        ToolResult { ok: false, text: text.into(), image: None }
    }
}

pub trait Tool {
    fn name(&self) -> &str;
    fn description(&self) -> &str;
    /// JSON Schema for the arguments.
    fn parameters(&self) -> Value;
    /// True for tools that change files or run commands.
    fn needs_approval(&self) -> bool {
        false
    }
    /// Whether this call needs a yes; most tools answer the same for every
    /// call (use_engine asks only when its engine must be downloaded).
    fn needs_approval_for(&self, _args: &Value) -> bool {
        self.needs_approval()
    }
    fn run(&self, args: &Value) -> ToolResult;
    /// True when several calls of this tool from one reply should go to
    /// `run_together` (delegate's helpers run in parallel).
    fn runs_together(&self) -> bool {
        false
    }
    /// Several calls from one reply, one result each, in order.
    fn run_together(&self, calls: &[Value]) -> Vec<ToolResult> {
        calls.iter().map(|args| self.run(args)).collect()
    }
}

/// The tool in the shape chat-completions servers expect.
pub fn definition(tool: &dyn Tool) -> Value {
    json!({
        "type": "function",
        "function": { "name": tool.name(), "description": tool.description(), "parameters": tool.parameters() }
    })
}

/// The standard set. Read-only leaves out everything that changes the machine.
pub fn core_tools(ctx: &Arc<Ctx>, read_only: bool) -> Vec<Box<dyn Tool>> {
    let mut tools: Vec<Box<dyn Tool>> = reading_tools(ctx).into_iter().map(|t| t as Box<dyn Tool>).collect();
    if !read_only {
        tools.push(Box::new(fs::WriteFile(ctx.clone())));
        tools.push(Box::new(fs::EditFile(ctx.clone())));
        tools.push(Box::new(patch::ApplyPatch(ctx.clone())));
        tools.push(Box::new(shell::RunShell::new(ctx.clone())));
    }
    tools
}

/// The tools that only read, in a form that can move to another thread
/// (delegate's helpers run on their own).
pub fn reading_tools(ctx: &Arc<Ctx>) -> Vec<Box<dyn Tool + Send>> {
    vec![
        Box::new(fs::ListDir(ctx.clone())),
        Box::new(fs::SearchFiles(ctx.clone())),
        Box::new(map::CodeMap(ctx.clone())),
        Box::new(fs::ReadFile(ctx.clone())),
        Box::new(fetch::FetchUrl::new()),
    ]
}

/// Shared by every tool in one run.
pub struct Ctx {
    /// The project folder, symlinks resolved. Relative paths resolve here.
    pub cwd: PathBuf,
    /// False: file tools only reach inside `cwd` and the folders in `extra`.
    pub any_path: bool,
    /// Folders the person added for this run (`/add-dir`, `--add-dir`),
    /// symlinks resolved. Only the person adds one; no tool does.
    extra: Mutex<Vec<PathBuf>>,
    /// Files read or written in this run, with their modification time then.
    seen: Mutex<HashMap<PathBuf, Option<SystemTime>>>,
    /// Set by Ctrl-C: a running command is killed and the request ends.
    pub stop: crate::interrupt::Stop,
    /// Commands run_shell started in the background (servers), for /jobs.
    pub jobs: shell::Jobs,
    /// A writing helper's lane: when set, edits reach only these paths
    /// (reads still reach the whole project).
    pub write_limit: Option<Vec<PathBuf>>,
    /// The files each request wrote, as they were before: for /undo.
    pub undo: Arc<Mutex<crate::undo::Journal>>,
    /// In a small window: the most characters one tool result may hold
    /// (0 = no cap). Shared with helpers' contexts, so a change reaches them.
    result_cap: Arc<AtomicUsize>,
}

/// The largest window that counts as small, in tokens.
const SMALL_WINDOW: usize = 16_384;

/// A tool result's cap in a small window: a quarter of it, at 3 characters a
/// token. None for any larger window: tools behave as they always have.
pub fn small_window_cap(window: usize) -> Option<usize> {
    (window <= SMALL_WINDOW).then(|| window * 3 / 4)
}

impl Ctx {
    pub fn new(cwd: &Path, any_path: bool) -> Arc<Self> {
        Arc::new(Ctx {
            cwd: real_path(cwd),
            any_path,
            extra: Mutex::new(Vec::new()),
            seen: Mutex::new(HashMap::new()),
            stop: Default::default(),
            jobs: Default::default(),
            write_limit: None,
            undo: Default::default(),
            result_cap: Default::default(),
        })
    }

    /// Set (or clear) the cap on one tool result's characters.
    pub fn set_result_cap(&self, cap: Option<usize>) {
        self.result_cap.store(cap.unwrap_or(0), Ordering::Relaxed);
    }

    /// The cap on one tool result's characters, when one is set.
    pub fn result_cap(&self) -> Option<usize> {
        Some(self.result_cap.load(Ordering::Relaxed)).filter(|&n| n > 0)
    }

    /// `default`, or the cap when one is set and lower.
    pub fn result_limit(&self, default: usize) -> usize {
        self.result_cap().map_or(default, |c| c.min(default))
    }

    /// A copy of this context whose edits reach only `paths` (a writing
    /// helper's lane). Each path is resolved like any other.
    pub fn limited_to(&self, paths: &[String]) -> Arc<Self> {
        Arc::new(Ctx {
            cwd: self.cwd.clone(),
            any_path: self.any_path,
            extra: Mutex::new(self.extra_folders()),
            seen: Mutex::new(HashMap::new()),
            stop: self.stop.clone(),
            jobs: Default::default(),
            // Real paths, so the sandbox's rules (which see real paths) match them.
            write_limit: Some(paths.iter().map(|p| real_path(&self.resolve(p))).collect()),
            // A helper's writes are the request's, undone with it.
            undo: self.undo.clone(),
            result_cap: self.result_cap.clone(),
        })
    }

    /// Why this path may not be written, or None when it may: the reading
    /// rules plus a writing helper's lane.
    pub fn write_block_reason(&self, path: &Path) -> Option<String> {
        if let Some(why) = self.block_reason(path) {
            return Some(why);
        }
        let lane = self.write_limit.as_ref()?;
        // Only where the write really lands counts, so a link can't lead out.
        let real = landing_path(path);
        if lane.iter().any(|p| real.starts_with(real_path(p))) {
            return None;
        }
        let list: Vec<String> = lane.iter().map(|p| p.display().to_string()).collect();
        Some(format!(
            "it is outside this helper's assigned paths ({}). Leave it alone and say in your answer what change it needs",
            list.join(", ")
        ))
    }

    /// `~` expanded, relative paths joined to the project folder, `.` and `..`
    /// folded away.
    pub fn resolve(&self, raw: &str) -> PathBuf {
        let expanded = if raw == "~" {
            home()
        } else if let Some(rest) = raw.strip_prefix("~/") {
            home().join(rest)
        } else {
            PathBuf::from(raw)
        };
        let joined = if expanded.is_absolute() { expanded } else { self.cwd.join(expanded) };
        normalize(&joined)
    }

    /// Why this path may not be touched, or None when it may. Symlinks are
    /// resolved first, so a link inside the project that points outside it is
    /// treated as outside.
    pub fn block_reason(&self, path: &Path) -> Option<String> {
        let real = real_path(path);
        // The room of agents in talk mode: only rak writes there.
        if real.starts_with(self.cwd.join(".rak").join("talk")) {
            return Some(
                "it is in .rak/talk, the room where agents in this folder leave each other messages. Only rak reads and writes \
                 there: use send_message and wait_message when you have them, and leave the folder alone."
                    .to_string(),
            );
        }
        if self.any_path || real.starts_with(&self.cwd) || self.extra.lock().unwrap().iter().any(|folder| real.starts_with(folder)) {
            return None;
        }
        if let Some(why) = never_reason(&real, &secret_folders(&real_path(&home()))) {
            return Some(why);
        }
        // Said so the model stops here: going round it (a shell command, a
        // copy inside the project) is not what the person asked for.
        Some(format!(
            "it is outside the project folder {}. Only the user can allow another folder: stop, and tell them in one or two \
             lines to type /add-dir PATH in the chat (or start rak with --add-dir PATH). Do not work around this.",
            self.cwd.display()
        ))
    }

    /// The folders added to this run, as they were resolved.
    pub fn extra_folders(&self) -> Vec<PathBuf> {
        self.extra.lock().unwrap().clone()
    }

    /// Lets the file tools reach this folder too, for this run. `protected`:
    /// places never opened this way (where rak keeps its keys). The folder as
    /// resolved comes back, to show the person what they opened.
    pub fn add_folder(&self, raw: &str, protected: &[PathBuf]) -> Result<PathBuf, String> {
        let typed = self.resolve(raw.trim());
        let real = std::fs::canonicalize(&typed).map_err(|_| format!("{} is not a folder that exists", typed.display()))?;
        if !real.is_dir() {
            return Err(format!("{} is a file, not a folder", real.display()));
        }
        if real.starts_with(&self.cwd) {
            return Err(format!("{} is inside the project already", real.display()));
        }
        let mut never: Vec<PathBuf> = protected.iter().map(|p| real_path(p)).collect();
        never.extend(secret_folders(&real_path(&home())));
        if let Some(why) = refuse_folder(&real, &never) {
            return Err(why);
        }
        let mut extra = self.extra.lock().unwrap();
        if !extra.contains(&real) {
            extra.push(real.clone());
        }
        Ok(real)
    }

    /// Before a tool changes `path`: kept for /undo.
    pub fn about_to_write(&self, path: &Path) {
        self.undo.lock().unwrap().before_write(path);
    }

    /// After a tool changed `path`.
    pub fn wrote(&self, path: &Path) {
        self.note_seen(path);
        self.undo.lock().unwrap().after_write(path);
    }

    /// `path` relative to the project folder, however it is spelled (a
    /// symlinked spelling is resolved like the folder itself); `None` when it
    /// is not inside the project.
    pub fn relative(&self, path: &Path) -> Option<PathBuf> {
        relative_to_project(path, &self.cwd)
    }

    /// After a successful write: a reminder for the model when `path` is a
    /// test that existed before this request. Never blocks anything.
    pub fn existing_test_note(&self, path: &Path) -> Option<String> {
        let relative = self.relative(path)?;
        (is_test_path(&relative) && self.undo.lock().unwrap().existed_before(path)).then(|| {
            format!(
                "Note: {} {EXISTING_TEST_NOTE}. If it fails because of your change, fix your code, not the test — \
                 unless the request asks you to change this test, or the test is wrong (then say so in your answer).",
                relative.display()
            )
        })
    }

    pub fn note_seen(&self, path: &Path) {
        self.seen.lock().unwrap().insert(path.to_path_buf(), modified(path));
    }

    /// Set when the file changed on disk after this run last read or wrote it:
    /// overwriting it now would throw that change away.
    pub fn stale_reason(&self, path: &Path) -> Option<String> {
        let seen = self.seen.lock().unwrap();
        let then = seen.get(path)?;
        (*then != modified(path)).then(|| "it changed on disk since you last read it".to_string())
    }
}

fn modified(path: &Path) -> Option<SystemTime> {
    std::fs::metadata(path).and_then(|m| m.modified()).ok()
}

fn home() -> PathBuf {
    std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"))
}

/// Where keys and credentials usually live under a home folder.
fn secret_folders(home: &Path) -> Vec<PathBuf> {
    [".ssh", ".gnupg", ".aws", ".kube", ".docker", ".config/rak"].iter().map(|name| home.join(name)).collect()
}

/// Pure — unit-tested. What the model is told about a path inside a place
/// where keys live, or None for any other path. /add-dir refuses these
/// folders, so the model must not send the person to it; for rak's own
/// folder it is pointed at the tool that reads earlier chats.
pub fn never_reason(path: &Path, never: &[PathBuf]) -> Option<String> {
    let secret = never.iter().find(|secret| path.starts_with(secret))?;
    let chats =
        if secret.ends_with(".config/rak") { " For this project's earlier chats, use the past_chats tool when you have it." } else { "" };
    Some(format!(
        "it is in {}, where keys are kept. This folder is never opened, and /add-dir does not open it either: do not ask the user to add it, and do not work around this. Say in one line that you can't read it.{chats}",
        secret.display()
    ))
}

/// Pure — unit-tested. Why a folder is never added, or None when it may be:
/// the disk's root, and any folder that holds, is, or is inside a place
/// where keys live. So the home folder itself is refused (it holds ~/.ssh),
/// and a project under it is not.
pub fn refuse_folder(folder: &Path, never: &[PathBuf]) -> Option<String> {
    if folder.parent().is_none() {
        return Some("the whole disk is never added; name the folder you mean".to_string());
    }
    let secret = never.iter().find(|secret| folder.starts_with(secret) || secret.starts_with(folder))?;
    Some(if folder.starts_with(secret) {
        format!("{} is where keys are kept; it is never added", secret.display())
    } else {
        format!("{} holds {}, where keys are kept; name a folder inside it instead", folder.display(), secret.display())
    })
}

/// Folds `.` and `..` without touching the disk.
pub fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// The path with symlinks resolved. The path may not exist yet (a file about
/// to be written): the deepest folder that does exist is resolved and the rest
/// is kept as written.
/// Where writing `path` really lands: `real_path`, except that a final link
/// is followed even when its target doesn't exist yet (writing it would
/// create the target). A chain of links is followed a few steps.
fn landing_path(path: &Path) -> PathBuf {
    let mut path = normalize(path);
    for _ in 0..8 {
        let is_link = std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_symlink());
        let Some(target) = is_link.then(|| std::fs::read_link(&path).ok()).flatten() else { break };
        path = normalize(&path.parent().map(|parent| parent.join(&target)).unwrap_or(target));
    }
    real_path(&path)
}

/// `path` relative to `cwd` (already symlink-resolved): by prefix, else by
/// the path's own real location; `None` when it is outside `cwd`.
pub fn relative_to_project(path: &Path, cwd: &Path) -> Option<PathBuf> {
    if let Ok(inside) = path.strip_prefix(cwd) {
        return Some(inside.to_path_buf());
    }
    real_path(path).strip_prefix(cwd).ok().map(Path::to_path_buf)
}

pub fn real_path(path: &Path) -> PathBuf {
    let path = normalize(path);
    let mut existing = path.as_path();
    let mut tail: Vec<&std::ffi::OsStr> = Vec::new();
    loop {
        if let Ok(real) = std::fs::canonicalize(existing) {
            return tail.iter().rev().fold(real, |acc, part| acc.join(part));
        }
        match (existing.parent(), existing.file_name()) {
            (Some(parent), Some(name)) => {
                tail.push(name);
                existing = parent;
            }
            _ => return path,
        }
    }
}

// Argument readers. Models send numbers as strings and booleans as words often
// enough that the tools accept both.

pub fn str_arg<'a>(args: &'a Value, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str)
}

pub fn int_arg(args: &Value, key: &str) -> Option<i64> {
    match args.get(key)? {
        Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f as i64)),
        Value::String(s) => s.trim().parse().ok(),
        _ => None,
    }
}

pub fn bool_arg(args: &Value, key: &str) -> Option<bool> {
    match args.get(key)? {
        Value::Bool(b) => Some(*b),
        Value::String(s) => match s.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" => Some(true),
            "false" | "no" | "0" => Some(false),
            _ => None,
        },
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod testing {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    static NEXT: AtomicU32 = AtomicU32::new(0);

    /// A fresh empty folder for one test.
    pub fn temp_dir(label: &str) -> PathBuf {
        let n = NEXT.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("rak-test-{}-{label}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        super::real_path(&dir)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_files_are_known_by_their_path() {
        use std::path::Path;
        for yes in [
            "tests/test_cli.py",
            "tests/helpers.py",
            "test/a.rb",
            "src/__tests__/x.js",
            "spec/models/user_spec.rb",
            "tests/fixtures/data.json",
            "test_report.py",
            "lib/report_test.py",
            "conftest.py",
            "pkg/x_test.go",
            "web/app.test.ts",
            "web/app.spec.tsx",
            "src/LoanTest.java",
            "src/LoanTests.kt",
            "Sources/AppTests.swift",
            "lib/a_test.rb",
            "src/CartTest.php",
        ] {
            assert!(is_test_path(Path::new(yes)), "{yes}");
        }
        for no in [
            "src/main.rs",
            "library/cli.py",
            "docs/test-plan.md",
            "contest.py",
            "latest.py",
            "src/testing.rs",
            "attest/a.py",
            "web/app.ts",
            "src/Latest.java",
            "README.md",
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

    #[test]
    fn a_project_reached_through_a_symlink_still_gets_the_note() {
        let real = testing::temp_dir("link-real");
        let link = real.with_file_name(format!("{}-link", real.file_name().unwrap().to_string_lossy()));
        std::os::unix::fs::symlink(&real, &link).unwrap();
        std::fs::create_dir_all(real.join("tests")).unwrap();
        std::fs::write(real.join("tests/test_old.py"), "x = 1\n").unwrap();
        let ctx = Ctx::new(&link, false);
        ctx.undo.lock().unwrap().begin("a request");
        for spelled in [link.join("tests/test_old.py"), real.join("tests/test_old.py")] {
            let path = ctx.resolve(spelled.to_str().unwrap());
            ctx.about_to_write(&path);
            std::fs::write(&path, "changed\n").unwrap();
            ctx.wrote(&path);
            let note = ctx.existing_test_note(&path).unwrap_or_default();
            assert!(note.starts_with("Note: tests/test_old.py is a test"), "{spelled:?}: {note}");
        }
        let listed = ctx.undo.lock().unwrap().existing_tests_edited(&ctx.cwd);
        assert!(!listed.is_empty() && listed.iter().all(|p| p == "tests/test_old.py"), "{listed:?}");
        std::fs::remove_file(&link).unwrap();
    }

    #[test]
    fn an_ancestor_folder_named_test_does_not_make_a_project_file_a_test() {
        let root = testing::temp_dir("ancestor");
        let project = root.join("test/proj");
        std::fs::create_dir_all(project.join("src")).unwrap();
        std::fs::write(project.join("src/app.py"), "x = 1\n").unwrap();
        let ctx = Ctx::new(&project, false);
        ctx.undo.lock().unwrap().begin("a request");
        let app = ctx.resolve(project.join("src/app.py").to_str().unwrap());
        ctx.about_to_write(&app);
        ctx.wrote(&app);
        assert!(ctx.existing_test_note(&app).is_none());
        assert!(ctx.undo.lock().unwrap().existing_tests_edited(&ctx.cwd).is_empty());
    }

    #[test]
    fn a_path_outside_the_project_never_gets_the_note() {
        let root = testing::temp_dir("outside");
        let project = root.join("proj");
        std::fs::create_dir_all(&project).unwrap();
        std::fs::create_dir_all(root.join("other/tests")).unwrap();
        std::fs::write(root.join("other/tests/test_x.py"), "x = 1\n").unwrap();
        let ctx = Ctx::new(&project, true);
        ctx.undo.lock().unwrap().begin("a request");
        let outside = ctx.resolve(root.join("other/tests/test_x.py").to_str().unwrap());
        ctx.about_to_write(&outside);
        ctx.wrote(&outside);
        assert!(ctx.existing_test_note(&outside).is_none());
        assert!(ctx.undo.lock().unwrap().existing_tests_edited(&ctx.cwd).is_empty());
    }

    #[test]
    fn an_absolute_path_is_never_a_test_path() {
        assert!(!is_test_path(Path::new("/Users/me/test/proj/src/app.py")));
        assert!(!is_test_path(Path::new("/proj/tests/test_a.py")));
    }

    #[test]
    fn relative_paths_resolve_in_the_project_and_dots_fold() {
        let dir = testing::temp_dir("resolve");
        let ctx = Ctx::new(&dir, false);
        assert_eq!(ctx.resolve("a/./b/../c.txt"), dir.join("a/c.txt"));
        assert_eq!(ctx.resolve(dir.join("x").to_str().unwrap()), dir.join("x"));
    }

    #[test]
    fn paths_outside_the_project_are_blocked_unless_allowed() {
        let dir = testing::temp_dir("policy");
        let ctx = Ctx::new(&dir, false);
        assert!(ctx.block_reason(&ctx.resolve("inside/new.txt")).is_none());
        assert!(ctx.block_reason(&ctx.resolve("../elsewhere.txt")).is_some());
        assert!(Ctx::new(&dir, true).block_reason(&ctx.resolve("../elsewhere.txt")).is_none());
    }

    #[test]
    fn a_folder_the_person_adds_is_reachable_and_nothing_else_is() {
        let dir = testing::temp_dir("add-project");
        let other = testing::temp_dir("add-other");
        let third = testing::temp_dir("add-third");
        std::fs::write(other.join("a.txt"), "x").unwrap();
        let ctx = Ctx::new(&dir, false);
        let inside = other.join("src/new.rs");
        let why = ctx.block_reason(&inside).unwrap();
        assert!(why.contains("outside the project") && why.contains("/add-dir") && why.contains("stop"), "{why}");
        assert_eq!(ctx.add_folder(other.to_str().unwrap(), &[]).unwrap(), other);
        assert!(ctx.block_reason(&inside).is_none(), "a new file in the added folder");
        assert!(ctx.block_reason(&third.join("x")).is_some(), "only that folder was added");
        assert!(ctx.block_reason(&other.parent().unwrap().join("sibling.txt")).is_some(), "not its parent");
        assert_eq!(ctx.extra_folders(), std::slice::from_ref(&other));
        ctx.add_folder(other.to_str().unwrap(), &[]).unwrap();
        assert_eq!(ctx.extra_folders().len(), 1, "adding it twice keeps one");
        // What is refused: a file, a folder that is not there, one inside the project, a protected one.
        assert!(ctx.add_folder(other.join("a.txt").to_str().unwrap(), &[]).unwrap_err().contains("a file"));
        assert!(ctx.add_folder(other.join("nope").to_str().unwrap(), &[]).unwrap_err().contains("not a folder that exists"));
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        assert!(ctx.add_folder("sub", &[]).unwrap_err().contains("inside the project"));
        assert!(ctx.add_folder(third.to_str().unwrap(), &[third.join("keys")]).unwrap_err().contains("holds"));
        assert_eq!(ctx.extra_folders().len(), 1);
    }

    #[test]
    fn the_disk_the_home_folder_and_where_keys_live_are_never_added() {
        let home = Path::new("/Users/me");
        let never = secret_folders(home);
        assert!(refuse_folder(Path::new("/"), &never).unwrap().contains("whole disk"));
        assert!(refuse_folder(home, &never).unwrap().contains("holds /Users/me/.ssh"));
        assert!(refuse_folder(Path::new("/Users"), &never).is_some(), "a folder above the home folder holds it too");
        assert!(refuse_folder(&home.join(".ssh"), &never).unwrap().contains("never added"));
        assert!(refuse_folder(&home.join(".ssh/keys"), &never).is_some());
        assert!(refuse_folder(&home.join(".config"), &never).unwrap().contains(".config/rak"));
        assert!(refuse_folder(&home.join(".config/rak/sessions"), &never).is_some());
        assert_eq!(refuse_folder(&home.join("projects/shell-coach"), &never), None);
        assert_eq!(refuse_folder(&home.join("projects"), &never), None);
        assert_eq!(refuse_folder(Path::new("/tmp/work"), &never), None);
    }

    #[test]
    fn the_room_of_agents_is_closed_to_the_file_tools() {
        let dir = testing::temp_dir("room-closed");
        for any_path in [false, true] {
            let ctx = Ctx::new(&dir, any_path);
            for inside in [".rak/talk", ".rak/talk/talk.md", ".rak/talk/msg/000001.json", ".rak/talk/here/A.json"] {
                let why = ctx.block_reason(&ctx.resolve(inside)).unwrap_or_else(|| panic!("{inside} was open (any_path {any_path})"));
                assert!(why.contains("send_message") && why.contains("wait_message"), "{why}");
            }
            // The rest of .rak, and a file that only looks alike, stay as they were.
            assert_eq!(ctx.block_reason(&ctx.resolve(".rak/model")), None);
            assert_eq!(ctx.block_reason(&ctx.resolve(".rak/talking.md")), None);
            assert_eq!(ctx.block_reason(&ctx.resolve("talk/notes.md")), None);
        }
    }

    #[test]
    fn a_path_where_keys_live_is_never_sent_to_add_dir() {
        let home = Path::new("/Users/me");
        let never = secret_folders(home);
        for name in [".ssh/id_ed25519", ".gnupg/x", ".aws/credentials", ".kube/config", ".docker/config.json"] {
            let why = never_reason(&home.join(name), &never).unwrap();
            assert!(why.contains("never opened") && why.contains("do not ask"), "{why}");
            assert!(!why.contains("past_chats"), "{why}");
        }
        let why = never_reason(&home.join(".config/rak/sessions/rak-1/chat.json"), &never).unwrap();
        assert!(why.contains("/Users/me/.config/rak,") && why.contains("past_chats"), "{why}");
        assert_eq!(never_reason(&home.join("projects/other/file.txt"), &never), None);
        assert_eq!(never_reason(&home.join(".config/other"), &never), None);
        assert_eq!(never_reason(home, &never), None, "the home folder itself gets the usual message");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_to_an_added_folder_is_shown_as_where_it_leads() {
        let dir = testing::temp_dir("add-link");
        let target = testing::temp_dir("add-link-target");
        std::os::unix::fs::symlink(&target, dir.parent().unwrap().join(format!("{}-link", dir.file_name().unwrap().to_string_lossy())))
            .unwrap();
        let ctx = Ctx::new(&dir, false);
        let link = format!("../{}-link", dir.file_name().unwrap().to_string_lossy());
        assert_eq!(ctx.add_folder(&link, &[]).unwrap(), target, "the person sees the real folder, not the link");
    }

    #[cfg(unix)]
    #[test]
    fn a_link_that_leaves_the_project_counts_as_outside() {
        let dir = testing::temp_dir("link");
        let outside = testing::temp_dir("link-target");
        std::os::unix::fs::symlink(&outside, dir.join("escape")).unwrap();
        let ctx = Ctx::new(&dir, false);
        assert!(ctx.block_reason(&ctx.resolve("escape/secret.txt")).is_some());
    }

    #[test]
    fn arguments_are_read_from_numbers_or_strings() {
        let args = json!({ "a": 5, "b": "12", "c": "true", "d": false });
        assert_eq!(int_arg(&args, "a"), Some(5));
        assert_eq!(int_arg(&args, "b"), Some(12));
        assert_eq!(bool_arg(&args, "c"), Some(true));
        assert_eq!(bool_arg(&args, "d"), Some(false));
        assert_eq!(int_arg(&args, "missing"), None);
    }
}

#[cfg(test)]
mod sizes {
    #[test]
    #[ignore]
    fn print_definition_sizes() {
        let ctx = super::Ctx::new(&super::testing::temp_dir("sizes"), false);
        let mut tools = super::core_tools(&ctx, false);
        tools.push(Box::new(crate::memory::Remember { project_file: "a".into(), user_file: None }));
        tools.push(Box::new(crate::routines::SaveRoutine { project: "a".into(), user: None }));
        for t in &tools {
            println!("{:>6} {}", super::definition(t.as_ref()).to_string().len(), t.name());
        }
    }

    #[test]
    fn the_result_cap_follows_the_window() {
        use super::small_window_cap;
        assert_eq!(small_window_cap(8_192), Some(6_144));
        assert_eq!(small_window_cap(16_384), Some(12_288));
        assert_eq!(small_window_cap(16_385), None);
        assert_eq!(small_window_cap(262_144), None);
    }

    #[test]
    fn a_helpers_context_shares_the_cap() {
        let ctx = super::Ctx::new(&super::testing::temp_dir("cap-share"), false);
        let helper = ctx.limited_to(&[]);
        assert_eq!(helper.result_cap(), None);
        ctx.set_result_cap(Some(6_144));
        assert_eq!(helper.result_cap(), Some(6_144));
        ctx.set_result_cap(None);
        assert_eq!(helper.result_cap(), None);
    }

    #[test]
    fn a_writing_helper_edits_only_its_lane_but_reads_everywhere() {
        let dir = std::env::temp_dir().join(format!("rak-lane-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("frontend")).unwrap();
        let ctx = crate::tools::Ctx::new(&dir, false).limited_to(&["frontend".to_string()]);
        assert!(ctx.write_block_reason(&ctx.resolve("frontend/app.js")).is_none());
        assert!(ctx.write_block_reason(&ctx.resolve("frontend/new/deep.js")).is_none(), "new files in the lane");
        let why = ctx.write_block_reason(&ctx.resolve("backend/api.rs")).unwrap();
        assert!(why.contains("assigned paths"), "{why}");
        assert!(ctx.block_reason(&ctx.resolve("backend/api.rs")).is_none(), "reading stays open");
        assert!(crate::tools::Ctx::new(&dir, false).write_block_reason(&ctx.resolve("backend/api.rs")).is_none(), "no lane: no limit");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_link_inside_the_lane_does_not_lead_out_of_it() {
        let dir = std::env::temp_dir().join(format!("rak-lane-link-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("frontend")).unwrap();
        std::fs::create_dir_all(dir.join("backend")).unwrap();
        std::os::unix::fs::symlink(dir.join("backend"), dir.join("frontend/to-backend")).unwrap();
        // A link to a file that doesn't exist yet: writing it would create the target.
        std::os::unix::fs::symlink(dir.join("backend/new.rs"), dir.join("frontend/dangling.rs")).unwrap();
        std::os::unix::fs::symlink(dir.join("frontend/real"), dir.join("frontend/inside")).unwrap();
        let ctx = crate::tools::Ctx::new(&dir, false).limited_to(&["frontend".to_string()]);
        for escape in ["frontend/to-backend/api.rs", "frontend/dangling.rs"] {
            assert!(ctx.write_block_reason(&ctx.resolve(escape)).is_some(), "{escape} led out of the lane");
        }
        assert!(ctx.write_block_reason(&ctx.resolve("frontend/inside")).is_none(), "a link that stays in the lane is fine");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
