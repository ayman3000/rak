//! Engines: big tools rak downloads once, keeps in one place and uses from
//! every project (`/engines`). The first is Remotion, for videos written as
//! React code. The engine's packages, its Chrome and anything it keeps stay
//! in its folder (~/.local/share/rak/engines/NAME); a video's code and the
//! finished files stay in the project. The model asks for an engine with
//! use_engine: the first time that downloads it, after the person agrees,
//! and every time it returns how to use it.

use crate::interrupt::Stop;
use crate::tools::{Tool, ToolResult};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Engine {
    pub name: &'static str,
    pub title: &'static str,
    /// What it makes, in a few words.
    pub what: &'static str,
    /// Roughly how much disk it takes once installed.
    pub disk: &'static str,
    /// Its licence, in one line.
    pub licence: &'static str,
    /// The npm packages at the version rak was tested with; `latest` for
    /// an update.
    packages: &'static [&'static str],
    /// The script rak runs it through, kept in its folder.
    script: &'static str,
    /// What use_engine tells the model.
    guide: &'static str,
}

/// The Remotion version rak was tested with.
pub const REMOTION: &str = "4.0.548";

pub const ENGINES: &[Engine] = &[Engine {
    name: "remotion",
    title: "Remotion",
    what: "videos written as React code (intros, explainers, social clips)",
    disk: "about 630 MB",
    licence: "free for individuals and companies of up to 3 people; bigger companies need a licence (remotion.pro/license)",
    packages: &[
        "remotion@4.0.548",
        "@remotion/bundler@4.0.548",
        "@remotion/renderer@4.0.548",
        "@remotion/transitions@4.0.548",
        "@remotion/shapes@4.0.548",
        "react@19",
        "react-dom@19",
    ],
    script: include_str!("remotion/render.mjs"),
    guide: include_str!("remotion/guide.md"),
}];

/// The file that says an install finished: it holds the version.
const DONE: &str = ".rak-installed";
/// The oldest Node.js the engines run on.
const NODE: u32 = 18;
/// An install that takes longer than this is stopped.
const LONGEST: Duration = Duration::from_secs(30 * 60);

pub fn find(name: &str) -> Option<&'static Engine> {
    ENGINES.iter().find(|e| e.name.eq_ignore_ascii_case(name.trim()))
}

/// Where engines are kept: RAK_ENGINES_DIR, else $XDG_DATA_HOME/rak/engines,
/// else ~/.local/share/rak/engines.
pub fn home() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("RAK_ENGINES_DIR")
        .or_else(|| var("XDG_DATA_HOME").map(|d| d.join("rak").join("engines")))
        .or_else(|| var("HOME").map(|h| h.join(".local").join("share").join("rak").join("engines")))
}

/// Pure — unit-tested. The major version in `node --version`'s answer.
pub fn node_major(answer: &str) -> Option<u32> {
    answer.trim().trim_start_matches('v').split('.').next()?.parse().ok()
}

/// Pure — unit-tested. The packages for an install: as tested, or the
/// latest of each.
pub fn package_list(packages: &[&str], latest: bool) -> Vec<String> {
    packages
        .iter()
        .map(|p| match (latest, p.rfind('@').filter(|&i| i > 0)) {
            // React stays on the major Remotion was tested with.
            (true, Some(_)) if p.starts_with("react") => p.to_string(),
            (true, Some(at)) => format!("{}@latest", &p[..at]),
            _ => p.to_string(),
        })
        .collect()
}

/// Bytes in a folder, all the way down (links not followed).
pub fn folder_size(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => folder_size(&e.path()),
            Ok(t) if t.is_file() => e.metadata().map(|m| m.len()).unwrap_or(0),
            _ => 0,
        })
        .sum()
}

/// Pure — unit-tested. A size the way people read it.
pub fn shown_size(bytes: u64) -> String {
    match bytes {
        b if b >= 1 << 30 => format!("{:.1} GB", b as f64 / (1u64 << 30) as f64),
        b if b >= 1 << 20 => format!("{} MB", b >> 20),
        b => format!("{} KB", b >> 10),
    }
}

