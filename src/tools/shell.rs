//! run_shell: a real shell command, with a time limit that kills the whole
//! process tree, and a background mode for servers.
//!
//! The command runs in its own process group so a timeout can kill everything
//! it started. The run ends when the shell exits, not when its output pipe
//! closes: a child the command put in the background keeps the pipe open for
//! as long as it lives, and waiting for that would hold the agent until the
//! timeout and then kill the server it had just started.

use super::fence::{self, SANDBOX};
use super::{bool_arg, int_arg, str_arg, Ctx, Tool, ToolResult};
use serde_json::{json, Value};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const MAX_TIMEOUT_SECONDS: u64 = 900;

pub struct RunShell {
    ctx: Arc<Ctx>,
    pub max_output_chars: usize,
    pub default_timeout: Duration,
    /// How long a background command is watched before returning, to catch a
    /// server's "listening on…" line.
    pub background_grace: Duration,
    /// Where background commands' logs go.
    pub log_dir: PathBuf,
    /// Background commands still to clean up after: each log, and whether its
    /// command has ended (set by the thread that reaps it).
    logs: Mutex<Vec<(PathBuf, Arc<AtomicBool>)>>,
    /// Check-only mode (--check-only): commands run, but the OS refuses any
    /// write inside the project and the folders added to it. False: commands
    /// may write anywhere they normally could.
    pub guarded: bool,
    /// The note about a program that needs a terminal has been given.
    tty_noted: AtomicBool,
}

impl Drop for RunShell {
    /// Logs of background commands that have ended go with the tool; a server
    /// still running keeps writing to its log, so that one stays.
    fn drop(&mut self) {
        for (path, ended) in self.logs.lock().unwrap().iter() {
            if ended.load(Ordering::SeqCst) {
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

/// What a program prints when it wanted a terminal and got a pipe.
const NEEDS_TERMINAL: [&str; 8] = [
    "not a tty",
    "Inappropriate ioctl for device",
    "_curses.error",
    "setupterm",
    "Error opening terminal",
    "termios.error",
    "stdin is not a terminal",
    "Input is not a terminal",
];

/// Pure: unit-tested.
pub fn needs_terminal(output: &str) -> bool {
    NEEDS_TERMINAL.iter().any(|sign| output.contains(sign))
}

impl RunShell {
    pub fn new(ctx: Arc<Ctx>) -> Self {
        RunShell {
            ctx,
            max_output_chars: 10_000,
            default_timeout: Duration::from_secs(120),
            background_grace: Duration::from_millis(2_500),
            log_dir: std::env::temp_dir(),
            logs: Mutex::new(Vec::new()),
            guarded: false,
            tty_noted: AtomicBool::new(false),
        }
    }

    /// A run_shell whose commands cannot write the project: tests and builds
    /// run, edits fail. None where there is no sandbox to enforce it (only
    /// macOS's sandbox-exec is used), so the caller leaves the tool out.
    pub fn guarded(ctx: Arc<Ctx>) -> Option<Self> {
        // Probed once, for real: inside another sandbox (a benchmark, some CI)
        // macOS refuses to apply a second one, and every command would fail.
        let works = cfg!(target_os = "macos") && sandbox_works(std::slice::from_ref(&ctx.cwd));
        works.then(|| {
            let mut shell = RunShell::new(ctx);
            shell.guarded = true;
            shell
        })
    }

    /// A run_shell for a writing helper: like `guarded`, but the helper's
    /// lane (`ctx.write_limit`) stays writable. None without a sandbox.
    pub fn for_lane(ctx: Arc<Ctx>) -> Option<Self> {
        Self::guarded(ctx)
    }

    /// The folders a guarded command may not write: the project and the added ones.
    fn locked(&self) -> Vec<PathBuf> {
        let mut folders = vec![self.ctx.cwd.clone()];
        folders.extend(self.ctx.extra_folders());
        folders
    }
}

impl Tool for RunShell {
    fn name(&self) -> &'static str {
        "run_shell"
    }
    fn description(&self) -> &'static str {
        "Run a shell command; returns its output and exit code. `timeout_seconds` defaults to 120: set it from how \
         long the command needs (up to 900). For a server, set `background`: it keeps running and you get its pid."
    }
    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": { "type": "string", "description": "The command." },
                "working_directory": { "type": "string", "description": "Folder to run in." },
                "background": { "type": "boolean", "description": "Keep running; returns the pid." },
                "timeout_seconds": { "type": "integer", "description": "Seconds before it is stopped." }
            },
            "required": ["command"]
        })
    }
    fn needs_approval(&self) -> bool {
        true
    }
    fn run(&self, args: &Value) -> ToolResult {
        self.run_with(args, None)
    }
    fn run_unasked(&self, args: &Value) -> ToolResult {
        let fenced = fence::works();
        let writable = fenced.then(|| fence::writable(&self.ctx));
        fence::note(self.run_with(args, writable.as_deref()), fenced)
    }
}

