//! run_terminal: a command in a real pseudo-terminal, a script of keys, and
//! the screen a person would see. For checking interactive programs, which a
//! piped run_shell can't (no terminal: curses fails, keys are never tried).

use super::screen::Screen;
use super::{int_arg, str_arg, Ctx, Tool, ToolResult};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const GROUP_ID: &str = "terminal";
pub const GROUP_DESCRIPTION: &str = "run an interactive program in a real terminal, send keys, read the screen";
const MAX_WAIT_MS: u64 = 5_000;
const QUIET: Duration = Duration::from_millis(150);
const MAX_SETTLE: Duration = Duration::from_secs(2);
const MAX_TIMEOUT_SECONDS: i64 = 60;
const MAX_OUTPUT_CHARS: usize = 10_000;

pub enum Step {
    Bytes(Vec<u8>),
    Wait(Duration),
    Screen,
}

/// Pure — unit-tested. Named keys (any case) to their bytes; anything else typed as it is.
pub fn parse_keys(keys: &[String]) -> Vec<Step> {
    keys.iter()
        .map(|key| {
            let lower = key.trim().to_lowercase();
            if lower == "<screen>" {
                return Step::Screen;
            }
            if let Some(ms) = lower.strip_prefix("<wait ").and_then(|r| r.strip_suffix('>')).and_then(|n| n.trim().parse::<u64>().ok()) {
                return Step::Wait(Duration::from_millis(ms.min(MAX_WAIT_MS)));
            }
            let named: Option<&[u8]> = match lower.as_str() {
                "<enter>" => Some(b"\r"),
                "<esc>" => Some(b"\x1b"),
                "<tab>" => Some(b"\t"),
                "<backspace>" => Some(b"\x7f"),
                "<up>" => Some(b"\x1b[A"),
                "<down>" => Some(b"\x1b[B"),
                "<right>" => Some(b"\x1b[C"),
                "<left>" => Some(b"\x1b[D"),
                _ => None,
            };
            if let Some(bytes) = named {
                return Step::Bytes(bytes.to_vec());
            }
            if let Some(c) = lower
                .strip_prefix("<ctrl-")
                .and_then(|r| r.strip_suffix('>'))
                .filter(|r| r.len() == 1)
                .and_then(|r| r.bytes().next())
                .filter(u8::is_ascii_lowercase)
            {
                return Step::Bytes(vec![c & 0x1f]);
            }
            Step::Bytes(key.as_bytes().to_vec())
        })
        .collect()
}

/// Pure. `ESC [ A..D` becomes `ESC O A..D` while the program has
/// application cursor keys on (curses' keypad mode reads only that form).
fn arrow_for_mode(bytes: &[u8], app_cursor: bool) -> Vec<u8> {
    match bytes {
        [0x1b, b'[', k @ b'A'..=b'D'] if app_cursor => vec![0x1b, b'O', *k],
        _ => bytes.to_vec(),
    }
}

pub enum Ended {
    Exited(i32),
    Signaled(i32),
    KilledAfterKeys,
    KilledAtTimeout,
    Stopped,
}

pub struct Run {
    pub snapshots: Vec<String>,
    pub final_screen: String,
    /// The full-screen view the program showed last, when it left it before the end.
    pub last_full_screen: Option<String>,
    pub ended: Ended,
    /// Steps not run because the program had already exited.
    pub unsent: usize,
}

