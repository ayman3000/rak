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

pub enum Ended {
    Exited(i32),
    KilledAfterKeys,
    KilledAtTimeout,
    Stopped,
}

pub struct Run {
    pub snapshots: Vec<String>,
    pub final_screen: String,
    pub ended: Ended,
}

#[cfg(unix)]
pub fn run_in_pty(
    command: &str,
    cwd: &Path,
    steps: &[Step],
    rows: u16,
    cols: u16,
    timeout: Duration,
    stopped: &dyn Fn() -> bool,
) -> Result<Run, String> {
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::Mutex;

    let mut master: libc::c_int = -1;
    let mut slave: libc::c_int = -1;
    let mut size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: openpty writes two fds; on failure it returns -1 and writes nothing we use.
    if unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) } != 0 {
        return Err(format!("Could not open a terminal: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: both fds were just opened and are owned here only.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    for fd in [&master, &slave] {
        // SAFETY: setting a flag on an fd we own. Keeps the terminal's ends out of the child.
        unsafe { libc::fcntl(std::os::fd::AsRawFd::as_raw_fd(fd), libc::F_SETFD, libc::FD_CLOEXEC) };
    }
    let io = |fd: &OwnedFd| fd.try_clone().map(Stdio::from).map_err(|e| format!("Could not open a terminal: {e}"));
    let mut cmd = Command::new(super::shell::shell_program());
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
    let mut child = cmd.spawn().map_err(|e| format!("Could not start the command: {e}"))?;
    drop(cmd); // closes our copies of the terminal's child side
    drop(slave);
    let pid = child.id() as libc::pid_t;
    let kill = || unsafe {
        libc::kill(-pid, libc::SIGKILL);
    };

    let mut writer = File::from(master.try_clone().map_err(|e| e.to_string())?);
    let mut reader = File::from(master);
    let output: Arc<Mutex<(Vec<u8>, Instant)>> = Arc::new(Mutex::new((Vec::new(), Instant::now())));
    {
        let output = output.clone();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            // Ends when the child side closes (EIO on Linux, 0 on macOS).
            while let Ok(n) = reader.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut out = output.lock().unwrap();
                out.0.extend_from_slice(&chunk[..n]);
                out.1 = Instant::now();
            }
        });
    }

    let started = Instant::now();
    let mut screen = Screen::new(rows as usize, cols as usize);
    let mut fed = 0;
    let mut feed = |screen: &mut Screen| {
        let out = output.lock().unwrap();
        screen.feed(&out.0[fed..]);
        fed = out.0.len();
    };
    let mut status: Option<i32> = None;
    let exited = |child: &mut std::process::Child, status: &mut Option<i32>| {
        if status.is_none() {
            if let Ok(Some(s)) = child.try_wait() {
                *status = Some(s.code().unwrap_or(-1));
            }
        }
        status.is_some()
    };
    // Waits for output to go quiet, the child to exit, the timeout or a stop.
    let settle = |child: &mut std::process::Child, status: &mut Option<i32>| -> Option<Ended> {
        let since = Instant::now();
        loop {
            if stopped() {
                return Some(Ended::Stopped);
            }
            if started.elapsed() >= timeout {
                return Some(Ended::KilledAtTimeout);
            }
            if exited(child, status) {
                return None;
            }
            let quiet = output.lock().unwrap().1.elapsed() >= QUIET && since.elapsed() >= QUIET;
            if quiet || since.elapsed() >= MAX_SETTLE {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    let mut snapshots = Vec::new();
    let mut end = settle(&mut child, &mut status);
    for step in steps {
        if end.is_some() {
            break;
        }
        match step {
            Step::Screen => {
                feed(&mut screen);
                snapshots.push(screen.text());
            }
            Step::Wait(d) => {
                let until = Instant::now() + *d;
                while Instant::now() < until && end.is_none() {
                    if stopped() {
                        end = Some(Ended::Stopped);
                    } else if started.elapsed() >= timeout {
                        end = Some(Ended::KilledAtTimeout);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            Step::Bytes(bytes) => {
                if status.is_some() {
                    break; // nobody left to type to
                }
                let _ = writer.write_all(bytes);
                end = settle(&mut child, &mut status);
            }
        }
    }
    let ended = match end {
        Some(e) => {
            kill();
            e
        }
        None if exited(&mut child, &mut status) => Ended::Exited(status.unwrap_or(-1)),
        None => {
            kill();
            Ended::KilledAfterKeys
        }
    };
    let _ = child.wait();
    std::thread::sleep(Duration::from_millis(50)); // the last output in flight
    feed(&mut screen);
    Ok(Run { snapshots, final_screen: screen.text(), ended })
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
         into them checks neither the screen nor the keys. After each key it waits for the screen to settle. When \
         the keys run out, a program still running is stopped."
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
        let run = run_in_pty(command, &self.ctx.cwd, &parse_keys(&keys), dim("rows", 24), dim("cols", 80), timeout, &|| stop.requested());
        #[cfg(not(unix))]
        let run: Result<Run, String> = {
            let _ = (keys, timeout, stop);
            Err("run_terminal works on Linux and macOS only.".to_string())
        };
        let run = match run {
            Ok(run) => run,
            Err(e) => return ToolResult::err(e),
        };
        let header = match run.ended {
            Ended::Exited(code) => format!("Exited with code {code}."),
            Ended::KilledAfterKeys => "Still running when the keys ran out: stopped.".to_string(),
            Ended::KilledAtTimeout => format!("Stopped after {} s (timeout).", timeout.as_secs()),
            Ended::Stopped => return ToolResult::err("Stopped by the user before it finished."),
        };
        let mut text = header;
        for (i, snap) in run.snapshots.iter().enumerate() {
            text.push_str(&format!("\n[screen {}]\n{snap}", i + 1));
        }
        text.push_str(&format!("\n[final screen]\n{}", run.final_screen));
        ToolResult::ok(super::shell::head_and_tail(&text, MAX_OUTPUT_CHARS))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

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
        run_in_pty(command, &dir, &keys(list), 24, 80, Duration::from_secs(timeout), &|| false).unwrap()
    }

    // A menu in plain sh: draws two items, moves the marker on "j", quits on "q".
    #[cfg(unix)]
    const MENU: &str = r#"stty -icanon -echo; sel=1; draw() { printf '\033[2J\033[H'; if [ $sel = 1 ]; then printf '> one\r\n  two\r\n'; else printf '  one\r\n> two\r\n'; fi; }; draw; while true; do k=$(dd bs=1 count=1 2>/dev/null); case "$k" in j) sel=2; draw;; q) printf 'bye\r\n'; exit 0;; esac; done"#;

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
    fn the_tool_reports_how_it_ended_and_the_screen() {
        let ctx = crate::tools::Ctx::new(&std::env::temp_dir(), false);
        let tool = RunTerminal::new(ctx);
        let out = tool.run(&serde_json::json!({ "command": MENU, "keys": ["j", "q"] }));
        assert!(out.ok, "{}", out.text);
        assert!(out.text.starts_with("Exited with code 0."), "{}", out.text);
        assert!(out.text.contains("[final screen]\n  one\n> two\nbye"), "{}", out.text);
        assert!(!tool.run(&serde_json::json!({})).ok);
    }
}