impl RunShell {
    /// `writable`: the only folders the command may write (the fence), or
    /// None when a person said yes to it.
    fn run_with(&self, args: &Value, writable: Option<&[PathBuf]>) -> ToolResult {
        let Some(command) = str_arg(args, "command").map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolResult::err("run_shell requires a non-empty `command`.");
        };
        let cwd = match str_arg(args, "working_directory").filter(|s| !s.is_empty()) {
            Some(raw) => self.ctx.resolve(raw),
            None => self.ctx.cwd.clone(),
        };
        if !cwd.is_dir() {
            return ToolResult::err(format!("working_directory is not a folder: {}", cwd.display()));
        }
        if !self.guarded {
            // What a command changes can't be taken back by /undo; it says so.
            self.ctx.undo.lock().unwrap().command_ran();
        }
        if self.guarded {
            let open = self.ctx.write_limit.clone().unwrap_or_default();
            let locked = self.locked();
            let profile = fence::profile(writable, &fence::never(&self.ctx), &locked, &open);
            let mut cmd = guarded_command(command, &cwd, &locked, &profile);
            return if bool_arg(args, "background").unwrap_or_else(|| looks_like_long_lived_server(command)) {
                ToolResult::err("Check-only mode runs commands to completion; background servers are not available.")
            } else {
                let timeout = effective_timeout(int_arg(args, "timeout_seconds"), self.default_timeout);
                self.terminal_note(self.run_command(&mut cmd, timeout))
            };
        }
        let background = bool_arg(args, "background").unwrap_or_else(|| looks_like_long_lived_server(command));
        let profile = writable.map(|w| fence::fence(w, &fence::never(&self.ctx)));
        let cmd = shell_command(command, &cwd, profile.as_deref());
        if background {
            self.run_background(command, cmd)
        } else {
            self.run_foreground(cmd, effective_timeout(int_arg(args, "timeout_seconds"), self.default_timeout))
        }
    }
}

/// A per-call `timeout_seconds`, clamped to 1…900, or the default.
pub fn effective_timeout(requested: Option<i64>, default: Duration) -> Duration {
    match requested {
        Some(n) => Duration::from_secs((n.max(1) as u64).min(MAX_TIMEOUT_SECONDS)),
        None => default,
    }
}

/// Commands that never exit on their own. Only whole-command prefixes: a
/// `grep vite package.json` must not be mistaken for a server.
pub fn looks_like_long_lived_server(command: &str) -> bool {
    const SERVERS: [&str; 14] = [
        "npm start",
        "npm run dev",
        "npm run serve",
        "yarn dev",
        "yarn start",
        "pnpm dev",
        "ng serve",
        "npx vite",
        "vite",
        "python -m http.server",
        "python3 -m http.server",
        "flask run",
        "uvicorn ",
        "rails server",
    ];
    // `vite build`, `flask run --help`: the same tools, a command that ends.
    const ONE_SHOT: [&str; 7] = ["build", "optimize", "--help", "-h", "--version", "-V", "--check"];
    let c = command.trim();
    !c.ends_with('&')
        && !c.contains("&&")
        && !c.contains('|')
        && SERVERS.iter().any(|s| {
            let s = s.trim();
            let rest = if c == s { Some("") } else { c.strip_prefix(&format!("{s} ")) };
            rest.is_some_and(|rest| !rest.split_whitespace().any(|word| ONE_SHOT.contains(&word)))
        })
}

/// The shell commands run in: bash when there is one, else sh.
#[cfg(unix)]
pub(crate) fn shell_program() -> &'static str {
    ["/bin/bash", "/usr/bin/bash"].into_iter().find(|p| Path::new(p).exists()).unwrap_or("/bin/sh")
}

fn shell_command(command: &str, cwd: &Path, profile: Option<&str>) -> Command {
    #[cfg(unix)]
    let mut cmd = {
        use std::os::unix::process::CommandExt;
        let mut cmd = fence::command(shell_program(), profile);
        cmd.arg("-c").arg(command);
        cmd.process_group(0); // its own group, so the whole tree can be killed
        cmd
    };
    #[cfg(not(unix))]
    let mut cmd = {
        let _ = profile; // no fence here yet
        let mut cmd = Command::new("cmd");
        cmd.arg("/C").arg(command);
        cmd
    };
    cmd.current_dir(cwd).stdin(Stdio::null());
    cmd
}

/// Whether sandbox-exec exists and can apply the guard here.
pub fn sandbox_works(locked: &[PathBuf]) -> bool {
    Path::new(SANDBOX).exists()
        && Command::new(SANDBOX)
            .arg("-p")
            .arg(fence::profile(None, &[], locked, &[]))
            .arg("/usr/bin/true")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
}

/// `command` under sandbox-exec, in its own process group like any other.
/// Cargo's build folder usually sits inside the project, so it is moved to a
/// temporary one unless the person set it already.
fn guarded_command(command: &str, cwd: &Path, locked: &[PathBuf], profile: &str) -> Command {
    let shell = ["/bin/bash", "/usr/bin/bash"].into_iter().find(|p| Path::new(p).exists()).unwrap_or("/bin/sh");
    let mut cmd = fence::command(shell, Some(profile));
    cmd.arg("-c").arg(command);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    if std::env::var_os("CARGO_TARGET_DIR").is_none() {
        let name = format!("rak-check-target-{:x}", fxhash(&locked[0].display().to_string()));
        cmd.env("CARGO_TARGET_DIR", std::env::temp_dir().join(name));
    }
    cmd.current_dir(cwd).stdin(Stdio::null());
    cmd
}

/// A stable short hash, so one project reuses one build folder.
fn fxhash(text: &str) -> u64 {
    text.bytes().fold(0xcbf29ce484222325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100000001b3))
}