/// Opens a terminal of the given size: (our end, the program's end), both close-on-exec.
#[cfg(target_os = "linux")]
fn open_pty(rows: u16, cols: u16) -> std::io::Result<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use std::io::Error;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    // SAFETY: plain libc calls on fds owned here; every fd is wrapped as soon as it exists.
    // O_CLOEXEC at open: no window in which another thread's spawn inherits either end.
    unsafe {
        let m = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
        if m < 0 {
            return Err(Error::last_os_error());
        }
        let master = OwnedFd::from_raw_fd(m);
        if libc::grantpt(m) != 0 || libc::unlockpt(m) != 0 {
            return Err(Error::last_os_error());
        }
        let mut name = [0 as libc::c_char; 128];
        let e = libc::ptsname_r(m, name.as_mut_ptr(), name.len());
        if e != 0 {
            return Err(Error::from_raw_os_error(e));
        }
        let s = libc::open(name.as_ptr(), libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
        if s < 0 {
            return Err(Error::last_os_error());
        }
        let slave = OwnedFd::from_raw_fd(s);
        let size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
        if libc::ioctl(master.as_raw_fd(), libc::TIOCSWINSZ as _, &size) != 0 {
            return Err(Error::last_os_error());
        }
        Ok((master, slave))
    }
}

