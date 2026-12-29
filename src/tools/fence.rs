//! The fence: a command that runs without a person being asked (-y, /yes, an
//! "always" answer) may write only in the project, the folders added to it,
//! temporary folders, and the places build tools keep what they download.
//! The system refuses the rest (macOS's sandbox-exec, Linux's Landlock), so a
//! wrong `rm -rf` stays inside the project. Reading and the network are left
//! alone.
//!
//! It is there for mistakes, not for an attacker: a command can still ask a
//! program outside it (Docker, launchd, systemd) to write something. On Linux
//! it stops creating, changing, deleting and moving files; Landlock has no
//! say over a file's permissions or owner (`chmod`, `chown`).

use super::{home, real_path, secret_folders, Ctx, ToolResult};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

pub(crate) const SANDBOX: &str = "/usr/bin/sandbox-exec";

/// Starts the note a result carries when the fence may have stopped a write;
/// the chat looks for it to tell the person.
pub const STOPPED: &str = "(rak's fence:";
/// Starts the note that says a command ran with no fence around it.
pub const MISSING: &str = "(no fence:";

/// What build tools keep under the home folder and can fetch again. Not here
/// on purpose: anything that installs a program (`~/.cargo/bin`) or holds a
/// person's settings or keys (`~/.gradle/gradle.properties`, `~/.npmrc`).
const CACHES: [&str; 38] = [
    "Library/Caches",
    ".cache",
    ".npm",
    ".pnpm-store",
    "Library/pnpm/store",
    ".yarn/berry",
    ".bun/install/cache",
    ".node-gyp",
    ".rustup",
    "go/pkg",
    ".local/share/uv",
    ".local/share/pnpm/store",
    ".gradle/caches",
    ".gradle/daemon",
    ".gradle/native",
    ".gradle/wrapper",
    ".gradle/kotlin",
    ".gradle/notifications",
    ".gradle/workers",
    ".gradle/jdks",
    ".gradle/.tmp",
    ".m2/repository",
    ".konan",
    ".kotlin",
    ".nuget/packages",
    ".local/share/NuGet",
    ".dotnet",
    ".pub-cache",
    ".dartServer",
    ".dart-tool",
    ".flutter-devtools",
    ".gem",
    ".bundle/cache",
    ".composer/cache",
    ".swiftpm/cache",
    "Library/Developer/Xcode/DerivedData",
    "Library/Developer/CoreSimulator",
    "Library/Developer/XCTestDevices",
];

/// Cargo's own files; `bin` and the credentials beside them stay closed.
const CARGO: [&str; 6] = ["registry", "git", ".package-cache", ".package-cache-mutate", ".global-cache", ".global-cache-journal"];

/// Where a command nobody was asked about may write, real paths only.
pub fn writable(ctx: &Ctx) -> Vec<PathBuf> {
    writable_from(ctx, &real_path(&home()), &|name| std::env::var_os(name).map(PathBuf::from))
}

fn writable_from(ctx: &Ctx, home: &Path, env: &dyn Fn(&str) -> Option<PathBuf>) -> Vec<PathBuf> {
    let mut open = vec![ctx.cwd.clone()];
    open.extend(ctx.extra_folders());
    open.extend(repository_folders(&ctx.cwd, home));
    open.extend([
        PathBuf::from("/private/tmp"),
        PathBuf::from("/private/var/tmp"),
        PathBuf::from("/private/var/folders"),
        PathBuf::from("/tmp"),
        PathBuf::from("/var/tmp"),
        std::env::temp_dir(),
    ]);
    open.extend(CACHES.iter().map(|name| home.join(name)));
    let cargo = env("CARGO_HOME").unwrap_or_else(|| home.join(".cargo"));
    open.extend(CARGO.iter().map(|name| cargo.join(name)));
    // Flutter keeps its downloads inside its own folder, wherever that is.
    let flutter = env("PATH").and_then(|path| std::env::split_paths(&path).map(|dir| dir.join("flutter")).find(|f| f.is_file()));
    open.extend(flutter.and_then(|f| real_path(&f).parent().map(|bin| bin.join("cache"))));
    // The person's own choice of a cache folder; one that would open the
    // home folder or the disk is not taken.
    let moved = ["XDG_CACHE_HOME", "CARGO_TARGET_DIR", "RUSTUP_HOME", "GOMODCACHE", "GOCACHE", "UV_CACHE_DIR", "npm_config_cache"];
    open.extend(moved.iter().filter_map(|name| env(name)));
    let mut open: Vec<PathBuf> = open.iter().filter(|p| p.is_absolute()).map(|p| real_path(p)).collect();
    open.retain(|p| *p == ctx.cwd || !home.starts_with(p));
    let mut seen = std::collections::HashSet::new();
    open.retain(|p| seen.insert(p.clone()));
    open
}