pub(crate) fn kill_tree(child: &mut Child) {
    #[cfg(unix)]
    unsafe {
        libc::killpg(child.id() as libc::pid_t, libc::SIGKILL);
    }
    let _ = child.kill();
}

fn exit_code(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(signal) = status.signal() {
            return 128 + signal;
        }
    }
    status.code().unwrap_or(-1)
}

impl RunShell {
    fn run_foreground(&self, mut cmd: Command, timeout: Duration) -> ToolResult {
        let result = self.run_command(&mut cmd, timeout);
        self.terminal_note(result)
    }

    /// Once per session: a piped run of a program that wanted a terminal
    /// checked nothing, and the result says so.
    fn terminal_note(&self, mut result: ToolResult) -> ToolResult {
        if needs_terminal(&result.text) && !self.tty_noted.swap(true, Ordering::SeqCst) {
            result.text.push_str(if self.ctx.terminal_check.load(Ordering::SeqCst) {
                "\nThis program needs a terminal, so this run didn't check it. Use run_terminal, or say it wasn't checked."
            } else {
                "\nThis program needs a terminal, so this run didn't check it; say it wasn't checked."
            });
        }
        result
    }

    /// Runs a prepared command to its end or `timeout`, with its output.
    fn run_command(&self, cmd: &mut Command, timeout: Duration) -> ToolResult {
        let (mut reader, writer) = match std::io::pipe() {
            Ok(p) => p,
            Err(e) => return ToolResult::err(format!("Failed to launch shell: {e}")),
        };
        match writer.try_clone() {
            Ok(copy) => cmd.stdout(copy).stderr(writer),
            Err(e) => return ToolResult::err(format!("Failed to launch shell: {e}")),
        };
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => return ToolResult::err(format!("Failed to launch shell: {e}")),
        };
        // Replacing them closes our copies of the pipe's write end.
        cmd.stdout(Stdio::null()).stderr(Stdio::null());

        // Output is collected on its own thread, so a command that prints a
        // lot never blocks on a full pipe. Its start and its end are kept (a
        // failing build prints its error last), the middle counted.
        let keep_bytes = self.max_output_chars * 4;
        let collected = Arc::new(Mutex::new(Collected::new(keep_bytes / 3, keep_bytes - keep_bytes / 3)));
        let closed = Arc::new(AtomicBool::new(false));
        {
            let (collected, closed) = (collected.clone(), closed.clone());
            std::thread::spawn(move || {
                let mut chunk = [0u8; 8192];
                loop {
                    match reader.read(&mut chunk) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => collected.lock().unwrap().push(&chunk[..n]),
                    }
                }
                closed.store(true, Ordering::SeqCst);
            });
        }

        let started = Instant::now();
        let mut timed_out = false;
        let status = loop {
            match child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if started.elapsed() >= timeout => {
                    timed_out = true;
                    kill_tree(&mut child);
                    match child.wait() {
                        Ok(status) => break status,
                        Err(e) => return ToolResult::err(format!("Lost track of the command: {e}")),
                    }
                }
                Ok(None) if self.ctx.stop.requested() => {
                    kill_tree(&mut child);
                    let _ = child.wait();
                    return ToolResult::err("Stopped by the user before it finished.");
                }
                Ok(None) => std::thread::sleep(Duration::from_millis(if started.elapsed() < Duration::from_millis(200) { 2 } else { 15 })),
                Err(e) => return ToolResult::err(format!("Lost track of the command: {e}")),
            }
        };

        // Output written just before the shell exited may still be in flight.
        // Past a short wait, whatever still holds the pipe is a background
        // child and is left running.
        let drain_until = Instant::now() + Duration::from_millis(if timed_out { 500 } else { 300 });
        while !closed.load(Ordering::SeqCst) && Instant::now() < drain_until {
            std::thread::sleep(Duration::from_millis(5));
        }
        let pipe_closed = closed.load(Ordering::SeqCst);
        let output = collected.lock().unwrap().text();

        let code = exit_code(status);
        let header = if timed_out {
            format!(
                "exit {code}. Killed after {} s (run_shell timeout). The output below is everything captured \
                 before the kill — the command may or may not have finished its work. For builds and test \
                 suites pass timeout_seconds (up to {MAX_TIMEOUT_SECONDS}), or use background: true for servers.",
                timeout.as_secs()
            )
        } else if !pipe_closed {
            format!(
                "exit {code}. Processes this command started in the background are still running; their \
                 later output is not captured (redirect it to a file to keep it)."
            )
        } else {
            format!("exit {code}")
        };
        let output = head_and_tail(&output, self.max_output_chars);
        ToolResult::ok(if output.is_empty() { header } else { format!("{header}\n{output}") })
    }

    /// Start a long-lived command with its output going to a log file (a full
    /// pipe can then never block the server), watch it briefly, and return
    /// with its pid and the log's path, leaving it running.
    fn run_background(&self, command: &str, mut cmd: Command) -> ToolResult {
        static NEXT_LOG: AtomicU32 = AtomicU32::new(0);
        let log_path: PathBuf =
            self.log_dir.join(format!("run_shell-{}-{}.log", std::process::id(), NEXT_LOG.fetch_add(1, Ordering::SeqCst)));
        let log = match std::fs::File::create(&log_path).and_then(|f| Ok((f.try_clone()?, f))) {
            Ok(pair) => pair,
            Err(e) => return ToolResult::err(format!("Failed to open background log file: {e}")),
        };
        cmd.stdout(log.0).stderr(log.1);
        let mut child = match cmd.spawn() {
            Ok(c) => c,
            Err(e) => return ToolResult::err(format!("Failed to launch shell: {e}")),
        };
        drop(cmd);

        // Watch until the command ends, its startup output settles (a server's
        // "listening on…" line, then quiet), it is stopped, or the grace is up.
        // At least a second, so a server that prints a banner and then crashes
        // is still caught.
        const SETTLED: Duration = Duration::from_millis(300);
        let at_least = self.background_grace.min(Duration::from_secs(1));
        let started = Instant::now();
        let (mut last_len, mut last_change) = (0u64, Instant::now());
        let finished = loop {
            if let Ok(Some(status)) = child.try_wait() {
                break Some(status);
            }
            let len = std::fs::metadata(&log_path).map_or(0, |m| m.len());
            if len != last_len {
                (last_len, last_change) = (len, Instant::now());
            }
            if started.elapsed() >= self.background_grace
                || (len > 0 && last_change.elapsed() >= SETTLED && started.elapsed() >= at_least)
                || self.ctx.stop.requested()
            {
                break None;
            }
            std::thread::sleep(Duration::from_millis(25));
        };
        let early = log_tail(&log_path, self.max_output_chars);

        if let Some(status) = finished {
            // Its output is all here and the model was never told the log's path.
            let _ = std::fs::remove_file(&log_path);
            let seconds = started.elapsed().as_secs_f32();
            let header = format!("exit {} (background command finished within {seconds:.1}s)", exit_code(status));
            return ToolResult::ok(if early.is_empty() { header } else { format!("{header}\n{early}") });
        }
        let mut header = format!("started in background (pid {}); still running. Full output: {}", child.id(), log_path.display());
        if !early.is_empty() {
            header.push_str(&format!("\n--- startup output ---\n{early}"));
        }
        // Reaped when it ends, so it does not linger as a zombie while rak runs.
        let ended = Arc::new(AtomicBool::new(false));
        self.logs.lock().unwrap().push((log_path.clone(), ended.clone()));
        self.ctx.jobs.add(Job { pid: child.id(), command: command.to_string(), log: log_path, started, ended: ended.clone() });
        std::thread::spawn(move || {
            let _ = child.wait();
            ended.store(true, Ordering::SeqCst);
        });
        ToolResult::ok(header)
    }
}