/// Opens a terminal of the given size: (our end, the program's end), both close-on-exec.
#[cfg(all(unix, not(target_os = "linux")))]
fn open_pty(rows: u16, cols: u16) -> std::io::Result<(std::os::fd::OwnedFd, std::os::fd::OwnedFd)> {
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    let (mut master, mut slave): (libc::c_int, libc::c_int) = (-1, -1);
    let mut size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: openpty writes two fds; on failure it returns -1 and writes nothing we use.
    if unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) } != 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: both fds were just opened and are owned here only.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    // openpty has no close-on-exec flag, so the flag is set just after: a thread
    // that spawns in these few microseconds could still inherit an end. macOS
    // has no atomic way short of a process-wide spawn lock; the window is tiny.
    for fd in [&master, &slave] {
        // SAFETY: setting a flag on an fd we own.
        unsafe { libc::fcntl(fd.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    Ok((master, slave))
}

/// What the reader thread keeps: the screen so far and when output last came.
#[cfg(unix)]
struct Shared {
    screen: Screen,
    last: Instant,
    /// The program has printed something.
    seen: bool,
}

/// The started program. Dropping it, or `finish`, kills its whole group (it
/// leads its own, by setsid) and then reaps it: killed while unreaped, the
/// pid and so the group id cannot have been reused.
#[cfg(unix)]
struct Reaper {
    child: Option<std::process::Child>,
    pid: libc::pid_t,
}

#[cfg(unix)]
impl Reaper {
    fn finish(&mut self) -> std::io::Result<std::process::ExitStatus> {
        let mut child = self.child.take().expect("finished once");
        // SAFETY: a signal to the group of a child not yet reaped.
        unsafe { libc::kill(-self.pid, libc::SIGKILL) };
        child.wait()
    }
}

#[cfg(unix)]
impl Drop for Reaper {
    fn drop(&mut self) {
        if self.child.is_some() {
            let _ = self.finish();
        }
    }
}

#[cfg(unix)]
pub fn run_in_pty(
    command: &str,
    cwd: &Path,
    steps: &[Step],
    (rows, cols): (u16, u16),
    timeout: Duration,
    stopped: &dyn Fn() -> bool,
    fence: Option<&str>,
) -> Result<Run, String> {
    use std::fs::File;
    use std::io::{ErrorKind, Read, Write};
    use std::os::fd::{AsRawFd, OwnedFd};
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::Stdio;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    let (master, slave) = open_pty(rows, cols).map_err(|e| format!("Could not open a terminal: {e}"))?;
    // Non-blocking, so neither a write nor a read can hang past a timeout or a
    // stop; both loops poll. (The reader's clone shares this flag.)
    // SAFETY: changing the status flags of an fd we own.
    unsafe {
        let fd = master.as_raw_fd();
        libc::fcntl(fd, libc::F_SETFL, libc::fcntl(fd, libc::F_GETFL) | libc::O_NONBLOCK);
    }
    let io = |fd: &OwnedFd| fd.try_clone().map(Stdio::from).map_err(|e| format!("Could not open a terminal: {e}"));
    let mut cmd = super::fence::command(super::shell::shell_program(), fence);
    cmd.arg("-c")
        .arg(command)
        .current_dir(cwd)
        .env("TERM", "xterm-256color")
        .env("LINES", rows.to_string())
        .env("COLUMNS", cols.to_string());
    cmd.stdin(io(&slave)?).stdout(io(&slave)?).stderr(io(&slave)?);
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    // Everything that can fail is done before the program starts: from the
    // spawn on, nothing returns early without the guard ending it.
    let mut writer = File::from(master.try_clone().map_err(|e| format!("Could not open a terminal: {e}"))?);
    let mut reader = File::from(master);
    let child = cmd.spawn().map_err(|e| format!("Could not start the command: {e}"))?;
    drop(cmd); // closes our copies of the terminal's child side
    drop(slave);
    let pid = child.id() as libc::pid_t;
    // Ends the program's group and reaps it on every way out, a panic included.
    let mut guard = Reaper { child: Some(child), pid };
    // Whether the program has exited, without reaping it: until it is reaped
    // its pid, and so its group id, cannot be reused, which keeps the group
    // kill safe at the end.
    let exited = || {
        // SAFETY: waitid fills a zeroed siginfo_t; WNOWAIT leaves the child to wait() later.
        unsafe {
            let mut info: libc::siginfo_t = std::mem::zeroed();
            libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) == 0
                && info.si_pid() != 0
        }
    };

    // The reader feeds the screen as output comes, so memory stays the size of
    // the screen however much the program prints.
    let shared = Arc::new(Mutex::new(Shared { screen: Screen::new(rows as usize, cols as usize), last: Instant::now(), seen: false }));
    let quit = Arc::new(AtomicBool::new(false));
    let reading = {
        let (shared, quit) = (shared.clone(), quit.clone());
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            // Ends when the child side closes (EIO on Linux, 0 on macOS), or when told to.
            while !quit.load(Ordering::Relaxed) {
                match reader.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        let mut s = shared.lock().unwrap();
                        s.screen.feed(&chunk[..n]);
                        s.last = Instant::now();
                        s.seen = true;
                    }
                    Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
                    Err(e) if e.kind() == ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
        })
    };

    let started = Instant::now();
    let limit = || {
        if stopped() {
            Some(Ended::Stopped)
        } else if started.elapsed() >= timeout {
            Some(Ended::KilledAtTimeout)
        } else {
            None
        }
    };
    // Waits for output to go quiet, the child to exit, the timeout or a stop.
    // `first`: before the first key, quiet counts only once the program has
    // printed something, so a slow start (an interpreter loading) isn't typed into.
    let settle = |first: bool| -> Option<Ended> {
        let since = Instant::now();
        loop {
            if let Some(e) = limit() {
                return Some(e);
            }
            if exited() {
                return None;
            }
            let quiet = {
                let s = shared.lock().unwrap();
                (s.seen || !first) && s.last.elapsed() >= QUIET && since.elapsed() >= QUIET
            };
            if quiet || since.elapsed() >= MAX_SETTLE {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };
    // Writes as much as the program takes, a piece at a time, giving way to the
    // timeout or a stop when it takes no more (a program that isn't reading).
    let mut type_in = |bytes: &[u8]| -> Option<Ended> {
        let mut off = 0;
        while off < bytes.len() {
            if let Some(e) = limit() {
                return Some(e);
            }
            if exited() {
                return None;
            }
            match writer.write(&bytes[off..]) {
                Ok(n) if n > 0 => off += n,
                Ok(_) => std::thread::sleep(Duration::from_millis(5)),
                Err(e) if e.kind() == ErrorKind::WouldBlock => std::thread::sleep(Duration::from_millis(5)),
                Err(e) if e.kind() == ErrorKind::Interrupted => {}
                Err(_) => return None,
            }
        }
        None
    };

    let mut snapshots = Vec::new();
    let mut unsent = 0;
    let mut end = settle(true);
    #[cfg(test)]
    if tests::PANIC_AFTER_START.with(|p| p.get()) {
        tests::STARTED.with(|s| s.set(pid));
        panic!("injected failure after the program started");
    }
    for (i, step) in steps.iter().enumerate() {
        if end.is_some() {
            break;
        }
        match step {
            Step::Screen => snapshots.push(shared.lock().unwrap().screen.text()),
            Step::Wait(d) => {
                let until = Instant::now() + *d;
                while Instant::now() < until && end.is_none() && !exited() {
                    end = limit();
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            Step::Bytes(bytes) => {
                if exited() {
                    unsent = steps.len() - i; // nobody left to type to
                    break;
                }
                // An arrow follows the program's cursor-key mode, as a real terminal does.
                let app = shared.lock().unwrap().screen.app_cursor_keys();
                let bytes = arrow_for_mode(bytes, app);
                end = type_in(&bytes).or_else(|| settle(false));
            }
        }
    }
    let gone = end.is_none() && exited();
    // Always: whatever the program started and left running (a server sent to
    // the background, a child ignoring the hangup) ends with the call.
    let status = guard.finish().map_err(|e| e.to_string())?;
    let ended = match end {
        Some(e) => e,
        None if gone => match (status.code(), status.signal()) {
            (Some(code), _) => Ended::Exited(code),
            (None, Some(sig)) => Ended::Signaled(sig),
            (None, None) => Ended::Exited(-1),
        },
        None => Ended::KilledAfterKeys,
    };
    // With the group gone the child side closes and the reader reaches the end
    // of the output. A short deadline covers a stray process elsewhere that
    // still holds the child side; the reader is then told to stop.
    let deadline = Instant::now() + Duration::from_millis(300);
    while !reading.is_finished() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(5));
    }
    quit.store(true, Ordering::Relaxed);
    let _ = reading.join();
    let (final_screen, last_full_screen) = {
        let screen = &shared.lock().unwrap().screen;
        (screen.text(), screen.left_full_screen().map(String::from))
    };
    Ok(Run { snapshots, final_screen, last_full_screen, ended, unsent })
}

#[cfg(unix)]
fn signal_name(sig: i32) -> Option<&'static str> {
    Some(match sig {
        libc::SIGHUP => "SIGHUP",
        libc::SIGINT => "SIGINT",
        libc::SIGQUIT => "SIGQUIT",
        libc::SIGILL => "SIGILL",
        libc::SIGABRT => "SIGABRT",
        libc::SIGBUS => "SIGBUS",
        libc::SIGFPE => "SIGFPE",
        libc::SIGKILL => "SIGKILL",
        libc::SIGSEGV => "SIGSEGV",
        libc::SIGPIPE => "SIGPIPE",
        libc::SIGTERM => "SIGTERM",
        _ => return None,
    })
}