/// A project that is part of a git repository above it (a package of a
/// monorepo, a linked worktree) needs that repository's own folder to commit,
/// and its shared build folders to build.
fn repository_folders(cwd: &Path, home: &Path) -> Vec<PathBuf> {
    let Some(root) = cwd.ancestors().find(|folder| folder.join(".git").exists()) else { return Vec::new() };
    let git = root.join(".git");
    let mut folders = Vec::new();
    if root != cwd && root != home {
        folders.extend([root.join("target"), root.join("node_modules")]);
    }
    if git.is_dir() {
        folders.push(git);
    } else if let Some(dir) = std::fs::read_to_string(&git).ok().and_then(|t| t.trim().strip_prefix("gitdir:").map(|d| root.join(d.trim())))
    {
        // Only a real git folder: it has a HEAD.
        if dir.join("HEAD").is_file() {
            if let Ok(common) = std::fs::read_to_string(dir.join("commondir")) {
                let common = dir.join(common.trim());
                if common.join("HEAD").is_file() {
                    folders.push(common);
                }
            }
            folders.push(dir);
        }
    }
    folders
}

/// Pure — unit-tested. The sandbox profile: everything allowed except writes
/// outside `writable` (None: no such limit), writes to where keys live
/// (`never`), and writes in `locked` other than `open`. Later rules win.
pub fn profile(writable: Option<&[PathBuf]>, never: &[PathBuf], locked: &[PathBuf], open: &[PathBuf]) -> String {
    let list = |paths: &[PathBuf]| {
        let quote = |p: &Path| p.display().to_string().replace('\\', "\\\\").replace('"', "\\\"");
        paths.iter().map(|p| format!("(subpath \"{}\")", quote(p))).collect::<Vec<_>>().join(" ")
    };
    let mut text = "(version 1)\n(allow default)\n".to_string();
    if let Some(writable) = writable {
        // ps runs with raised rights, which a sandbox refuses unless told; it only reads.
        text.push_str("(allow process-exec* (literal \"/bin/ps\") (with no-sandbox))\n");
        text.push_str(&format!("(deny file-write*)\n(allow file-write* (subpath \"/dev\") {})\n", list(writable)));
        if !never.is_empty() {
            text.push_str(&format!("(deny file-write* {})\n", list(never)));
        }
    }
    if !locked.is_empty() {
        text.push_str(&format!("(deny file-write* {})\n", list(locked)));
    }
    if !open.is_empty() {
        text.push_str(&format!("(allow file-write* {})\n", list(open)));
    }
    text
}

/// The places where keys live, closed even when the project is the home
/// folder. A project that is inside one of them stays writable.
pub(crate) fn never(ctx: &Ctx) -> Vec<PathBuf> {
    secret_folders(&real_path(&home())).iter().map(|p| real_path(p)).filter(|secret| !ctx.cwd.starts_with(secret)).collect()
}

/// The profile for a command nobody was asked about, or None where there is
/// no fence: already inside a sandbox on macOS (it refuses a second), a Linux
/// kernel without Landlock, or another system.
pub fn for_command(ctx: &Ctx) -> Option<String> {
    works().then(|| fence(&writable(ctx), &never(ctx)))
}

/// The fence as text, in the form `command` takes here: a sandbox profile on
/// macOS, one writable path per line on Linux.
pub(crate) fn fence(writable: &[PathBuf], never: &[PathBuf]) -> String {
    #[cfg(target_os = "linux")]
    {
        let lines: Vec<String> = super::landlock::rules(writable, never).iter().filter_map(|p| p.to_str().map(str::to_string)).collect();
        lines.into_iter().filter(|line| !line.contains('\n')).collect::<Vec<_>>().join("\n")
    }
    #[cfg(not(target_os = "linux"))]
    profile(Some(writable), never, &[], &[])
}

