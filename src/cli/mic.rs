//! /mic: speak a request. A recorder already on the computer (ffmpeg, sox's
//! rec, arecord, or RAK_MIC_COMMAND) records until Enter; the recording
//! becomes text (src/stt.rs) and goes into the prompt to read and change,
//! never sent on its own: a misheard word must not run anything. The
//! recording is a temporary file, deleted after.

use super::session::Session;
use super::style::{paint, Style};
use std::io::{Read, Write};
use std::path::Path;
use std::time::{Duration, Instant};

/// The longest recording.
const LONGEST: Duration = Duration::from_secs(300);

/// Pure — unit-tested. The program and arguments that record 16 kHz mono
/// into `out`: RAK_MIC_COMMAND (the path after it), else the first of
/// ffmpeg, rec and arecord that `found` says is installed.
pub fn recorder(mac: bool, own: Option<&str>, found: &dyn Fn(&str) -> bool, out: &str) -> Option<Vec<String>> {
    if let Some(own) = own.map(str::trim).filter(|c| !c.is_empty()) {
        return Some(vec!["sh".into(), "-c".into(), format!("{own} \"$1\""), "rak-mic".into(), out.into()]);
    }
    let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    if found("ffmpeg") {
        let input: &[&str] = if mac { &["-f", "avfoundation", "-i", ":0"] } else { &["-f", "pulse", "-i", "default"] };
        // No -nostdin: "q" on its input is how ffmpeg 8 stops (it was seen
        // ignoring SIGINT and SIGTERM while recording).
        let mut argv = words(&["ffmpeg", "-hide_banner", "-loglevel", "error"]);
        argv.extend(words(input));
        argv.extend(words(&["-ac", "1", "-ar", "16000", "-y", out]));
        return Some(argv);
    }
    if found("rec") {
        return Some(words(&["rec", "-q", "-c", "1", "-r", "16000", out]));
    }
    if !mac && found("arecord") {
        return Some(words(&["arecord", "-q", "-f", "S16_LE", "-c", "1", "-r", "16000", out]));
    }
    None
}