#[cfg(not(unix))]
fn signal_name(_sig: i32) -> Option<&'static str> {
    None
}

pub struct RunTerminal {
    ctx: Arc<Ctx>,
}

impl RunTerminal {
    pub fn new(ctx: Arc<Ctx>) -> Self {
        RunTerminal { ctx }
    }
}

impl Tool for RunTerminal {
    fn name(&self) -> &'static str {
        "run_terminal"
    }

    fn description(&self) -> &'static str {
        "Run an interactive program in a real terminal (a pseudo-terminal), type keys into it, and get back the \
         screen a person would see. Use it to check full-screen programs and programs that read keys; piping input \
         into them checks neither the screen nor the keys. It waits for the program to draw before the first key \
         and for the screen to settle after each one. A full-screen program's last view is returned even after it \
         quits. When the keys run out, a program still running is \
         stopped, along with anything it started."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": { "type": "string", "description": "The shell command that starts the program, run in the project folder." },
                "keys": { "type": "array", "items": { "type": "string" }, "description": "Steps in order: text to type, or <enter>, <esc>, <tab>, <up>, <down>, <left>, <right>, <backspace>, <ctrl-c>, <ctrl-d>, <ctrl-x> (any letter), <wait 500> (ms), <screen> (keep the screen at this point)." },
                "rows": { "type": "integer", "description": "Terminal height. Default 24." },
                "cols": { "type": "integer", "description": "Terminal width. Default 80." },
                "timeout_seconds": { "type": "integer", "description": "Seconds before it is stopped. Default 10; up to 60." }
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
        let profile = super::fence::for_command(&self.ctx);
        super::fence::note(self.run_with(args, profile.as_deref()), profile.is_some())
    }
}