/// Whether the fence can be applied here; tried once, at the first command
/// that needs it, so starting rak costs nothing.
pub fn works() -> bool {
    static WORKS: OnceLock<bool> = OnceLock::new();
    *WORKS.get_or_init(|| {
        #[cfg(target_os = "linux")]
        {
            super::landlock::works()
        }
        #[cfg(not(target_os = "linux"))]
        {
            cfg!(target_os = "macos") && super::shell::sandbox_works(&[std::env::temp_dir()])
        }
    })
}

/// `program`, under the fence when there is a profile. On macOS sandbox-exec
/// turns into the program it starts, so the pid and its group are the
/// program's. On Linux the program itself gives up its rights just before it
/// starts; if that fails it does not start.
pub(crate) fn command(program: &str, profile: Option<&str>) -> Command {
    let Some(profile) = profile else { return Command::new(program) };
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::process::CommandExt;
        let open: Vec<PathBuf> = profile.lines().map(PathBuf::from).collect();
        let mut cmd = Command::new(program);
        match super::landlock::ruleset(&open) {
            // SAFETY: between fork and exec the closure makes two system calls
            // and touches nothing else.
            Some(set) => unsafe {
                cmd.pre_exec(move || super::landlock::enter(&set));
            },
            // Landlock was there when rak looked and is gone: start nothing.
            None => unsafe {
                cmd.pre_exec(|| Err(std::io::Error::other("rak's fence could not be applied")));
            },
        }
        cmd
    }
    #[cfg(not(target_os = "linux"))]
    {
        let mut cmd = Command::new(SANDBOX);
        cmd.arg("-p").arg(profile).arg(program);
        cmd
    }
}

/// What the model is told with the result of a command nobody was asked about.
pub(crate) fn note(mut result: ToolResult, fenced: bool) -> ToolResult {
    static SAID: AtomicBool = AtomicBool::new(false);
    if !fenced {
        let what = if cfg!(target_os = "macos") {
            "macOS's sandbox can't be applied here"
        } else if cfg!(target_os = "linux") {
            "this Linux has no Landlock (it needs kernel 5.19 or newer, switched on)"
        } else {
            return result;
        };
        if !SAID.swap(true, Ordering::SeqCst) {
            result.text.push_str(&format!(
                "\n{MISSING} {what}, so commands that run without asking can write anywhere the user can. Stay inside the project.)"
            ));
        }
        return result;
    }
    if let Some(why) = stopped(&result.text) {
        result.text.push('\n');
        result.text.push_str(why);
    }
    result
}

/// Pure — unit-tested. The note for output that reads like a refused write.
pub fn stopped(output: &str) -> Option<&'static str> {
    if output.contains("sandbox_apply") {
        return Some(
            "(rak's fence: this program starts a sandbox of its own, which macOS refuses inside another one. For Swift packages \
             add --disable-sandbox to the swift command. Otherwise tell the user it needs --no-fence.)",
        );
    }
    // Landlock answers a refused write with "Permission denied".
    let linux: &[&str] = if cfg!(target_os = "linux") { &["Permission denied", "permission denied", "EACCES"] } else { &[] };
    let refused = ["Operation not permitted", "operation not permitted", "EPERM"].iter().chain(linux).any(|sign| output.contains(sign));
    refused.then_some(
        "(rak's fence: this command ran without the user being asked, so it may write only in the project, temporary folders and \
         download caches. If that is what failed, do not work around it: do the rest, and tell the user which folder it needs. \
         They can allow it with /add-dir PATH or --add-dir PATH, or turn the fence off with --no-fence.)",
    )
}

#[cfg(test)]
mod tests {
    use super::super::testing::temp_dir;
    use super::*;

    fn none(_: &str) -> Option<PathBuf> {
        None
    }

    #[test]
    fn the_project_and_caches_are_open_and_the_home_folder_is_not() {
        let home = real_path(&temp_dir("fence-home"));
        let project = home.join("code/app");
        std::fs::create_dir_all(&project).unwrap();
        let open = writable_from(&Ctx::new(&project, false), &home, &none);
        let may = |path: &str| open.iter().any(|p| home.join(path).starts_with(p) && *p != home && p.starts_with(&home));
        for path in ["code/app/src/a.rs", ".npm/x", ".cargo/registry/x", "Library/Caches/pip/x"] {
            assert!(may(path), "{path}");
        }
        for path in [
            "Documents/a",
            "code/other/a",
            ".ssh/id",
            ".zshrc",
            ".cargo/bin/x",
            ".cargo/credentials.toml",
            ".gradle/gradle.properties",
            ".config/rak/.env",
        ] {
            assert!(!may(path), "{path}");
        }
    }