impl Engine {
    pub fn folder(&self, home: &Path) -> PathBuf {
        home.join(self.name)
    }

    /// The script commands run through.
    pub fn script_path(&self, home: &Path) -> PathBuf {
        self.folder(home).join("render.mjs")
    }

    /// The version installed, when an install finished.
    pub fn installed(&self, home: &Path) -> Option<String> {
        let version = std::fs::read_to_string(self.folder(home).join(DONE)).ok()?;
        Some(version.trim().to_string()).filter(|v| !v.is_empty())
    }

    /// What the model is told: the guide, with the script's path in it.
    pub fn guide(&self, home: &Path) -> String {
        let version = self.installed(home).unwrap_or_default();
        self.guide.replace("{ENGINE}", &self.script_path(home).to_string_lossy()).replace("{VERSION}", &version)
    }

    /// What the person is asked before the first download.
    pub fn asking(&self, home: &Path) -> String {
        format!(
            "download the {} engine, once ({}, needs Node.js {NODE}+)\n    kept in {} and reused for every video\n    licence: {}",
            self.title,
            self.disk,
            shown_home(&self.folder(home)),
            self.licence
        )
    }

    /// Downloads the engine (the tested version, or the latest), or
    /// replaces it. A new install is built beside the old one and swapped
    /// in at the end, so a failed or stopped one changes nothing. `say`
    /// gets what to show while it runs.
    pub fn install(&self, home: &Path, latest: bool, stop: &Stop, say: &dyn Fn(&str)) -> Result<String, String> {
        check_node()?;
        let folder = self.folder(home);
        let partial = home.join(format!("{}.partial", self.name));
        let _ = std::fs::remove_dir_all(&partial);
        std::fs::create_dir_all(&partial).map_err(|e| format!("{} could not be made: {e}", partial.display()))?;
        let result = self.build(&partial, latest, stop, say);
        let version = match result {
            Ok(version) => version,
            Err(why) => {
                let _ = std::fs::remove_dir_all(&partial);
                return Err(why);
            }
        };
        let old = home.join(format!("{}.old", self.name));
        let _ = std::fs::remove_dir_all(&old);
        if folder.exists() {
            std::fs::rename(&folder, &old).map_err(|e| format!("The old engine could not be moved: {e}"))?;
        }
        std::fs::rename(&partial, &folder).map_err(|e| format!("The engine could not be put in place: {e}"))?;
        let _ = std::fs::remove_dir_all(&old);
        Ok(version)
    }

    fn build(&self, dir: &Path, latest: bool, stop: &Stop, say: &dyn Fn(&str)) -> Result<String, String> {
        let package = json!({ "name": format!("rak-engine-{}", self.name), "private": true });
        std::fs::write(dir.join("package.json"), package.to_string()).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("render.mjs"), self.script).map_err(|e| e.to_string())?;
        say(&format!("Downloading the {} packages…", self.title));
        let mut npm = Command::new("npm");
        npm.args(["install", "--no-audit", "--no-fund", "--loglevel=error"]).args(package_list(self.packages, latest)).current_dir(dir);
        run(npm, stop, say, "npm install")?;
        say("Downloading its Chrome…");
        let mut browser = Command::new("node");
        browser.arg("render.mjs").arg("browser").current_dir(dir);
        run(browser, stop, say, "The Chrome download")?;
        let manifest = std::fs::read_to_string(dir.join("node_modules").join(self.name).join("package.json")).map_err(|e| e.to_string())?;
        let version =
            serde_json::from_str::<Value>(&manifest).ok().and_then(|v| v["version"].as_str().map(str::to_string)).unwrap_or_default();
        std::fs::write(dir.join(DONE), &version).map_err(|e| e.to_string())?;
        Ok(version)
    }

    /// Deletes the engine; a later use downloads it again.
    pub fn remove(&self, home: &Path) -> Result<u64, String> {
        let folder = self.folder(home);
        let size = folder_size(&folder);
        std::fs::remove_dir_all(&folder).map_err(|e| format!("{} could not be removed: {e}", folder.display()))?;
        Ok(size)
    }
}