impl RunTerminal {
    fn run_with(&self, args: &Value, fence: Option<&str>) -> ToolResult {
        let Some(command) = str_arg(args, "command").map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolResult::err("run_terminal requires a non-empty `command`.");
        };
        let keys: Vec<String> = args
            .get("keys")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(|k| k.as_str().map(String::from)).collect())
            .unwrap_or_default();
        let dim = |name, default: i64| int_arg(args, name).unwrap_or(default).clamp(2, 500) as u16;
        let timeout = Duration::from_secs(int_arg(args, "timeout_seconds").unwrap_or(10).clamp(1, MAX_TIMEOUT_SECONDS) as u64);
        self.ctx.undo.lock().unwrap().command_ran();
        let stop = self.ctx.stop.clone();
        #[cfg(unix)]
        let run = run_in_pty(
            command,
            &self.ctx.cwd,
            &parse_keys(&keys),
            (dim("rows", 24), dim("cols", 80)),
            timeout,
            &|| stop.requested(),
            fence,
        );
        #[cfg(not(unix))]
        let run: Result<Run, String> = {
            let _ = (keys, timeout, stop, fence);
            Err("run_terminal works on Linux and macOS only.".to_string())
        };
        let run = match run {
            Ok(run) => run,
            Err(e) => return ToolResult::err(e),
        };
        let mut text = match run.ended {
            Ended::Exited(code) => format!("Exited with code {code}."),
            Ended::Signaled(sig) => format!("Killed by signal {sig}{}.", signal_name(sig).map(|n| format!(" ({n})")).unwrap_or_default()),
            Ended::KilledAfterKeys => "Still running when the keys ran out: stopped.".to_string(),
            Ended::KilledAtTimeout => format!("Stopped after {} s (timeout).", timeout.as_secs()),
            Ended::Stopped => return ToolResult::err("Stopped by the user before it finished."),
        };
        if run.unsent > 0 {
            let what = if run.unsent == 1 { "step was".to_string() } else { format!("{} steps were", run.unsent) };
            text.push_str(&format!(" It exited before the keys ran out: the last {what} not run."));
        }
        for (i, snap) in run.snapshots.iter().enumerate() {
            text.push_str(&format!("\n[screen {}]\n{snap}", i + 1));
        }
        if let Some(view) = run.last_full_screen.filter(|v| *v != run.final_screen) {
            text.push_str(&format!("\n[last full screen, before the program left it]\n{view}"));
        }
        text.push_str(&format!("\n[final screen]\n{}", run.final_screen));
        ToolResult::ok(super::shell::head_and_tail(&text, MAX_OUTPUT_CHARS))
    }
}