    #[test]
    fn a_cache_setting_that_would_open_the_home_folder_is_not_taken() {
        let home = PathBuf::from("/Users/someone");
        let ctx = Ctx::new(&temp_dir("fence-env"), false);
        let env = |name: &str| match name {
            "XDG_CACHE_HOME" => Some(PathBuf::from("/Users/someone")),
            "UV_CACHE_DIR" => Some(PathBuf::from("/")),
            "GOCACHE" => Some(PathBuf::from("relative")),
            "CARGO_TARGET_DIR" => Some(PathBuf::from("/Volumes/build")),
            _ => None,
        };
        let open = writable_from(&ctx, &home, &env);
        assert!(open.contains(&PathBuf::from("/Volumes/build")));
        assert!(!open.contains(&home) && !open.contains(&PathBuf::from("/")) && open.iter().all(|p| p.is_absolute()));
    }

    #[test]
    fn flutters_own_cache_is_open_and_the_rest_of_it_is_not() {
        let bin = real_path(&temp_dir("fence-flutter")).join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("flutter"), "").unwrap();
        let env = |name: &str| (name == "PATH").then(|| PathBuf::from(format!("/nowhere:{}", bin.display())));
        let open = writable_from(&Ctx::new(&temp_dir("fence-app"), false), Path::new("/Users/someone"), &env);
        assert!(open.contains(&bin.join("cache")) && !open.contains(&bin));
    }

    #[test]
    fn a_package_and_a_worktree_reach_their_repository() {
        let root = real_path(&temp_dir("fence-git"));
        let home = PathBuf::from("/Users/someone");
        std::fs::create_dir_all(root.join(".git/worktrees/w")).unwrap();
        std::fs::create_dir_all(root.join("packages/a")).unwrap();
        let inside = repository_folders(&root.join("packages/a"), &home);
        assert_eq!(inside, [root.join("target"), root.join("node_modules"), root.join(".git")]);

        let tree = real_path(&temp_dir("fence-tree"));
        let private = root.join(".git/worktrees/w");
        std::fs::write(tree.join(".git"), format!("gitdir: {}\n", private.display())).unwrap();
        assert!(repository_folders(&tree, &home).is_empty(), "not a git folder yet: no HEAD");
        std::fs::write(private.join("HEAD"), "x").unwrap();
        std::fs::write(private.join("commondir"), "../..\n").unwrap();
        std::fs::write(root.join(".git/HEAD"), "x").unwrap();
        let folders: Vec<PathBuf> = repository_folders(&tree, &home).iter().map(|p| real_path(p)).collect();
        assert_eq!(folders, [root.join(".git"), private]);
        // The home folder kept in git doesn't open the home folder's own target.
        assert_eq!(repository_folders(&root.join("packages/a"), &root), [root.join(".git")]);
    }

    #[test]
    fn later_rules_close_keys_and_a_helpers_lane_opens_last() {
        let p = |s: &str| vec![PathBuf::from(s)];
        let text = profile(Some(&p("/a \"b\"")), &p("/keys"), &p("/a"), &p("/a/lane"));
        let at = |part: &str| text.find(part).unwrap_or_else(|| panic!("{part} not in {text}"));
        assert!(at("(deny file-write*)\n") < at("/a \\\"b\\\""));
        assert!(at("/a \\\"b\\\"") < at("(deny file-write* (subpath \"/keys\"))"));
        assert!(at("/keys") < at("(deny file-write* (subpath \"/a\"))") && at("(deny file-write* (subpath \"/a\"))") < at("/a/lane"));
        assert!(!profile(None, &p("/keys"), &p("/a"), &[]).contains("/keys"));
    }

    #[test]
    fn only_a_refused_write_gets_the_note() {
        assert!(stopped("exit 1\nrm: /Users/x/a: Operation not permitted").unwrap().starts_with(STOPPED));
        assert!(stopped("npm error code EPERM").unwrap().contains("/add-dir PATH"));
        assert!(stopped("sandbox-exec: sandbox_apply: Operation not permitted").unwrap().contains("--disable-sandbox"));
        if cfg!(target_os = "linux") {
            assert!(stopped("exit 1\nrm: cannot remove '/home/x/a': Permission denied").unwrap().starts_with(STOPPED));
        } else {
            assert_eq!(stopped("exit 1\ncat: a: Permission denied"), None);
        }
    }
}