fn on_path(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

enum Ended {
    Done,
    Dropped,
    /// The recorder stopped by itself: what it said.
    Failed(String),
}

pub fn command(s: &mut Session) {
    let color = s.ui.borrow().out_color;
    let dim = |text: &str| paint(color, Style::Dim, text);
    let warn = |text: &str| println!("{}", paint(color, Style::Yellow, text));
    let key = |name: &str| super::settings::key(name);
    let engine = match rak::stt::engine(&key) {
        Ok(engine) => engine,
        Err(why) => return warn(&why),
    };
    if !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        return warn("/mic needs a terminal: Enter ends the recording.");
    }
    let own = key("RAK_MIC_COMMAND");
    if own.is_none() && std::env::var_os("SSH_CONNECTION").is_some() {
        return warn(
            "This chat runs over SSH: the microphone is on the other computer. Set RAK_MIC_COMMAND to a recorder that reaches it.",
        );
    }
    let wav = std::env::temp_dir().join(format!("rak-mic-{}.wav", std::process::id()));
    let wav_text = wav.to_string_lossy().to_string();
    let Some(argv) = recorder(cfg!(target_os = "macos"), own.as_deref(), &on_path, &wav_text) else {
        let install = if cfg!(target_os = "macos") { "brew install ffmpeg" } else { "ffmpeg, sox or alsa-utils from your package manager" };
        return warn(&format!("No recorder found. Install one ({install}), or set RAK_MIC_COMMAND to your own."));
    };
    let _ = std::fs::remove_file(&wav);
    let mut recording = std::process::Command::new(&argv[0]);
    recording.args(&argv[1..]).stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::piped());
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut recording, 0);
    let mut child = match recording.spawn() {
        Ok(child) => child,
        Err(e) => return warn(&format!("{} could not start: {e}", argv[0])),
    };

    let ended = {
        let _raw = super::term::Raw::enter();
        let started = Instant::now();
        let mut err = std::io::stderr();
        loop {
            let _ = write!(err, "\r\x1b[2K{}", dim(&format!("🎙 Listening… {}s  (Enter: done · Esc: drop)", started.elapsed().as_secs())));
            let _ = err.flush();
            if let Ok(Some(_)) = child.try_wait() {
                let mut said = String::new();
                if let Some(mut stderr) = child.stderr.take() {
                    let _ = stderr.read_to_string(&mut said);
                }
                break Ended::Failed(said);
            }
            if started.elapsed() > LONGEST {
                break Ended::Done;
            }
            match super::term::read_byte(Some(200)) {
                Some(b'\r' | b'\n') => break Ended::Done,
                Some(27 | 3) => break Ended::Dropped,
                _ => {}
            }
        }
    };
    let _ = write!(std::io::stderr(), "\r\x1b[2K");
    // "q" (ffmpeg's stop key) and SIGINT (rec, arecord), so the recorder
    // finishes the file's header; then wait for it.
    if let Some(mut input) = child.stdin.take() {
        let _ = input.write_all(b"q\n");
    }
    #[cfg(unix)]
    unsafe {
        libc::kill(-(child.id() as i32), libc::SIGINT);
    }
    let deadline = Instant::now() + Duration::from_secs(3);
    while matches!(child.try_wait(), Ok(None)) && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(50));
    }
    // Still going: the whole group goes, so nothing keeps the mic open.
    #[cfg(unix)]
    if matches!(child.try_wait(), Ok(None)) {
        unsafe {
            libc::kill(-(child.id() as i32), libc::SIGKILL);
        }
    }
    let _ = child.kill();
    let _ = child.wait();

    let finish = |wav: &Path| {
        let _ = std::fs::remove_file(wav);
    };
    match ended {
        Ended::Dropped => {
            finish(&wav);
            return println!("{}", dim("Dropped the recording."));
        }
        Ended::Failed(said) => {
            finish(&wav);
            let said = rak::text::one_line(said.trim(), 160);
            let hint = if cfg!(target_os = "macos") {
                " If macOS asked about the microphone, allow your terminal app (System Settings → Privacy & Security → Microphone)."
            } else {
                ""
            };
            return warn(&format!("The recorder stopped: {}.{hint}", if said.is_empty() { "no reason given" } else { &said }));
        }
        Ended::Done => {}
    }
    if std::fs::metadata(&wav).map(|m| m.len()).unwrap_or(0) <= 44 {
        finish(&wav);
        return warn("Nothing was recorded.");
    }
    println!("{}", dim("Turning it into text…"));
    let language = key("RAK_STT_LANGUAGE");
    let heard = rak::stt::transcribe(&engine, &wav, &key, language.as_deref());
    finish(&wav);
    match heard {
        Ok(text) if text.is_empty() => warn("Heard nothing."),
        Ok(text) => {
            println!("{}", dim("In the prompt: read it, change it if needed, then Enter."));
            s.next_line = Some(text);
        }
        Err(why) => warn(&why),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recorder_is_your_own_or_the_first_installed() {
        let all = |_: &str| true;
        let none = |_: &str| false;
        let mac = recorder(true, None, &all, "/t/a.wav").unwrap();
        assert_eq!(mac[0], "ffmpeg");
        assert!(mac.join(" ").contains("-f avfoundation -i :0 -ac 1 -ar 16000 -y /t/a.wav"));
        assert!(recorder(false, None, &all, "/t/a.wav").unwrap().join(" ").contains("-f pulse -i default"));
        let only_arecord = |p: &str| p == "arecord";
        assert_eq!(recorder(false, None, &only_arecord, "/t/a.wav").unwrap()[0], "arecord");
        assert_eq!(recorder(true, None, &only_arecord, "/t/a.wav"), None, "no arecord on a Mac");
        let own = recorder(true, Some("my-rec --mono"), &none, "/t/a.wav").unwrap();
        assert_eq!(own, ["sh", "-c", "my-rec --mono \"$1\"", "rak-mic", "/t/a.wav"]);
        assert_eq!(recorder(true, None, &none, "/t/a.wav"), None);
    }
}
