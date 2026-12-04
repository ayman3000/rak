//! Speech to text, for /mic: a recording (a WAV file) becomes text, through
//! Groq or OpenAI's transcription endpoint (one multipart upload), or a
//! command of the person's own that takes the file's path and prints text.
//! Nothing is kept: the recording goes only where this sends it.

use serde_json::Value;
use std::path::Path;
use std::time::Duration;

#[derive(Debug, Clone, PartialEq)]
pub enum Engine {
    /// An OpenAI-shaped transcription endpoint: its address, the key's
    /// name, the model.
    Api { base: String, key_name: &'static str, model: String },
    /// RAK_STT_COMMAND: run with the WAV's path after it; prints the text.
    Command(String),
}

pub const GROQ_MODEL: &str = "whisper-large-v3-turbo";
pub const OPENAI_MODEL: &str = "gpt-4o-mini-transcribe";

/// What to set when nothing can turn speech into text.
pub const NOTHING_SET: &str = "No speech-to-text yet. Put GROQ_API_KEY (free tier) or OPENAI_API_KEY in the key file \
     (rak keys set groq), or set RAK_STT_COMMAND to a program of your own. On a Mac, dictation \
     (press Fn twice) also types into the prompt.";

/// Pure — unit-tested. The engine the settings name: RAK_STT_COMMAND
/// first, then RAK_STT_PROVIDER, then whichever of Groq and OpenAI has a key.
/// RAK_STT_BASE_URL sends the request to another address (a Whisper
/// server of your own that answers as OpenAI does).
pub fn engine(key: &dyn Fn(&str) -> Option<String>) -> Result<Engine, String> {
    let mut chosen = named_engine(key)?;
    if let (Engine::Api { base, .. }, Some(url)) = (&mut chosen, key("RAK_STT_BASE_URL").filter(|u| !u.trim().is_empty())) {
        *base = url.trim().to_string();
    }
    Ok(chosen)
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
    match set("RAK_STT_PROVIDER").map(|p| p.to_ascii_lowercase()).as_deref() {
        Some("groq") => return Ok(groq()),
        Some("openai") => return Ok(openai()),
        Some(other) => return Err(format!("RAK_STT_PROVIDER is {other}: rak knows groq and openai (or set RAK_STT_COMMAND)")),
        None => {}
    }
    if set("GROQ_API_KEY").is_some() {
        Ok(groq())
    } else if set("OPENAI_API_KEY").is_some() {
        Ok(openai())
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
        Engine::Api { base, key_name, model } => {
            let secret = key(key_name).filter(|k| !k.trim().is_empty()).ok_or_else(|| format!("No {key_name} in the key file."))?;
            let audio = std::fs::read(wav).map_err(|e| format!("The recording could not be read: {e}"))?;
            let mut fields = vec![("model", model.clone()), ("response_format", "json".to_string())];
            if let Some(language) = language.map(str::trim).filter(|l| !l.is_empty()) {
                fields.push(("language", language.to_string()));
            }
            let boundary = format!("rakstt{:x}", crate::sessions::now_seconds() ^ audio.len() as u64);
            let body = crate::remote::telegram::multipart(&boundary, &fields, "file", "speech.wav", &audio);
            let agent = crate::http::builder().timeout_connect(Duration::from_secs(10)).timeout(Duration::from_secs(120)).build();
            let sent = agent
                .post(&format!("{}/audio/transcriptions", base.trim_end_matches('/')))
                .set("Authorization", &format!("Bearer {}", secret.trim()))
                .set("Content-Type", &format!("multipart/form-data; boundary={boundary}"))
                .send_bytes(&body);
            let answer: Value = match sent {
                Ok(response) => response.into_json().map_err(|e| format!("An unreadable answer: {e}"))?,
                Err(ureq::Error::Status(code, response)) => {
                    let text = response.into_string().unwrap_or_default();
                    let why = serde_json::from_str::<Value>(&text)
                        .ok()
                        .and_then(|v| v["error"]["message"].as_str().map(str::to_string))
                        .unwrap_or(text);
                    return Err(format!("The transcription failed ({code}): {}", crate::text::one_line(&why, 160)));
                }
                Err(e) => return Err(format!("The transcription service could not be reached: {e}")),
            };
            text_of(&answer).ok_or_else(|| "The answer had no text.".to_string())
        }
    }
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
        assert!(engine(&keys(&[("RAK_STT_PROVIDER", "azure")])).unwrap_err().contains("groq and openai"));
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