/// `path` with the home folder written as ~.
fn shown_home(path: &Path) -> String {
    let text = path.to_string_lossy().to_string();
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && text.starts_with(&home) => format!("~{}", &text[home.len()..]),
        _ => text,
    }
}

fn check_node() -> Result<(), String> {
    let missing = || format!("The engines need Node.js {NODE} or newer (with npm): brew install node, or nodejs.org.");
    let answer = Command::new("node").arg("--version").output().map_err(|_| missing())?;
    match node_major(&String::from_utf8_lossy(&answer.stdout)) {
        Some(major) if major >= NODE => {}
        Some(major) => return Err(format!("Node.js {major} is too old: the engines need {NODE} or newer.")),
        None => return Err(missing()),
    }
    Command::new("npm").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().map_err(|_| missing())?;
    Ok(())
}

/// Runs a step of an install in its own process group: Ctrl-C or Esc
/// (`stop`) ends all of it. Its error lines are shown as they come.
fn run(mut command: Command, stop: &Stop, say: &dyn Fn(&str), what: &str) -> Result<(), String> {
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn().map_err(|e| format!("{what} could not start: {e}"))?;
    let lines = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let reader = child.stderr.take().map(|mut err| {
        let lines = lines.clone();
        std::thread::spawn(move || {
            let mut text = String::new();
            let mut buf = [0u8; 4096];
            while let Ok(n) = err.read(&mut buf) {
                if n == 0 {
                    break;
                }
                text.push_str(&String::from_utf8_lossy(&buf[..n]));
                while let Some(end) = text.find('\n') {
                    let line: String = text.drain(..=end).collect();
                    lines.lock().unwrap().push(line.trim_end().to_string());
                }
            }
            if !text.trim().is_empty() {
                lines.lock().unwrap().push(text.trim_end().to_string());
            }
        })
    });
    let started = Instant::now();
    let mut said = 0;
    let mut tail: Vec<String> = Vec::new();
    let status = loop {
        for line in lines.lock().unwrap().drain(..) {
            if !line.trim().is_empty() {
                said += 1;
                if said <= 40 {
                    say(&format!("  {}", crate::text::one_line(&line, 120)));
                }
                tail.push(line);
            }
        }
        if stop.requested() || started.elapsed() > LONGEST {
            kill_group(&mut child);
            let _ = child.wait();
            return Err(if stop.requested() {
                "Stopped: nothing was kept.".into()
            } else {
                format!("{what} took too long and was stopped.")
            });
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(e) => return Err(e.to_string()),
        }
    };
    if let Some(reader) = reader {
        let _ = reader.join();
    }
    tail.extend(lines.lock().unwrap().drain(..));
    if status.success() {
        return Ok(());
    }
    let last: Vec<&str> = tail.iter().rev().filter(|l| !l.trim().is_empty()).take(4).map(String::as_str).collect();
    let last: Vec<&str> = last.into_iter().rev().collect();
    Err(format!("{what} failed: {}", crate::text::one_line(&last.join(" · "), 300)))
}

fn kill_group(child: &mut std::process::Child) {
    #[cfg(unix)]
    unsafe {
        libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
    }
    let _ = child.kill();
}

/// use_engine: the model asks for an engine. Asks the person first only
/// when it has to be downloaded.
pub struct UseEngine {
    pub home: PathBuf,
    pub stop: Stop,
    /// Where install progress goes (the terminal).
    pub say: Arc<dyn Fn(&str) + Send + Sync>,
}

impl Tool for UseEngine {
    fn name(&self) -> &str {
        "use_engine"
    }

    fn description(&self) -> &str {
        "Engines rak keeps in one place for every project. remotion: videos (animations, intros, explainers, social clips, \
         slideshows with motion) written as React code and rendered to MP4. Call this before making any video: it returns \
         how to write the video in this folder and render it with the shared engine (no npm install in the project). The \
         first call downloads the engine once, after the person agrees."
    }