/// Added to the prompt when the terminal group is offered.
pub const TERMINAL_LINE: &str = "\nAn interactive terminal program (full-screen, or reading keys) is checked only in a real \
     terminal: use run_terminal (load the terminal group). Piping input into it checks neither the screen nor the keys.";

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::time::Duration;

    thread_local! {
        /// Test-only: run_in_pty panics once the program has started and drawn.
        pub(super) static PANIC_AFTER_START: Cell<bool> = const { Cell::new(false) };
        /// The pid of the program that was running when it panicked.
        pub(super) static STARTED: Cell<i32> = const { Cell::new(0) };
    }

    fn keys(list: &[&str]) -> Vec<Step> {
        parse_keys(&list.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn named_keys_become_their_bytes() {
        let steps = keys(&[
            "<Enter>",
            "<up>",
            "<down>",
            "<right>",
            "<left>",
            "<esc>",
            "<tab>",
            "<backspace>",
            "<ctrl-c>",
            "<ctrl-d>",
            "<ctrl-a>",
            "hello",
            "<nope>",
        ]);
        let bytes: Vec<Vec<u8>> = steps
            .iter()
            .map(|s| match s {
                Step::Bytes(b) => b.clone(),
                _ => panic!("not bytes"),
            })
            .collect();
        assert_eq!(
            bytes,
            [
                b"\r".to_vec(),
                b"\x1b[A".to_vec(),
                b"\x1b[B".to_vec(),
                b"\x1b[C".to_vec(),
                b"\x1b[D".to_vec(),
                b"\x1b".to_vec(),
                b"\t".to_vec(),
                b"\x7f".to_vec(),
                vec![3],
                vec![4],
                vec![1],
                b"hello".to_vec(),
                b"<nope>".to_vec()
            ]
        );
    }

    #[test]
    fn waits_are_capped_and_screens_kept() {
        let steps = keys(&["<wait 300>", "<wait 99999>", "<screen>"]);
        assert!(matches!(steps[0], Step::Wait(d) if d == Duration::from_millis(300)));
        assert!(matches!(steps[1], Step::Wait(d) if d == Duration::from_millis(5_000)));
        assert!(matches!(steps[2], Step::Screen));
    }

    #[cfg(unix)]
    fn run(command: &str, list: &[&str], timeout: u64) -> Run {
        let dir = std::env::temp_dir();
        run_in_pty(command, &dir, &keys(list), (24, 80), Duration::from_secs(timeout), &|| false, None).unwrap()
    }

    // A menu in plain sh: draws two items, moves the marker on "j", quits on "q".
    #[cfg(unix)]
    const MENU: &str = r#"stty -icanon -echo; sel=1; draw() { printf '\033[2J\033[H'; if [ $sel = 1 ]; then printf '> one\r\n  two\r\n'; else printf '  one\r\n> two\r\n'; fi; }; draw; while true; do k=$(dd bs=1 count=1 2>/dev/null); case "$k" in j) sel=2; draw;; q) printf 'bye\r\n'; exit 0;; esac; done"#;

    #[cfg(unix)]
    #[test]
    fn arrows_follow_the_program_s_cursor_key_mode() {
        // curses' keypad mode turns on application cursor keys: arrows must come as ESC O x.
        let probe = |mode: &str| {
            run(&format!("printf '\\033[?1{mode}'; stty raw -echo; dd bs=3 count=1 2>/dev/null | od -An -tx1"), &["<down>"], 10)
                .final_screen
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        };
        assert!(probe("h").contains("1b 4f 42"), "{}", probe("h"));
        assert!(probe("l").contains("1b 5b 42"), "{}", probe("l"));
    }

    #[cfg(unix)]
    #[test]
    fn a_menu_moves_and_quits() {
        let r = run(MENU, &["<screen>", "j", "q"], 10);
        assert_eq!(r.snapshots, ["> one\n  two"]);
        assert!(r.final_screen.starts_with("  one\n> two\nbye"), "{}", r.final_screen);
        assert!(matches!(r.ended, Ended::Exited(0)));
    }

    #[cfg(unix)]
    #[test]
    fn the_child_has_a_terminal_of_the_given_size() {
        let r = run("[ -t 0 ] && echo tty; stty size", &[], 10);
        assert!(r.final_screen.contains("tty\n24 80"), "{}", r.final_screen);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_still_running_after_the_keys_is_killed() {
        let r = run("echo waiting; sleep 30", &["x"], 10);
        assert!(matches!(r.ended, Ended::KilledAfterKeys));
        assert!(r.final_screen.contains("waiting"));
    }

    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn a_terminal_program_nobody_was_asked_about_is_fenced() {
        if !crate::tools::fence::works() {
            return; // already inside a sandbox
        }
        let tool = RunTerminal::new(crate::tools::Ctx::new(&crate::tools::testing::temp_dir("term-fence"), false));
        let target = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(format!(".rak-fence-term-{}", std::process::id()));
        let r = tool.run_unasked(&json!({ "command": format!("touch in.txt && touch '{}'", target.display()) }));
        let written = std::fs::remove_file(&target).is_ok();
        assert!(!written && r.text.contains(crate::tools::fence::STOPPED), "{}", r.text);
        assert!(tool.ctx.cwd.join("in.txt").exists());
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_keeps_printing_is_killed_at_the_timeout() {
        let started = std::time::Instant::now();
        let r = run("while true; do echo tick; sleep 0.05; done", &[], 1);
        assert!(matches!(r.ended, Ended::KilledAtTimeout));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    // The pty buffer is small: a program that prints a lot before reading a
    // key only gets there if the output is drained as it comes.
    #[cfg(unix)]
    #[test]
    fn a_program_printing_a_lot_before_reading_still_gets_its_key() {
        let r = run("head -c 200000 /dev/zero | tr '\\0' x; read -r k; echo got-$k", &["y", "<enter>"], 20);
        assert!(matches!(r.ended, Ended::Exited(0)));
        assert!(r.final_screen.contains("got-y"), "{}", r.final_screen);
    }

    #[cfg(unix)]
    #[test]
    fn the_first_key_waits_for_a_slow_starting_program() {
        // Silent for 0.5 s (like Python importing curses), then takes keys without echo.
        let r = run("sleep 0.5; stty raw -echo; printf ready; dd bs=1 count=1 >/dev/null 2>&1", &["k"], 10);
        assert_eq!(r.final_screen, "ready", "the key arrived before the program was ready");
    }

    #[cfg(unix)]
    #[test]
    fn a_full_screen_program_that_quits_still_shows_its_last_view() {
        // Like curses: draws in the alternate screen, leaves it on quit.
        let ctx = crate::tools::Ctx::new(&std::env::temp_dir(), false);
        let prog = r#"printf '\033[?1049h\033[H> one\r\n  two'; stty raw -echo; dd bs=1 count=1 >/dev/null 2>&1; printf '\033[?1049l'"#;
        let out = RunTerminal::new(ctx).run(&serde_json::json!({ "command": prog, "keys": ["q"] }));
        assert!(out.text.contains("[last full screen, before the program left it]\n> one\n  two"), "{}", out.text);
    }

    #[cfg(unix)]
    #[test]
    fn the_tool_reports_how_it_ended_and_the_screen() {
        let ctx = crate::tools::Ctx::new(&std::env::temp_dir(), false);
        let tool = RunTerminal::new(ctx);
        let out = tool.run(&serde_json::json!({ "command": MENU, "keys": ["j", "q"] }));
        assert!(out.ok, "{}", out.text);
        assert!(out.text.starts_with("Exited with code 0."), "{}", out.text);
        assert!(out.text.contains("[final screen]\n  one\n> two\nbye"), "{}", out.text);
        assert!(!tool.run(&serde_json::json!({})).ok);
    }

    // C1: a program that never reads fills the terminal's input queue; the
    // write must still give way to the timeout.
    #[cfg(unix)]
    #[test]
    fn keys_a_program_never_reads_do_not_outlast_the_timeout() {
        let text = "a".repeat(100_000);
        let started = std::time::Instant::now();
        let r = run("stty raw -echo; sleep 10", &[text.as_str()], 1);
        assert!(started.elapsed() < Duration::from_secs(3), "took {:?}", started.elapsed());
        assert!(matches!(r.ended, Ended::KilledAtTimeout));
    }

    // I1: whatever the program left behind in its group is gone when the call returns.
    #[cfg(unix)]
    #[test]
    fn leftovers_of_a_program_that_exits_are_killed() {
        let file = std::env::temp_dir().join(format!("rak-pgid-{}-{:?}", std::process::id(), std::thread::current().id()));
        let command = format!("echo $$ > '{}'; (trap '' HUP; sleep 30) & echo started", file.display());
        let started = std::time::Instant::now();
        let r = run(&command, &[], 10);
        assert!(started.elapsed() < Duration::from_secs(2), "took {:?}", started.elapsed());
        assert!(matches!(r.ended, Ended::Exited(0)));
        let pgid: libc::pid_t = std::fs::read_to_string(&file).unwrap().trim().parse().unwrap();
        let _ = std::fs::remove_file(&file);
        let gone = || unsafe { libc::kill(-pgid, 0) } == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        let until = std::time::Instant::now() + Duration::from_secs(2);
        while !gone() && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(gone(), "process group {pgid} still has members");
    }

    #[cfg(unix)]
    #[test]
    fn a_failure_after_the_program_starts_still_ends_its_group_and_reaps_it() {
        PANIC_AFTER_START.with(|p| p.set(true));
        let failed = std::panic::catch_unwind(|| run("(trap '' HUP; sleep 30) & echo started; sleep 30", &[], 10));
        PANIC_AFTER_START.with(|p| p.set(false));
        assert!(failed.is_err());
        let pid = STARTED.with(|s| s.get());
        assert!(pid > 0);
        let gone = |target: libc::pid_t| unsafe { libc::kill(target, 0) } == -1 && std::io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
        // Reaped: not even a zombie is left under its pid.
        assert!(gone(pid), "program {pid} was not reaped");
        let until = std::time::Instant::now() + Duration::from_secs(2);
        while !gone(-pid) && std::time::Instant::now() < until {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(gone(-pid), "process group {pid} still has members");
    }

    // I2: a program that never stops printing ends on time, and only the screen is kept.
    #[cfg(unix)]
    #[test]
    fn a_flood_of_output_ends_on_time() {
        let started = std::time::Instant::now();
        let r = run("yes", &[], 2);
        assert!(started.elapsed() < Duration::from_secs(4), "took {:?}", started.elapsed());
        let lines: Vec<&str> = r.final_screen.lines().collect();
        assert!(lines.len() >= 20 && lines.iter().all(|l| *l == "y" || l.is_empty()), "{}", r.final_screen);
    }

    // M2: a wait ends when the program does.
    #[cfg(unix)]
    #[test]
    fn a_wait_ends_when_the_program_exits() {
        let started = std::time::Instant::now();
        let r = run("sleep 0.2; exit 3", &["<wait 2000>"], 10);
        assert!(matches!(r.ended, Ended::Exited(3)));
        assert!(started.elapsed() < Duration::from_millis(1500), "took {:?}", started.elapsed());
    }

    // M3: a death by a signal is named as one.
    #[cfg(unix)]
    #[test]
    fn a_death_by_signal_is_reported() {
        let tool = RunTerminal::new(crate::tools::Ctx::new(&std::env::temp_dir(), false));
        let out = tool.run(&serde_json::json!({ "command": "kill -9 $$" }));
        assert!(out.text.starts_with("Killed by signal 9"), "{}", out.text);
    }

    // M6: keys left unsent because the program had exited are mentioned.
    #[cfg(unix)]
    #[test]
    fn keys_after_the_program_exits_are_mentioned() {
        let tool = RunTerminal::new(crate::tools::Ctx::new(&std::env::temp_dir(), false));
        let out = tool.run(&serde_json::json!({ "command": "echo hi", "keys": ["a", "<screen>"] }));
        assert!(out.text.starts_with("Exited with code 0."), "{}", out.text);
        assert!(out.text.contains("2 steps were not run"), "{}", out.text);
    }
}
