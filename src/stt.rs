//! Speech to text, for /mic: a recording (a WAV file) becomes text, through
//! Groq or OpenAI's transcription endpoint or ElevenLabs' Scribe (one
//! multipart upload), or a command of the person's own that takes the file's path and prints text.
//! With no key and no command it looks for an engine on this computer:
//! `hear` on a Mac (Apple's own speech recognition), else whisper.cpp's
//! `whisper-cli` with a model file. Nothing is kept: the recording goes
//! only where this sends it, and with a local engine it goes nowhere.

use serde_json::Value;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum Engine {
    /// An OpenAI-shaped transcription endpoint: its address, the key's
    /// name, the model.
    Api { base: String, key_name: &'static str, model: String },
    /// ElevenLabs' speech to text (Scribe): its own address, header and
    /// field names; the key is ELEVENLABS_API_KEY.
    ElevenLabs { base: String, model: String },
    /// RAK_STT_COMMAND: run with the WAV's path after it; prints the text.
    Command(String),
    /// `hear` on a Mac: Apple's speech recognition, kept on the device, or
    /// (for a language the Mac cannot do itself) through Apple's servers.
    Hear { on_device: bool },
    /// whisper.cpp's `whisper-cli` (the program's name) and its model file.
    Whisper { program: String, model: String },
}

/// The names whisper.cpp's program goes by, newest first.
pub const WHISPER_PROGRAMS: &[&str] = &["whisper-cli", "whisper-cpp"];
/// A model to start with: every language, 148 MB.
pub const WHISPER_MODEL_URL: &str = "https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base.bin";

pub const GROQ_MODEL: &str = "whisper-large-v3-turbo";
pub const OPENAI_MODEL: &str = "gpt-4o-mini-transcribe";
pub const ELEVENLABS_MODEL: &str = "scribe_v2";
pub const ELEVENLABS_KEY: &str = "ELEVENLABS_API_KEY";

/// What to set when nothing can turn speech into text.
pub const NOTHING_SET: &str = "No speech-to-text yet. Put GROQ_API_KEY (free tier), OPENAI_API_KEY or ELEVENLABS_API_KEY in the \
     key file (rak keys set groq), or set RAK_STT_COMMAND to a program of your own. Without a key, \
     rak uses an engine on this computer when it finds one: whisper.cpp (brew install whisper-cpp, or your \
     package manager) or, on a Mac, hear. On a Mac, dictation (press Fn twice) also types into the prompt.";

/// Pure — unit-tested. The engine the settings name: RAK_STT_COMMAND
/// first, then RAK_STT_PROVIDER, then whichever of Groq, OpenAI and
/// ElevenLabs has a key, in that order.
/// RAK_STT_BASE_URL sends the request to another address (a Whisper
/// server of your own that answers as OpenAI does).
pub fn engine(key: &dyn Fn(&str) -> Option<String>) -> Result<Engine, String> {
    let mut chosen = named_engine(key)?;
    if let (Engine::Api { base, .. } | Engine::ElevenLabs { base, .. }, Some(url)) =
        (&mut chosen, key("RAK_STT_BASE_URL").filter(|u| !u.trim().is_empty()))
    {
        *base = url.trim().to_string();
    }
    Ok(chosen)
}

/// Pure — unit-tested. The engine on this computer, when there is one:
/// `hear` on a Mac, else whisper.cpp with `model` (the file found for it).
/// `found` says whether a program is installed; `models` is the folder
/// models are looked for in, named when one is missing.
pub fn local(mac: bool, found: &dyn Fn(&str) -> bool, model: Option<String>, models: &str) -> Result<Engine, String> {
    if mac && found("hear") {
        return Ok(Engine::Hear { on_device: true });
    }
    let Some(program) = WHISPER_PROGRAMS.iter().find(|p| found(p)) else {
        return Err(NOTHING_SET.to_string());
    };
    match model {
        Some(model) => Ok(Engine::Whisper { program: program.to_string(), model }),
        None => Err(format!(
            "{program} is installed but has no model. Get one (148 MB, every language):\n  mkdir -p {models} && curl -L -o {models}/ggml-base.bin {WHISPER_MODEL_URL}\n\
             A bigger one hears better (ggml-small.bin, ggml-large-v3-turbo.bin); RAK_STT_MODEL names a file elsewhere."
        )),
    }
}

/// Pure — unit-tested. `engine`, and when no key or command is set (or
/// RAK_STT_PROVIDER is local) the engine on this computer.
pub fn engine_or_local(key: &dyn Fn(&str) -> Option<String>, local: &dyn Fn() -> Result<Engine, String>) -> Result<Engine, String> {
    let set = |name: &str| key(name).map(|v| v.trim().to_ascii_lowercase()).filter(|v| !v.is_empty());
    if set("RAK_STT_COMMAND").is_none() && set("RAK_STT_PROVIDER").as_deref() == Some("local") {
        return local();
    }
    match engine(key) {
        Err(why) if why == NOTHING_SET => local(),
        other => other,
    }
}

/// Pure — unit-tested. The program and arguments that turn `wav` into
/// text with a local engine. `hear` takes a locale (ar-SA), whisper a
/// language (ar), guessing it when none is given.
pub fn local_argv(engine: &Engine, wav: &str, language: Option<&str>) -> Option<Vec<String>> {
    let language = language.map(str::trim).filter(|l| !l.is_empty());
    let words = |list: &[&str]| list.iter().map(|w| w.to_string()).collect::<Vec<_>>();
    match engine {
        Engine::Hear { on_device } => {
            // -d: on the device only (and no length limit); -p: punctuation.
            let mut argv = words(&["hear", "-p", "-i", wav]);
            if *on_device {
                argv.insert(1, "-d".to_string());
            }
            if let Some(locale) = language.and_then(locale_of) {
                argv.extend(["-l".to_string(), locale]);
            }
            Some(argv)
        }
        Engine::Whisper { program, model } => {
            Some(words(&[program, "-m", model, "-nt", "-np", "-l", language.unwrap_or("auto"), "-f", wav]))
        }
        _ => None,
    }
}

/// A language as Apple names it: "ar" is ar-SA; one already with a region stays.
fn locale_of(language: &str) -> Option<String> {
    if language.contains('-') || language.contains('_') {
        return Some(language.replace('_', "-"));
    }
    let region = match language.to_ascii_lowercase().as_str() {
        "ar" => "SA",
        "en" => "US",
        "fr" => "FR",
        "es" => "ES",
        "de" => "DE",
        "tr" => "TR",
        "it" => "IT",
        "pt" => "BR",
        "nl" => "NL",
        "ru" => "RU",
        "ja" => "JP",
        "ko" => "KR",
        "zh" => "CN",
        _ => return None,
    };
    Some(format!("{}-{region}", language.to_ascii_lowercase()))
}

/// What `hear` says, and `hear_failure` repeats, when the Mac cannot
/// recognise a language by itself (Arabic, on the Mac this was tried on).
pub const NOT_ON_DEVICE: &str = "On-device recognition is not supported";

/// Pure — unit-tested. Why `hear` gave no text, with what to do about
/// it. `killed`: macOS stopped it, which it does when the terminal app
/// does not declare speech recognition (seen under Apple's Terminal;
/// iTerm declares it).
pub fn hear_failure(killed: bool, said: &str) -> String {
    if killed {
        return "macOS stopped hear: this terminal app is not set up for speech recognition (Apple's Terminal is not; iTerm is). \
                Use /mic from iTerm, or install whisper.cpp (brew install whisper-cpp), which works in any terminal."
            .to_string();
    }
    if said.contains(NOT_ON_DEVICE) {
        return format!("{NOT_ON_DEVICE} for this language on this Mac.");
    }
    if said.contains("Dictation are disabled") {
        return "The Mac's speech recognition is off. Turn on Dictation (System Settings → Keyboard → Dictation), then /mic again."
            .to_string();
    }
    let why = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no reason given");
    format!(
        "hear failed: {}. If macOS asked about speech recognition, allow your terminal app (System Settings → Privacy & Security → Speech Recognition).",
        crate::text::one_line(why.trim(), 160)
    )
}

/// Pure — unit-tested. What a local engine printed, as one line of text:
/// whisper's "[BLANK_AUDIO]" and the like are not speech.
pub fn heard(printed: &str) -> String {
    // Apple puts a direction mark before Arabic text.
    let marks = |c: char| c == '\u{200f}' || c == '\u{200e}' || c.is_whitespace();
    let lines = printed.lines().map(|l| l.trim_matches(marks)).filter(|l| !(l.is_empty() || l.starts_with('[') && l.ends_with(']')));
    lines.collect::<Vec<_>>().join(" ")
}

fn named_engine(key: &dyn Fn(&str) -> Option<String>) -> Result<Engine, String> {
    let set = |name: &str| key(name).map(|v| v.trim().to_string()).filter(|v| !v.is_empty());
    if let Some(command) = set("RAK_STT_COMMAND") {
        return Ok(Engine::Command(command));
    }
    let groq = || Engine::Api {
        base: "https://api.groq.com/openai/v1".into(),
        key_name: "GROQ_API_KEY",
        model: set("RAK_STT_MODEL").unwrap_or_else(|| GROQ_MODEL.into()),
    };
    let openai = || Engine::Api {
        base: "https://api.openai.com/v1".into(),
        key_name: "OPENAI_API_KEY",
        model: set("RAK_STT_MODEL").unwrap_or_else(|| OPENAI_MODEL.into()),
    };
    let elevenlabs = || Engine::ElevenLabs {
        base: "https://api.elevenlabs.io/v1".into(),
        model: set("RAK_STT_MODEL").unwrap_or_else(|| ELEVENLABS_MODEL.into()),
    };
    match set("RAK_STT_PROVIDER").map(|p| p.to_ascii_lowercase()).as_deref() {
        Some("groq") => return Ok(groq()),
        Some("openai") => return Ok(openai()),
        Some("elevenlabs") => return Ok(elevenlabs()),
        Some(other) => {
            return Err(format!("RAK_STT_PROVIDER is {other}: rak knows groq, openai, elevenlabs and local (or set RAK_STT_COMMAND)"))
        }
        None => {}
    }
    if set("GROQ_API_KEY").is_some() {
        Ok(groq())
    } else if set("OPENAI_API_KEY").is_some() {
        Ok(openai())
    } else if set(ELEVENLABS_KEY).is_some() {
        Ok(elevenlabs())
    } else {
        Err(NOTHING_SET.to_string())
    }
}

/// Pure — unit-tested. The text in a transcription answer.
pub fn text_of(answer: &Value) -> Option<String> {
    answer["text"].as_str().map(|t| t.trim().to_string())
}

/// The recording at `wav`, as text. `key` reads the key file; `language`
/// (RAK_STT_LANGUAGE: ar, en, …) when detection is wrong.
pub fn transcribe(engine: &Engine, wav: &Path, key: &dyn Fn(&str) -> Option<String>, language: Option<&str>) -> Result<String, String> {
    match engine {
        Engine::Command(command) => {
            let output = std::process::Command::new("sh")
                .arg("-c")
                .arg(format!("{command} \"$1\""))
                .arg("rak-stt")
                .arg(wav)
                .stdin(std::process::Stdio::null())
                .output()
                .map_err(|e| format!("RAK_STT_COMMAND could not run: {e}"))?;
            if !output.status.success() {
                let why = String::from_utf8_lossy(&output.stderr);
                return Err(format!("RAK_STT_COMMAND failed: {}", crate::text::one_line(why.trim(), 160)));
            }
            Ok(String::from_utf8_lossy(&output.stdout).trim().to_string())
        }
        Engine::Hear { .. } | Engine::Whisper { .. } => {
            let argv = local_argv(engine, &wav.to_string_lossy(), language).unwrap_or_default();
            let output = std::process::Command::new(&argv[0])
                .args(&argv[1..])
                .stdin(std::process::Stdio::null())
                .output()
                .map_err(|e| format!("{} could not run: {e}", argv[0]))?;
            if !output.status.success() {
                let said = String::from_utf8_lossy(&output.stderr);
                if matches!(engine, Engine::Hear { .. }) {
                    return Err(hear_failure(output.status.code().is_none(), &said));
                }
                let why = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("no reason given");
                return Err(format!("{} failed: {}.", argv[0], crate::text::one_line(why.trim(), 160)));
            }
            Ok(heard(&String::from_utf8_lossy(&output.stdout)))
        }
        Engine::Api { base, key_name, model } => {
            let mut fields = vec![("model", model.clone()), ("response_format", "json".to_string())];
            if let Some(language) = language.map(str::trim).filter(|l| !l.is_empty()) {
                fields.push(("language", language.to_string()));
            }
            let url = format!("{}/audio/transcriptions", base.trim_end_matches('/'));
            upload(&url, wav, key, key_name, &|secret| ("Authorization", format!("Bearer {secret}")), &fields)
        }
        Engine::ElevenLabs { base, model } => {
            // No "(laughter)" in a request to be typed into the prompt.
            let mut fields = vec![("model_id", model.clone()), ("tag_audio_events", "false".to_string())];
            if let Some(language) = language.map(str::trim).filter(|l| !l.is_empty()) {
                fields.push(("language_code", language.to_string()));
            }
            let url = format!("{}/speech-to-text", base.trim_end_matches('/'));
            upload(&url, wav, key, ELEVENLABS_KEY, &|secret| ("xi-api-key", secret.to_string()), &fields)
        }
    }
}

/// One multipart upload of the recording; the answer's `text`.
fn upload(
    url: &str,
    wav: &Path,
    key: &dyn Fn(&str) -> Option<String>,
    key_name: &str,
    header: &dyn Fn(&str) -> (&'static str, String),
    fields: &[(&str, String)],
) -> Result<String, String> {
    let secret = key(key_name).filter(|k| !k.trim().is_empty()).ok_or_else(|| format!("No {key_name} in the key file."))?;
    let audio = std::fs::read(wav).map_err(|e| format!("The recording could not be read: {e}"))?;
    let boundary = format!("rakstt{:x}", crate::sessions::now_seconds() ^ audio.len() as u64);
    let body = crate::remote::telegram::multipart(&boundary, fields, "file", "speech.wav", &audio);
    let agent = crate::http::builder().timeout_connect(Duration::from_secs(10)).timeout(Duration::from_secs(120)).build();
    let (name, value) = header(secret.trim());
    let sent =
        agent.post(url).set(name, &value).set("Content-Type", &format!("multipart/form-data; boundary={boundary}")).send_bytes(&body);
    let answer: Value = match sent {
        Ok(response) => response.into_json().map_err(|e| format!("An unreadable answer: {e}"))?,
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            let why = serde_json::from_str::<Value>(&text).ok().and_then(|v| why_of(&v)).unwrap_or(text);
            return Err(format!("The transcription failed ({code}): {}", crate::text::one_line(&why, 160)));
        }
        Err(e) => return Err(format!("The transcription service could not be reached: {e}")),
    };
    text_of(&answer).ok_or_else(|| "The answer had no text.".to_string())
}

/// Pure — unit-tested. Why a service refused: OpenAI's and Groq's
/// `error.message`, ElevenLabs' `detail.message` (or `detail` as text).
pub fn why_of(answer: &Value) -> Option<String> {
    let found = [&answer["error"]["message"], &answer["detail"]["message"], &answer["detail"]].into_iter().find_map(Value::as_str);
    found.map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn keys(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| pairs.iter().find(|(k, _)| *k == name).map(|(_, v)| v.to_string())
    }

    #[test]
    fn a_command_comes_first_then_the_named_provider_then_a_key_that_is_there() {
        assert_eq!(
            engine(&keys(&[("RAK_STT_COMMAND", "whisper-cli"), ("GROQ_API_KEY", "g")])).unwrap(),
            Engine::Command("whisper-cli".into())
        );
        assert!(matches!(engine(&keys(&[("GROQ_API_KEY", "g"), ("OPENAI_API_KEY", "o")])).unwrap(),
            Engine::Api { key_name: "GROQ_API_KEY", ref model, .. } if model == GROQ_MODEL));
        assert!(matches!(engine(&keys(&[("RAK_STT_PROVIDER", "OpenAI"), ("GROQ_API_KEY", "g"), ("RAK_STT_MODEL", "whisper-1")])).unwrap(),
            Engine::Api { key_name: "OPENAI_API_KEY", ref model, .. } if model == "whisper-1"));
        assert!(matches!(engine(&keys(&[("OPENAI_API_KEY", "o")])).unwrap(), Engine::Api { key_name: "OPENAI_API_KEY", .. }));
        assert_eq!(engine(&keys(&[])).unwrap_err(), NOTHING_SET);
        assert!(matches!(engine(&keys(&[("GROQ_API_KEY", "g"), ("RAK_STT_BASE_URL", "http://127.0.0.1:9000/v1")])).unwrap(),
            Engine::Api { ref base, .. } if base == "http://127.0.0.1:9000/v1"));
        assert!(engine(&keys(&[("RAK_STT_PROVIDER", "azure")])).unwrap_err().contains("groq, openai, elevenlabs and local"));
        // ElevenLabs: by name, or when its key is the only one there.
        assert_eq!(
            engine(&keys(&[("ELEVENLABS_API_KEY", "e")])).unwrap(),
            Engine::ElevenLabs { base: "https://api.elevenlabs.io/v1".into(), model: ELEVENLABS_MODEL.into() }
        );
        assert!(matches!(engine(&keys(&[("GROQ_API_KEY", "g"), ("ELEVENLABS_API_KEY", "e")])).unwrap(), Engine::Api { .. }));
        assert!(matches!(
            engine(&keys(&[("RAK_STT_PROVIDER", "ElevenLabs"), ("GROQ_API_KEY", "g"), ("RAK_STT_MODEL", "scribe_v3")])).unwrap(),
            Engine::ElevenLabs { ref model, .. } if model == "scribe_v3"
        ));
        let no_key = transcribe(&engine(&keys(&[("RAK_STT_PROVIDER", "elevenlabs")])).unwrap(), Path::new("/none.wav"), &|_| None, None);
        assert_eq!(no_key.unwrap_err(), "No ELEVENLABS_API_KEY in the key file.");
        assert_eq!(why_of(&json!({ "error": { "message": "bad key" } })).as_deref(), Some("bad key"));
        assert_eq!(
            why_of(&json!({ "detail": { "status": "invalid_api_key", "message": "Invalid API key" } })).as_deref(),
            Some("Invalid API key")
        );
        assert_eq!(why_of(&json!({ "detail": "Not found" })).as_deref(), Some("Not found"));
    }

    #[test]
    fn with_no_key_the_engine_on_this_computer_is_used() {
        let all = |_: &str| true;
        let none = |_: &str| false;
        let whisper_only = |p: &str| p == "whisper-cli";
        let model = || Some("/m/ggml-base.bin".to_string());
        assert_eq!(local(true, &all, None, "/m").unwrap(), Engine::Hear { on_device: true }, "a Mac's own engine needs no model");
        assert_eq!(
            local(false, &all, model(), "/m").unwrap(),
            Engine::Whisper { program: "whisper-cli".into(), model: "/m/ggml-base.bin".into() },
            "no hear off a Mac"
        );
        assert_eq!(local(true, &none, model(), "/m").unwrap_err(), NOTHING_SET);
        let no_model = local(true, &whisper_only, None, "/m").unwrap_err();
        assert!(no_model.contains("has no model") && no_model.contains("curl -L -o /m/ggml-base.bin"), "{no_model}");
        let old_name = |p: &str| p == "whisper-cpp";
        assert!(matches!(local(false, &old_name, model(), "/m").unwrap(), Engine::Whisper { ref program, .. } if program == "whisper-cpp"));

        // A key wins; no key, or `local` asked for by name, is this computer.
        let here = || Ok(Engine::Hear { on_device: true });
        assert!(matches!(engine_or_local(&keys(&[("GROQ_API_KEY", "g")]), &here).unwrap(), Engine::Api { .. }));
        assert_eq!(engine_or_local(&keys(&[]), &here).unwrap(), Engine::Hear { on_device: true });
        assert_eq!(
            engine_or_local(&keys(&[("RAK_STT_PROVIDER", "Local"), ("GROQ_API_KEY", "g")]), &here).unwrap(),
            Engine::Hear { on_device: true }
        );
        assert_eq!(
            engine_or_local(&keys(&[("RAK_STT_PROVIDER", "local"), ("RAK_STT_COMMAND", "mine")]), &here).unwrap(),
            Engine::Command("mine".into()),
            "your own program still comes first"
        );
        assert!(engine_or_local(&keys(&[("RAK_STT_PROVIDER", "azure")]), &here).unwrap_err().contains("azure"), "a wrong name is said");

        assert_eq!(
            local_argv(&Engine::Hear { on_device: true }, "/t/a.wav", Some("ar")).unwrap().join(" "),
            "hear -d -p -i /t/a.wav -l ar-SA"
        );
        assert_eq!(
            local_argv(&Engine::Hear { on_device: true }, "/t/a.wav", Some("en_GB")).unwrap().join(" "),
            "hear -d -p -i /t/a.wav -l en-GB"
        );
        assert_eq!(local_argv(&Engine::Hear { on_device: true }, "/t/a.wav", None).unwrap().join(" "), "hear -d -p -i /t/a.wav");
        let whisper = Engine::Whisper { program: "whisper-cli".into(), model: "/m/b.bin".into() };
        assert_eq!(local_argv(&whisper, "/t/a.wav", None).unwrap().join(" "), "whisper-cli -m /m/b.bin -nt -np -l auto -f /t/a.wav");
        assert!(local_argv(&whisper, "/t/a.wav", Some(" ar ")).unwrap().join(" ").contains("-l ar -f"));
        assert_eq!(local_argv(&Engine::Command("x".into()), "/t/a.wav", None), None);

        assert_eq!(heard("\n fix the login page\n and run the tests \n"), "fix the login page and run the tests");
        assert_eq!(heard(" [BLANK_AUDIO]\n"), "");

        assert_eq!(
            local_argv(&Engine::Hear { on_device: false }, "/t/a.wav", Some("ar")).unwrap().join(" "),
            "hear -p -i /t/a.wav -l ar-SA"
        );
        assert_eq!(heard("\u{200f}أصلح صفحة تسجيل الدخول\n"), "أصلح صفحة تسجيل الدخول");
        let arabic = hear_failure(
            false,
            "hear[1:2] No Assistant asset for language ar-SA\nOn-device recognition is not supported for locale 'ar-SA'\n",
        );
        assert!(arabic.starts_with(NOT_ON_DEVICE), "{arabic}");
        // What a real Mac answered: each failure says what to do.
        assert!(hear_failure(true, "").contains("Use /mic from iTerm"));
        let off = hear_failure(false, "Error Domain=kLSRErrorDomain Code=201 \"Siri and Dictation are disabled\" UserInfo={}");
        assert!(off.contains("Turn on Dictation") && !off.contains("kLSR"), "{off}");
        assert!(hear_failure(false, "x\nLocale not supported\n").starts_with("hear failed: Locale not supported."));
    }

    #[test]
    fn the_text_is_read_from_the_answer_and_a_command_prints_it() {
        assert_eq!(text_of(&json!({ "text": " مرحبا، fix the login page \n" })).as_deref(), Some("مرحبا، fix the login page"));
        assert_eq!(text_of(&json!({ "error": "x" })), None);
        let wav = std::env::temp_dir().join(format!("rak-stt-{}.wav", std::process::id()));
        std::fs::write(&wav, "RIFF").unwrap();
        let said = transcribe(&Engine::Command("wc -c <".into()), &wav, &|_| None, None).unwrap();
        assert_eq!(said, "4", "the WAV's path comes after the command");
        assert!(transcribe(&Engine::Command("false".into()), &wav, &|_| None, None).unwrap_err().contains("failed"));
        let _ = std::fs::remove_file(&wav);
    }
}
