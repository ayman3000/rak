//! /mic: speak a request. A recorder already on the computer (ffmpeg, sox's
//! rec, arecord, or RAK_MIC_COMMAND) records until Enter; the recording
//! becomes text (src/stt.rs) and goes into the prompt to read and change,
//! never sent on its own: a misheard word must not run anything. The
//! recording is a temporary file, deleted after.

use super::session::Session;
use super::style::{paint, Style};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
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

/// Where whisper.cpp models are looked for: $XDG_DATA_HOME/rak/whisper,
/// else ~/.local/share/rak/whisper.
fn models_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("XDG_DATA_HOME").map(|d| d.join("rak").join("whisper")).or_else(|| var("HOME").map(|h| h.join(".local/share/rak/whisper")))
}

/// Pure — unit-tested. The model file for whisper.cpp: the one named
/// (RAK_STT_MODEL, when it is a file), else the biggest `.bin` in `dir`:
/// a bigger model hears better.
pub fn whisper_model(named: Option<&str>, dir: &Path) -> Option<String> {
    if let Some(named) = named.map(str::trim).filter(|n| !n.is_empty()) {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        let path = match (named.strip_prefix("~/"), home) {
            (Some(rest), Some(home)) => home.join(rest),
            _ => PathBuf::from(named),
        };
        if path.is_file() {
            return Some(path.to_string_lossy().to_string());
        }
    }
    let mut models: Vec<(u64, PathBuf)> = std::fs::read_dir(dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "bin"))
        .filter_map(|p| Some((std::fs::metadata(&p).ok()?.len(), p)))
        .collect();
    models.sort();
    models.pop().map(|(_, path)| path.to_string_lossy().to_string())
}

/// The speech-to-text engine on this computer, when no key is set.
fn local_engine(named: Option<String>) -> Result<rak::stt::Engine, String> {
    let dir = models_dir().unwrap_or_else(|| PathBuf::from("."));
    let model = whisper_model(named.as_deref(), &dir);
    rak::stt::local(cfg!(target_os = "macos"), &super::term::on_path, model, &dir.to_string_lossy())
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
    let engine = match rak::stt::engine_or_local(&key, &|| local_engine(key("RAK_STT_MODEL"))) {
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
    let Some(argv) = recorder(cfg!(target_os = "macos"), own.as_deref(), &super::term::on_path, &wav_text) else {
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
    let how = match &engine {
        rak::stt::Engine::Hear { .. } => " (on this Mac, with hear)",
        rak::stt::Engine::Whisper { .. } => " (on this computer, with whisper.cpp)",
        _ => "",
    };
    println!("{}", dim(&format!("Turning it into text{how}…")));
    let language = key("RAK_STT_LANGUAGE");
    let mut heard = rak::stt::transcribe(&engine, &wav, &key, language.as_deref());
    // The Mac's own engine can be off or refused: whisper.cpp, when it is
    // here with a model, hears the same recording.
    // Apple's servers, for a language the Mac cannot do itself, only when
    // whisper.cpp is not here to keep the recording on this computer.
    if let (rak::stt::Engine::Hear { .. }, Err(why)) = (&engine, &heard) {
        let dir = models_dir().unwrap_or_else(|| PathBuf::from("."));
        let model = whisper_model(key("RAK_STT_MODEL").as_deref(), &dir);
        if let Ok(whisper) = rak::stt::local(false, &super::term::on_path, model, &dir.to_string_lossy()) {
            println!("{}", dim(&format!("{why} Using whisper.cpp instead…")));
            heard = rak::stt::transcribe(&whisper, &wav, &key, language.as_deref());
        } else if why.starts_with(rak::stt::NOT_ON_DEVICE) {
            println!("{}", dim(&format!("{why} Sending the recording to Apple's speech service instead (short requests only)…")));
            heard = rak::stt::transcribe(&rak::stt::Engine::Hear { on_device: false }, &wav, &key, language.as_deref());
        }
    }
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

    #[test]
    fn the_whisper_model_is_the_named_file_or_the_biggest_in_the_folder() {
        let dir = std::env::temp_dir().join(format!("rak-whisper-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(whisper_model(None, &dir), None, "an empty folder");
        assert_eq!(whisper_model(None, &dir.join("missing")), None);
        std::fs::write(dir.join("ggml-base.bin"), "12").unwrap();
        std::fs::write(dir.join("ggml-small.bin"), "12345").unwrap();
        std::fs::write(dir.join("notes.txt"), "1234567890").unwrap();
        assert!(whisper_model(None, &dir).unwrap().ends_with("ggml-small.bin"), "the biggest model, not another file");
        let named = dir.join("ggml-base.bin");
        assert_eq!(whisper_model(Some(&named.to_string_lossy()), &dir), Some(named.to_string_lossy().to_string()));
        assert!(whisper_model(Some("scribe_v2"), &dir).unwrap().ends_with("ggml-small.bin"), "a cloud model's name is not a file");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
