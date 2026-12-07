//! Engines: big tools rak downloads once, keeps in one place and uses from
//! every project (`/engines`): Remotion, for videos written as React code,
//! and Typst, for PDF documents. An engine's packages or program, and
//! anything it keeps, stay in its folder (~/.local/share/rak/engines/NAME);
//! what is made with it (a video's code, a document) stays in the project. The model asks for an engine with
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
    /// What it is used for, after "reused for every": "video", "PDF".
    pub makes: &'static str,
    kind: Kind,
    /// What use_engine tells the model.
    guide: &'static str,
}

/// How an engine is downloaded.
enum Kind {
    /// npm packages (at the version rak was tested with; `latest` for an
    /// update) and the script rak runs them through, kept in its folder.
    /// Needs Node.js.
    Npm { packages: &'static [&'static str], script: &'static str },
    /// One program from a GitHub release: an archive per platform, checked
    /// against its SHA-256 (the tested release's are kept here; an update
    /// reads the latest release's from GitHub).
    Release { repo: &'static str, tag: &'static str, program: &'static str, sums: &'static [(&'static str, &'static str)] },
}

/// The Remotion version rak was tested with.
pub const REMOTION: &str = "4.0.548";

pub const ENGINES: &[Engine] = &[
    Engine {
        name: "remotion",
        title: "Remotion",
        what: "videos written as React code (intros, explainers, social clips)",
        disk: "about 630 MB",
        licence: "free for individuals and companies of up to 3 people; bigger companies need a licence (remotion.pro/license)",
        makes: "video",
        kind: Kind::Npm {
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
        },
        guide: include_str!("remotion/guide.md"),
    },
    Engine {
        name: "typst",
        title: "Typst",
        what: "PDF documents (reports, CVs, invoices, letters, books)",
        disk: "about 45 MB",
        licence: "Apache-2.0, free for everyone",
        makes: "PDF",
        kind: Kind::Release {
            repo: "typst/typst",
            tag: "v0.15.1",
            program: "typst",
            sums: &[
                ("aarch64-apple-darwin", "48f62ed034aa3a7978309579ac6ca00045e2ef0da73114e8af27cfd8e74dc05a"),
                ("x86_64-apple-darwin", "7f9fdd9584866245de9a79e0add8f9236fae6f40a8a45e2c4771ccc14db4e0fa"),
                ("aarch64-unknown-linux-musl", "5aa8d74a3d906e60ea12a66ac2f37f8eef1b14cbad7182a745e393a10c23dcee"),
                ("x86_64-unknown-linux-musl", "a6d077d0a95eed5a2eba715b2dae06be954f624ccbf85758a03f389ded33118c"),
            ],
        },
        guide: include_str!("typst/guide.md"),
    },
];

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

/// Pure — unit-tested. The name GitHub releases (Rust's) use for this
/// platform, when the engines are built for it.
pub fn target(os: &str, arch: &str) -> Option<&'static str> {
    Some(match (os, arch) {
        ("macos", "aarch64") => "aarch64-apple-darwin",
        ("macos", "x86_64") => "x86_64-apple-darwin",
        ("linux", "aarch64") => "aarch64-unknown-linux-musl",
        ("linux", "x86_64") => "x86_64-unknown-linux-musl",
        _ => return None,
    })
}

/// Pure — unit-tested. The download address and SHA-256 of `asset` in a
/// release as GitHub's API describes it.
pub fn release_asset(release: &Value, asset: &str) -> Option<(String, String)> {
    let found = release["assets"].as_array()?.iter().find(|a| a["name"] == asset)?;
    let url = found["browser_download_url"].as_str()?.to_string();
    let sum = found["digest"].as_str()?.strip_prefix("sha256:")?.to_string();
    Some((url, sum))
}