/// A command run_shell started in the background (a dev server, say).
pub struct Job {
    /// Also its process group: the job runs in a group of its own.
    pub pid: u32,
    pub command: String,
    pub log: PathBuf,
    pub started: Instant,
    /// Set when it exits (its reaper thread sees it end).
    pub ended: Arc<AtomicBool>,
}

/// The background jobs of this run, in the order started: what /jobs lists
/// and stops, and what a chat offers to stop when it ends. They are left
/// running otherwise: a server the agent started outlives rak on purpose.
#[derive(Default)]
pub struct Jobs(Mutex<Vec<Job>>);

/// One job as /jobs shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct JobInfo {
    pub pid: u32,
    pub command: String,
    pub log: PathBuf,
    pub running: bool,
    pub minutes: u64,
}

impl Jobs {
    pub fn add(&self, job: Job) {
        self.0.lock().unwrap().push(job);
    }

    /// Every job, oldest first.
    pub fn list(&self) -> Vec<JobInfo> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|j| JobInfo {
                pid: j.pid,
                command: j.command.clone(),
                log: j.log.clone(),
                running: !j.ended.load(Ordering::SeqCst),
                minutes: j.started.elapsed().as_secs() / 60,
            })
            .collect()
    }

    /// The jobs still running.
    pub fn running(&self) -> Vec<JobInfo> {
        self.list().into_iter().filter(|j| j.running).collect()
    }

    /// Stops a job and everything it started: asked to end (SIGTERM to its
    /// group), then made to (SIGKILL) if it is still there after two seconds.
    pub fn stop(&self, pid: u32) -> Result<(), String> {
        let ended = {
            let jobs = self.0.lock().unwrap();
            let job = jobs.iter().find(|j| j.pid == pid).ok_or(format!("no background job with pid {pid}"))?;
            if job.ended.load(Ordering::SeqCst) {
                return Ok(());
            }
            job.ended.clone()
        };
        signal_group(pid, false);
        let asked = Instant::now();
        while !ended.load(Ordering::SeqCst) && asked.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(50));
        }
        if !ended.load(Ordering::SeqCst) {
            signal_group(pid, true);
        }
        Ok(())
    }
}

/// Ends a process group: politely, or by force.
#[cfg(unix)]
fn signal_group(pid: u32, force: bool) {
    // SAFETY: killpg only sends a signal; a gone group just fails.
    unsafe {
        libc::killpg(pid as libc::pid_t, if force { libc::SIGKILL } else { libc::SIGTERM });
    }
}

#[cfg(not(unix))]
fn signal_group(pid: u32, _force: bool) {
    let _ = Command::new("taskkill").args(["/T", "/F", "/PID", &pid.to_string()]).output();
}