    fn parameters(&self) -> Value {
        let names: Vec<&str> = ENGINES.iter().map(|e| e.name).collect();
        json!({
            "type": "object",
            "properties": { "name": { "type": "string", "enum": names, "description": "The engine." } },
            "required": ["name"]
        })
    }

    /// Only a download needs a yes: using an installed engine changes
    /// nothing. (Asked of the tool, not of one call: while any engine is
    /// missing, each call asks.)
    fn needs_approval(&self) -> bool {
        ENGINES.iter().any(|e| e.installed(&self.home).is_none())
    }

    fn run(&self, args: &Value) -> ToolResult {
        let name = args["name"].as_str().unwrap_or("");
        let Some(engine) = find(name) else {
            let names: Vec<&str> = ENGINES.iter().map(|e| e.name).collect();
            return ToolResult::err(format!("No engine called {name:?}: rak has {}.", names.join(", ")));
        };
        if engine.installed(&self.home).is_some() {
            return ToolResult::ok(engine.guide(&self.home));
        }
        (self.say)(&format!("Downloading the {} engine, once ({}); every later video reuses it.", engine.title, engine.disk));
        match engine.install(&self.home, false, &self.stop, &*self.say) {
            Ok(version) => ToolResult::ok(format!(
                "Installed the {} engine ({version}) in {}; every later video reuses it. Tell the person it is installed once.\n\n{}",
                engine.title,
                shown_home(&engine.folder(&self.home)),
                engine.guide(&self.home)
            )),
            Err(why) => ToolResult::err(format!("The {} engine could not be installed: {why}", engine.title)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn node_versions_and_package_lists_are_read() {
        assert_eq!(node_major("v22.22.3\n"), Some(22));
        assert_eq!(node_major("v16.0.0"), Some(16));
        assert_eq!(node_major("command not found"), None);
        let tested = package_list(&["remotion@4.0.548", "@remotion/bundler@4.0.548", "react@19"], false);
        assert_eq!(tested, ["remotion@4.0.548", "@remotion/bundler@4.0.548", "react@19"]);
        let latest = package_list(&["remotion@4.0.548", "@remotion/bundler@4.0.548", "react@19"], true);
        assert_eq!(latest, ["remotion@latest", "@remotion/bundler@latest", "react@19"], "react stays on its major");
        assert!(ENGINES[0].packages.iter().filter(|p| p.contains("remotion")).all(|p| p.ends_with(REMOTION)));
    }

    #[test]
    fn an_engine_is_installed_only_when_its_install_finished() {
        let home = std::env::temp_dir().join(format!("rak-engines-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let engine = find("Remotion").unwrap();
        assert_eq!(engine.installed(&home), None);
        std::fs::create_dir_all(engine.folder(&home)).unwrap();
        assert_eq!(engine.installed(&home), None, "a folder alone is a broken install");
        std::fs::write(engine.folder(&home).join(DONE), "4.0.548\n").unwrap();
        assert_eq!(engine.installed(&home).as_deref(), Some("4.0.548"));
        let guide = engine.guide(&home);
        assert!(guide.contains(&*engine.script_path(&home).to_string_lossy()) && guide.contains("version 4.0.548"));
        assert!(!guide.contains("{ENGINE}"));
        let tool = UseEngine { home: home.clone(), stop: Stop::new(), say: Arc::new(|_| {}) };
        assert!(!tool.needs_approval(), "an installed engine is used without asking");
        assert!(tool.run(&json!({ "name": "remotion" })).text.contains("video/src/index.ts"));
        assert!(!tool.run(&json!({ "name": "blender" })).ok);
        assert!(engine.remove(&home).is_ok());
        assert!(tool.needs_approval(), "a download asks first");
        assert!(engine.asking(&home).contains("once") && engine.asking(&home).contains("licence"));
        let _ = std::fs::remove_dir_all(&home);
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(shown_size(660 << 20), "660 MB");
        assert_eq!(shown_size(3 << 29), "1.5 GB");
        assert_eq!(shown_size(5 << 10), "5 KB");
    }
}