/// Pure — unit-tested. The version in a program's `--version` answer
/// ("typst 0.15.1 (8ace67d9)").
pub fn version_in(answer: &str) -> Option<String> {
    answer.split_whitespace().find(|w| w.chars().next().is_some_and(|c| c.is_ascii_digit())).map(str::to_string)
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

    /// What commands run: Remotion's script, or Typst's program.
    pub fn script_path(&self, home: &Path) -> PathBuf {
        match self.kind {
            Kind::Npm { .. } => self.folder(home).join("render.mjs"),
            Kind::Release { program, .. } => self.folder(home).join(program),
        }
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
        let needs = match self.kind {
            Kind::Npm { .. } => format!(", needs Node.js {NODE}+"),
            Kind::Release { .. } => String::new(),
        };
        format!(
            "download the {} engine, once ({}{needs})\n    kept in {} and reused for every {}\n    licence: {}",
            self.title,
            self.disk,
            shown_home(&self.folder(home)),
            self.makes,
            self.licence
        )
    }

    /// Downloads the engine (the tested version, or the latest), or
    /// replaces it. A new install is built beside the old one and swapped
    /// in at the end, so a failed or stopped one changes nothing. `say`
    /// gets what to show while it runs.
    pub fn install(&self, home: &Path, latest: bool, stop: &Stop, say: &dyn Fn(&str)) -> Result<String, String> {
        if let Kind::Npm { .. } = self.kind {
            check_node()?;
        }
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
        match self.kind {
            Kind::Npm { packages, script } => self.build_npm(dir, packages, script, latest, stop, say),
            Kind::Release { repo, tag, program, sums } => build_release(dir, repo, tag, program, sums, latest, stop, say),
        }
    }

    fn build_npm(
        &self,
        dir: &Path,
        packages: &[&str],
        script: &str,
        latest: bool,
        stop: &Stop,
        say: &dyn Fn(&str),
    ) -> Result<String, String> {
        let package = json!({ "name": format!("rak-engine-{}", self.name), "private": true });
        std::fs::write(dir.join("package.json"), package.to_string()).map_err(|e| e.to_string())?;
        std::fs::write(dir.join("render.mjs"), script).map_err(|e| e.to_string())?;
        say(&format!("Downloading the {} packages…", self.title));
        let mut npm = Command::new("npm");
        npm.args(["install", "--no-audit", "--no-fund", "--loglevel=error"]).args(package_list(packages, latest)).current_dir(dir);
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

/// Downloads a program's archive for this platform from its GitHub release,
/// checks its SHA-256, unpacks it with tar and keeps the program (and its
/// licence) in `dir`.
#[allow(clippy::too_many_arguments)]
fn build_release(
    dir: &Path,
    repo: &str,
    tag: &str,
    program: &str,
    sums: &[(&str, &str)],
    latest: bool,
    stop: &Stop,
    say: &dyn Fn(&str),
) -> Result<String, String> {
    let platform = target(std::env::consts::OS, std::env::consts::ARCH)
        .ok_or_else(|| format!("{program} has no download for this computer ({} {}).", std::env::consts::OS, std::env::consts::ARCH))?;
    let asset = format!("{program}-{platform}.tar.xz");
    let agent = crate::http::builder().timeout_connect(Duration::from_secs(20)).timeout_read(Duration::from_secs(60)).build();
    let (url, sum) = if latest {
        let api = format!("https://api.github.com/repos/{repo}/releases/latest");
        let release: Value = agent
            .get(&api)
            .set("User-Agent", "rak")
            .call()
            .map_err(|e| format!("GitHub could not be asked for the latest {program}: {e}"))?
            .into_json()
            .map_err(|e| e.to_string())?;
        release_asset(&release, &asset).ok_or_else(|| format!("The latest {program} release has no {asset} with a checksum."))?
    } else {
        let sum =
            sums.iter().find(|(p, _)| *p == platform).map(|(_, s)| s.to_string()).ok_or_else(|| format!("No checksum for {asset}."))?;
        (format!("https://github.com/{repo}/releases/download/{tag}/{asset}"), sum)
    };
    say(&format!("Downloading {asset}…"));
    let archive = dir.join(&asset);
    download(&agent, &url, &archive, &sum, stop, say)?;
    let mut tar = Command::new("tar");
    tar.arg("-xJf").arg(&asset).current_dir(dir);
    run(tar, stop, say, "Unpacking")?;
    let unpacked = dir.join(format!("{program}-{platform}"));
    std::fs::rename(unpacked.join(program), dir.join(program)).map_err(|e| format!("{program} was not in the download: {e}"))?;
    let _ = std::fs::rename(unpacked.join("LICENSE"), dir.join("LICENSE"));
    let _ = std::fs::remove_dir_all(&unpacked);
    let _ = std::fs::remove_file(&archive);
    let answer = Command::new(dir.join(program)).arg("--version").output().map_err(|e| format!("{program} does not start: {e}"))?;
    let version = version_in(&String::from_utf8_lossy(&answer.stdout)).ok_or_else(|| format!("{program} did not say its version."))?;
    std::fs::write(dir.join(DONE), &version).map_err(|e| e.to_string())?;
    Ok(version)
}

/// Saves `url` to `path`, checking its SHA-256 as it comes; Ctrl-C or Esc
/// stops it.
fn download(agent: &ureq::Agent, url: &str, path: &Path, sum: &str, stop: &Stop, say: &dyn Fn(&str)) -> Result<(), String> {
    use std::io::Write;
    let response = agent.get(url).set("User-Agent", "rak").call().map_err(|e| format!("The download failed: {e}"))?;
    let size: u64 = response.header("Content-Length").and_then(|s| s.parse().ok()).unwrap_or(0);
    let mut body = response.into_reader();
    let mut file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut hash = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0u8; 64 * 1024];
    let (mut got, mut shown) = (0u64, 0u64);
    let started = Instant::now();
    loop {
        if stop.requested() {
            return Err("Stopped: nothing was kept.".into());
        }
        if started.elapsed() > LONGEST {
            return Err("The download took too long and was stopped.".into());
        }
        let n = body.read(&mut buf).map_err(|e| format!("The download failed: {e}"))?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        got += n as u64;
        if size > 0 && got * 4 / size > shown {
            shown = got * 4 / size;
            say(&format!("  {}%  ({} of {})", shown * 25, shown_size(got), shown_size(size)));
        }
    }
    let found: String = hash.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect();
    if found != sum.to_ascii_lowercase() {
        return Err(format!("The download does not match its checksum (expected {sum}, got {found}): nothing was kept."));
    }
    Ok(())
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
         slideshows with motion) written as React code and rendered to MP4. typst: PDF documents (reports, CVs, invoices, \
         letters, certificates, books, printable pages) written in Typst and compiled to PDF. Call this before making a \
         video or a PDF: it returns how to write it in this folder and build it with the shared engine (nothing installed \
         in the project). The first call for an engine downloads it once, after the person agrees."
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
    /// nothing.
    fn needs_approval(&self) -> bool {
        ENGINES.iter().any(|e| e.installed(&self.home).is_none())
    }

    fn needs_approval_for(&self, args: &Value) -> bool {
        match args["name"].as_str().and_then(find) {
            Some(engine) => engine.installed(&self.home).is_none(),
            None => false,
        }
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
        (self.say)(&format!("Downloading the {} engine, once ({}); every later {} reuses it.", engine.title, engine.disk, engine.makes));
        match engine.install(&self.home, false, &self.stop, &*self.say) {
            Ok(version) => ToolResult::ok(format!(
                "Installed the {} engine ({version}) in {}; every later {} reuses it. Tell the person it is installed once.\n\n{}",
                engine.title,
                shown_home(&engine.folder(&self.home)),
                engine.makes,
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
        let Kind::Npm { packages, .. } = ENGINES[0].kind else { panic!("remotion is npm") };
        assert!(packages.iter().filter(|p| p.contains("remotion")).all(|p| p.ends_with(REMOTION)));
    }

    #[test]
    fn a_release_is_found_for_this_computer_and_checked() {
        assert_eq!(target("macos", "aarch64"), Some("aarch64-apple-darwin"));
        assert_eq!(target("linux", "x86_64"), Some("x86_64-unknown-linux-musl"));
        assert_eq!(target("windows", "x86_64"), None);
        let Kind::Release { sums, .. } = find("typst").unwrap().kind else { panic!("typst is a release") };
        for os in ["macos", "linux"] {
            for arch in ["aarch64", "x86_64"] {
                let platform = target(os, arch).unwrap();
                assert!(sums.iter().any(|(p, s)| *p == platform && s.len() == 64), "a checksum for {platform}");
            }
        }
        let release = json!({ "tag_name": "v0.16.0", "assets": [
            { "name": "typst-x86_64-apple-darwin.tar.xz", "browser_download_url": "https://x/a", "digest": "sha256:ab12" },
            { "name": "typst-aarch64-apple-darwin.tar.xz", "browser_download_url": "https://x/b" }
        ]});
        assert_eq!(release_asset(&release, "typst-x86_64-apple-darwin.tar.xz"), Some(("https://x/a".into(), "ab12".into())));
        assert_eq!(release_asset(&release, "typst-aarch64-apple-darwin.tar.xz"), None, "no checksum, no download");
        assert_eq!(version_in("typst 0.15.1 (8ace67d9)\n").as_deref(), Some("0.15.1"));
        assert_eq!(version_in("nothing"), None);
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
        assert!(!tool.needs_approval_for(&json!({ "name": "remotion" })), "an installed engine is used without asking");
        assert!(tool.needs_approval_for(&json!({ "name": "typst" })), "another, missing, asks");
        assert!(find("typst").unwrap().asking(&home).contains("every PDF") && !find("typst").unwrap().asking(&home).contains("Node"));
        assert!(tool.run(&json!({ "name": "remotion" })).text.contains("video/src/index.ts"));
        assert!(!tool.run(&json!({ "name": "blender" })).ok);
        assert!(engine.remove(&home).is_ok());
        assert!(tool.needs_approval_for(&json!({ "name": "remotion" })), "a download asks first");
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