/// The end of a log, at most `max_chars` characters, without reading the
/// whole file (a chatty server can write megabytes in its first seconds).
/// A command's output as it arrives: the first `head` bytes and the last
/// `tail` bytes, with how many bytes between them were dropped.
struct Collected {
    head: Vec<u8>,
    tail: Vec<u8>,
    head_max: usize,
    tail_max: usize,
    dropped: usize,
}

impl Collected {
    fn new(head_max: usize, tail_max: usize) -> Self {
        Collected { head: Vec::new(), tail: Vec::new(), head_max, tail_max, dropped: 0 }
    }

    fn push(&mut self, bytes: &[u8]) {
        let room = self.head_max.saturating_sub(self.head.len());
        let (to_head, rest) = bytes.split_at(room.min(bytes.len()));
        self.head.extend_from_slice(to_head);
        self.tail.extend_from_slice(rest);
        // Trimmed in batches, so a flood is not copied byte by byte.
        if self.tail.len() > self.tail_max * 2 {
            let cut = self.tail.len() - self.tail_max;
            self.dropped += cut;
            self.tail.drain(..cut);
        }
    }

    fn text(&self) -> String {
        let cut = self.tail.len().saturating_sub(self.tail_max);
        let dropped = self.dropped + cut;
        let head = String::from_utf8_lossy(&self.head);
        let tail = String::from_utf8_lossy(&self.tail[cut..]);
        if dropped == 0 {
            format!("{head}{tail}")
        } else {
            format!("{head}\n… [{dropped} bytes cut from the middle] …\n{tail}")
        }
    }
}

/// Pure — unit-tested. Output longer than `max_chars`: its first third and
/// its last two thirds, the middle replaced by a note. The end weighs more:
/// a failing build or test run prints its error last.
pub fn head_and_tail(output: &str, max_chars: usize) -> String {
    let count = output.chars().count();
    if count <= max_chars {
        return output.to_string();
    }
    let head_chars = max_chars / 3;
    let tail_chars = max_chars - head_chars;
    let head: String = output.chars().take(head_chars).collect();
    let tail: String = output.chars().skip(count - tail_chars).collect();
    let lines_cut = output.chars().skip(head_chars).take(count - head_chars - tail_chars).filter(|c| *c == '\n').count();
    format!("{head}\n… [output cut: {} characters, about {lines_cut} lines, from the middle] …\n{tail}", count - head_chars - tail_chars)
}

fn log_tail(path: &Path, max_chars: usize) -> String {
    use std::io::{Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else { return String::new() };
    let len = file.metadata().map_or(0, |m| m.len());
    let keep = (max_chars as u64).saturating_mul(4);
    let cut = len > keep && file.seek(SeekFrom::Start(len - keep)).is_ok();
    let mut bytes = Vec::new();
    let _ = file.take(keep).read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes);
    let count = text.chars().count();
    if cut || count > max_chars {
        text.chars().skip(count.saturating_sub(max_chars)).collect::<String>() + "\n… [truncated]"
    } else {
        text.into_owned()
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use crate::tools::testing::temp_dir;

    fn shell(label: &str) -> RunShell {
        RunShell::new(Ctx::new(&temp_dir(label), false))
    }

    #[test]
    fn a_program_that_wanted_a_terminal_is_recognised() {
        for sign in [
            "stty: stdin: not a tty",
            "stty: stdin: Inappropriate ioctl for device",
            "_curses.error: setupterm: could not find terminal",
            "Error opening terminal: dumb.",
            "termios.error: (25, 'Inappropriate ioctl for device')",
            "stdin is not a terminal",
            "Input is not a terminal (fd=0).",
        ] {
            assert!(needs_terminal(sign), "{sign}");
        }
        for plain in ["exit 0", "3 passed", "terminal velocity", "a tty-like word", "the input device is not a TTY"] {
            assert!(!needs_terminal(plain), "{plain}");
        }
    }

    #[test]
    fn a_helper_s_context_says_it_has_no_run_terminal() {
        let ctx = crate::tools::Ctx::new(&std::env::temp_dir(), false);
        assert!(!ctx.terminal_check.load(Ordering::SeqCst), "off unless the session turns it on");
        ctx.terminal_check.store(true, Ordering::SeqCst);
        assert!(!ctx.limited_to(&[]).terminal_check.load(Ordering::SeqCst), "helpers get no run_terminal");
    }

    #[cfg(unix)]
    #[test]
    fn a_guarded_run_gets_the_note_too() {
        let ctx = crate::tools::Ctx::new(&std::env::temp_dir(), false);
        ctx.terminal_check.store(false, Ordering::SeqCst);
        let Some(shell) = RunShell::guarded(ctx) else { return }; // no sandbox here
        let text = shell.run(&json!({ "command": "echo 'Error opening terminal: unknown.'" })).text;
        assert!(text.contains("This program needs a terminal, so this run didn't check it; say it wasn't checked."), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn the_terminal_note_comes_once_with_the_right_wording() {
        let ctx = crate::tools::Ctx::new(&std::env::temp_dir(), false);
        ctx.terminal_check.store(true, Ordering::SeqCst);
        let shell = RunShell::new(ctx.clone());
        let cmd = json!({ "command": "echo 'Error opening terminal: unknown.'" });
        let first = shell.run(&cmd).text;
        assert!(
            first.contains("This program needs a terminal, so this run didn't check it. Use run_terminal, or say it wasn't checked."),
            "{first}"
        );
        assert!(!shell.run(&cmd).text.contains("needs a terminal"), "only once");
        let off = RunShell::new({
            let c = crate::tools::Ctx::new(&std::env::temp_dir(), false);
            c.terminal_check.store(false, std::sync::atomic::Ordering::SeqCst);
            c
        });
        let text = off.run(&cmd).text;
        assert!(text.contains("This program needs a terminal, so this run didn't check it; say it wasn't checked."), "{text}");
        assert!(!RunShell::new(ctx).run(&json!({ "command": "echo fine" })).text.contains("needs a terminal"));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn check_only_runs_commands_but_cannot_write_the_project() {
        let dir = temp_dir("guarded");
        std::fs::write(dir.join("a.txt"), "before\n").unwrap();
        let s = RunShell::guarded(Ctx::new(&dir, false)).expect("sandbox-exec on macOS");
        let read = s.run(&json!({ "command": "cat a.txt && echo ran" }));
        assert!(read.ok && read.text.contains("before") && read.text.contains("ran"), "{}", read.text);
        for attempt in ["echo after > a.txt", "rm a.txt", "touch b.txt", "mkdir sub"] {
            let r = s.run(&json!({ "command": attempt }));
            assert!(!r.text.starts_with("exit 0"), "{attempt}: {}", r.text);
        }
        assert_eq!(std::fs::read_to_string(dir.join("a.txt")).unwrap(), "before\n");
        assert!(!dir.join("b.txt").exists() && !dir.join("sub").exists());
        // Writing outside the project still works, as a build or test needs.
        let out = std::env::temp_dir().join(format!("rak-guard-out-{}", std::process::id()));
        let r = s.run(&json!({ "command": format!("echo ok > '{}' && cat '{}'", out.display(), out.display()) }));
        assert!(r.text.starts_with("exit 0") && r.text.contains("ok"), "{}", r.text);
        let _ = std::fs::remove_file(out);
        assert!(!s.run(&json!({ "command": "npm start" })).ok, "no background servers");
    }

    /// A path in the home folder, outside every place the fence leaves open.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    fn outside(label: &str) -> PathBuf {
        PathBuf::from(std::env::var("HOME").unwrap()).join(format!(".rak-fence-{label}-{}", std::process::id()))
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn a_command_nobody_was_asked_about_writes_only_in_the_project() {
        if !fence::works() {
            return; // already inside a sandbox, or a kernel without Landlock
        }
        let s = shell("fence");
        let target = outside("shell");
        let command = format!(
            "echo in > in.txt; t=\"${{TMPDIR:-/tmp}}/rak-fence-$$\"; echo x > \"$t\" && rm \"$t\" && echo temp-ok; echo x > '{}'",
            target.display()
        );
        let r = s.run_unasked(&json!({ "command": command }));
        let written = std::fs::remove_file(&target).is_ok();
        assert!(!written, "the fence let a write out");
        assert!(r.text.contains("temp-ok") && r.text.contains(fence::STOPPED), "{}", r.text);
        assert_eq!(std::fs::read_to_string(s.ctx.cwd.join("in.txt")).unwrap(), "in\n");

        // The same for a command left running in the background.
        let r = s.run_unasked(&json!({ "command": format!("echo x > '{}'", target.display()), "background": true }));
        assert!(std::fs::remove_file(&target).is_err() && r.text.contains(fence::STOPPED), "{}", r.text);

        // A command a person said yes to is not fenced.
        assert!(s.run(&json!({ "command": format!("echo x > '{}'", target.display()) })).ok);
        assert!(std::fs::remove_file(&target).is_ok(), "an approved command was fenced");
    }

    /// Landlock's own traps: a move between two folders is a right of its
    /// own, and a folder can't be closed inside an open one.
    #[cfg(target_os = "linux")]
    #[test]
    fn on_linux_moves_inside_the_project_work_and_keys_inside_it_stay_closed() {
        if !fence::works() {
            return; // a kernel without Landlock
        }
        let home = crate::tools::real_path(&temp_dir("fence-linux"));
        for dir in [".ssh", "a", "b"] {
            std::fs::create_dir_all(home.join(dir)).unwrap();
        }
        std::fs::write(home.join(".ssh/key"), "secret").unwrap();
        std::fs::write(home.join("a/file"), "x").unwrap();
        let profile = fence::fence(std::slice::from_ref(&home), &[home.join(".ssh")]);
        let run = |command: &str| {
            let out = shell_command(command, &home, Some(&profile)).output().unwrap();
            (out.status.success(), String::from_utf8_lossy(&out.stderr).to_string())
        };
        assert!(run("mv a/file b/file && mkdir b/new && echo y >> b/file && rm -r b/new").0, "a move between two open folders");
        assert_eq!(std::fs::read_to_string(home.join("b/file")).unwrap(), "xy\n");
        let (ok, err) = run("echo stolen > .ssh/key");
        assert!(!ok && err.contains("Permission denied"), "{err}");
        assert!(!run("rm -rf .ssh").0 && !run("mv .ssh b/ssh").0 && !run("mv b/file .ssh/file").0);
        assert_eq!(std::fs::read_to_string(home.join(".ssh/key")).unwrap(), "secret");
        // Everything a fenced command starts is fenced too.
        assert!(!run("sh -c 'sh -c \"echo x > .ssh/other\"'").0 && !home.join(".ssh/other").exists());
        if Command::new("git").arg("--version").output().is_ok() {
            let (ok, err) = run("cd a && git init -q . && git -c user.name=t -c user.email=t@t commit -q --allow-empty -m first");
            assert!(ok, "git inside the fence: {err}");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_fenced_helper_keeps_to_its_lane_and_to_the_project() {
        if !fence::works() {
            return;
        }
        let dir = temp_dir("fence-lane");
        std::fs::create_dir_all(dir.join("lane")).unwrap();
        let s = RunShell::for_lane(Ctx::new(&dir, false).limited_to(&["lane".to_string()])).unwrap();
        let target = outside("lane");
        let r = s.run_unasked(&json!({ "command": format!("echo a > lane/a; echo b > b; echo c > '{}'", target.display()) }));
        assert!(std::fs::remove_file(&target).is_err(), "{}", r.text);
        assert!(dir.join("lane/a").exists() && !dir.join("b").exists(), "{}", r.text);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_sandbox_probe_succeeds_outside_another_sandbox() {
        assert!(sandbox_works(&[temp_dir("probe")]));
    }

    #[test]
    fn the_guard_profile_locks_each_folder_and_quotes_paths() {
        let p = fence::profile(None, &[], &[PathBuf::from("/a b/proj"), PathBuf::from("/x\"y")], &[]);
        assert!(p.contains("(allow default)"));
        assert!(p.contains("(deny file-write* (subpath \"/a b/proj\") (subpath \"/x\\\"y\"))"), "{p}");
    }

    #[test]
    fn output_and_exit_code_come_back_with_stderr_included() {
        let r = shell("out").run(&json!({ "command": "echo out; echo err 1>&2; exit 3" }));
        assert!(r.ok);
        assert!(r.text.starts_with("exit 3\n"), "{}", r.text);
        assert!(r.text.contains("out") && r.text.contains("err"));
    }

    #[test]
    fn runs_in_the_project_folder_by_default() {
        let s = shell("cwd");
        let r = s.run(&json!({ "command": "pwd" }));
        assert_eq!(r.text, format!("exit 0\n{}\n", s.ctx.cwd.display()));
    }

    #[test]
    fn a_command_past_its_timeout_is_killed_with_what_it_printed() {
        let started = Instant::now();
        let r = shell("timeout").run(&json!({ "command": "echo begun; sleep 30", "timeout_seconds": 1 }));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(r.text.contains("Killed after 1 s") && r.text.contains("begun"), "{}", r.text);
    }

    #[test]
    fn the_timeout_kills_grandchildren_too() {
        let s = shell("tree");
        let marker = s.ctx.cwd.join("alive");
        s.run(&json!({ "command": "(sleep 2; touch alive) & sleep 30", "timeout_seconds": 1 }));
        std::thread::sleep(Duration::from_millis(2_500));
        assert!(!marker.exists(), "the grandchild outlived the kill");
    }

    #[test]
    fn a_child_left_in_the_background_does_not_hold_the_run() {
        let started = Instant::now();
        let r = shell("bg-child").run(&json!({ "command": "sleep 20 & echo started" }));
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(r.text.contains("started") && r.text.contains("still running"), "{}", r.text);
    }

    #[test]
    fn background_mode_returns_with_pid_and_startup_output() {
        let mut s = shell("background");
        s.background_grace = Duration::from_millis(400);
        let r = s.run(&json!({ "command": "echo listening; sleep 20", "background": true }));
        assert!(r.text.starts_with("started in background (pid "), "{}", r.text);
        assert!(r.text.contains("listening"));
    }

    #[cfg(unix)]
    #[test]
    fn background_jobs_are_listed_and_stopped_with_what_they_started() {
        let ctx = Ctx::new(&temp_dir("jobs"), false);
        let mut s = RunShell::new(ctx.clone());
        s.background_grace = Duration::from_millis(400);
        // A server that starts a child of its own, as `npm run dev` starts node.
        s.run(&json!({ "command": "sleep 30 & echo listening; wait", "background": true }));
        let jobs = ctx.jobs.running();
        assert_eq!(jobs.len(), 1);
        assert_eq!(jobs[0].command, "sleep 30 & echo listening; wait");
        assert!(jobs[0].log.exists());
        ctx.jobs.stop(jobs[0].pid).unwrap();
        let gone = Instant::now();
        while !ctx.jobs.running().is_empty() && gone.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(ctx.jobs.running().is_empty(), "stopped");
        assert!(!ctx.jobs.list()[0].running, "still listed, as ended");
        assert!(ctx.jobs.stop(1).is_err(), "not one of ours");
    }

    #[test]
    fn long_output_keeps_its_start_and_its_end() {
        let mut s = shell("long");
        s.max_output_chars = 90;
        let r = s.run(&json!({ "command": "echo first-line; yes line | head -n 5000; echo 'error: the real failure'" }));
        assert!(r.text.contains("first-line"), "{}", r.text);
        assert!(r.text.ends_with("error: the real failure\n"), "the error at the end survives: {}", r.text);
        assert!(r.text.contains("from the middle"), "{}", r.text);
        assert!(r.text.len() < 400, "{}", r.text);
    }

    #[test]
    fn head_and_tail_cuts_only_the_middle() {
        assert_eq!(head_and_tail("short", 10), "short");
        let text = format!("start\n{}end", "x\n".repeat(100));
        let cut = head_and_tail(&text, 30);
        assert!(cut.starts_with("start\n") && cut.ends_with("x\nend"), "{cut}");
        assert!(cut.contains("lines, from the middle"), "{cut}");
    }

    #[test]
    fn servers_are_spotted_but_lookalikes_are_not() {
        assert!(looks_like_long_lived_server("npm run dev"));
        assert!(looks_like_long_lived_server("python3 -m http.server 8080"));
        assert!(looks_like_long_lived_server("vite"));
        assert!(!looks_like_long_lived_server("grep vite package.json"));
        assert!(!looks_like_long_lived_server("npm start && echo done"));
        assert!(!looks_like_long_lived_server("npm test"));
        assert!(!looks_like_long_lived_server("vitest run"));
    }

    #[test]
    fn one_shot_subcommands_of_server_tools_run_in_the_foreground() {
        assert!(!looks_like_long_lived_server("vite build"));
        assert!(!looks_like_long_lived_server("npx vite build --mode staging"));
        assert!(!looks_like_long_lived_server("flask run --help"));
        assert!(!looks_like_long_lived_server("uvicorn --version"));
        assert!(looks_like_long_lived_server("vite preview"));
        assert!(looks_like_long_lived_server("vite --port 3000"));
        assert!(looks_like_long_lived_server("uvicorn app:app --reload"));
    }

    fn logs_in(dir: &Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| p.file_name().unwrap().to_string_lossy().starts_with("run_shell-"))
            .collect()
    }

    fn background_shell(label: &str) -> (RunShell, PathBuf) {
        let mut s = shell(label);
        let logs = s.ctx.cwd.join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        s.log_dir = logs.clone();
        (s, logs)
    }

    #[test]
    fn background_mode_returns_once_the_startup_output_settles() {
        let (mut s, _) = background_shell("bg-early");
        s.background_grace = Duration::from_secs(5);
        let started = Instant::now();
        let r = s.run(&json!({ "command": "echo listening; sleep 20", "background": true }));
        assert!(r.text.contains("still running") && r.text.contains("listening"), "{}", r.text);
        assert!(started.elapsed() < Duration::from_secs(2), "waited {:?}", started.elapsed());
    }

    #[test]
    fn a_server_that_prints_a_banner_then_crashes_is_reported_as_ended() {
        let (s, _) = background_shell("bg-crash");
        let r = s.run(&json!({ "command": "echo banner; sleep 0.5; echo boom; exit 3", "background": true }));
        assert!(r.text.starts_with("exit 3") && r.text.contains("boom"), "{}", r.text);
    }

    #[test]
    fn a_background_command_that_finishes_leaves_no_log_and_no_zombie() {
        let (mut s, logs) = background_shell("bg-reap");
        s.background_grace = Duration::from_millis(300);
        let quick = s.run(&json!({ "command": "echo done", "background": true }));
        assert!(quick.text.starts_with("exit 0"), "{}", quick.text);
        assert!(logs_in(&logs).is_empty(), "a log nobody was told about is removed at once");

        let slow = s.run(&json!({ "command": "sleep 1", "background": true }));
        let pid: String = slow.text.split("pid ").nth(1).unwrap().chars().take_while(char::is_ascii_digit).collect();
        assert_eq!(logs_in(&logs).len(), 1, "a running command keeps its log");
        std::thread::sleep(Duration::from_millis(1_800));
        let ps = Command::new("ps").args(["-o", "stat=", "-p", &pid]).output().unwrap();
        assert!(String::from_utf8_lossy(&ps.stdout).trim().is_empty(), "pid {pid} was not reaped");
        drop(s);
        assert!(logs_in(&logs).is_empty(), "logs of finished commands go when the tool does");
    }

    #[test]
    fn a_flood_of_background_output_is_read_from_its_end() {
        let (mut s, _) = background_shell("bg-flood");
        s.max_output_chars = 100;
        s.background_grace = Duration::from_millis(800);
        let r = s.run(&json!({ "command": "head -c 3000000 /dev/zero | tr '\\0' a; echo; echo last-line; sleep 20", "background": true }));
        assert!(r.text.contains("last-line") && r.text.contains("[truncated]"), "{}", r.text);
        assert!(r.text.len() < 600);
    }

    #[test]
    fn timeouts_are_clamped() {
        let d = Duration::from_secs(120);
        assert_eq!(effective_timeout(None, d), d);
        assert_eq!(effective_timeout(Some(5_000), d), Duration::from_secs(900));
        assert_eq!(effective_timeout(Some(-4), d), Duration::from_secs(1));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_lane_shell_writes_only_its_lane() {
        let dir = temp_dir("lane");
        std::fs::create_dir_all(dir.join("frontend")).unwrap();
        std::fs::create_dir_all(dir.join("backend")).unwrap();
        let ctx = Ctx::new(&dir, false).limited_to(&["frontend".to_string()]);
        let s = RunShell::for_lane(ctx).expect("sandbox-exec on macOS");
        let run = |c: &str| s.run(&json!({ "command": c })).text.starts_with("exit 0");
        assert!(run("echo ok > frontend/a.txt"), "its own lane is writable");
        assert!(!run("echo no > backend/b.txt"), "another lane is not");
        assert!(!run("echo no > top.txt"), "nor the rest of the project");
        assert!(dir.join("frontend/a.txt").exists() && !dir.join("backend/b.txt").exists() && !dir.join("top.txt").exists());
    }
}
