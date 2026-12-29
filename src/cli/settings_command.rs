//! `/settings` in a chat and `rak settings`: every setting rak reads from
//! ~/.config/rak/.env, picked from a list and changed there, so nobody has to
//! open the file. Keys go through `/key` (pasted, never shown); the default
//! provider and model through `rak setup`, which asks for the key too.

use super::add_key::{self, Target};
use super::keys_command::write_private;
use super::picker::{self, Choice, Picked};
use super::settings::{give_key, global_key_file, home, key, key_source, TEMPLATE};
use super::setup::set_lines;
use super::style::{paint, Style};
use super::welcome::short_path;
use std::io::Write;

/// How a setting's new value is chosen.
pub enum Kind {
    /// The default provider and model: `rak setup`.
    Setup,
    /// One of these values (value, what it means); `typed`: another may be typed.
    Options { options: &'static [(&'static str, &'static str)], typed: bool },
    /// On or off: off is saved as 0, on as 1; the setting's `default` is saved as nothing.
    OnOff,
    /// A whole number, with some to pick from.
    Number { presets: &'static [&'static str], unit: &'static str },
    /// A provider's name.
    Provider,
    /// A model of the provider another setting names (that of RAK_PROVIDER when it names none).
    Model { provider_setting: &'static str },
    /// Typed in: an address or a command.
    Text { example: &'static str },
    /// A secret, pasted without being shown.
    Secret,
    /// The API keys and tokens: `/key`'s list.
    Keys,
}

pub struct Setting {
    pub name: &'static str,
    /// What the row says, in plain words.
    pub label: &'static str,
    /// What it does.
    pub about: &'static str,
    /// What rak does when it is not set.
    pub default: &'static str,
    /// Whether a chat already running uses a change (otherwise the next chat does).
    pub now: bool,
    pub kind: Kind,
}

const EFFORTS: &[(&str, &str)] = &[
    ("low", "quicker answers, fewer reasoning tokens"),
    ("medium", "between the two"),
    ("high", "more thinking on hard tasks"),
    ("xhigh", "not every model takes it"),
    ("max", "not every model takes it"),
];

const STT: &[(&str, &str)] = &[
    ("groq", "Groq (GROQ_API_KEY)"),
    ("openai", "OpenAI (OPENAI_API_KEY)"),
    ("elevenlabs", "ElevenLabs (ELEVENLABS_API_KEY)"),
    ("local", "this computer (hear on a Mac, or whisper.cpp)"),
];

const LANGUAGES: &[(&str, &str)] =
    &[("ar", "Arabic"), ("en", "English"), ("fr", "French"), ("es", "Spanish"), ("de", "German"), ("tr", "Turkish")];

/// Every setting, in the order shown. A name of "" is the keys row.
pub const SETTINGS: &[Setting] = &[
    Setting {
        name: "RAK_PROVIDER",
        label: "Provider and model",
        about: "what a new chat starts with",
        default: "Ollama on this machine",
        now: false,
        kind: Kind::Setup,
    },
    Setting {
        name: "",
        label: "API keys and tokens",
        about: "providers, web search, your Telegram bot",
        default: "",
        now: true,
        kind: Kind::Keys,
    },
    Setting {
        name: "RAK_EFFORT",
        label: "Effort",
        about: "how hard the model thinks, in every folder",
        default: "the model's own",
        now: false,
        kind: Kind::Options { options: EFFORTS, typed: false },
    },
    Setting {
        name: "RAK_SUGGEST",
        label: "Next-request guess",
        about: "the dim guess in the prompt; Tab takes it",
        default: "on",
        now: true,
        kind: Kind::OnOff,
    },
    Setting {
        name: "RAK_UPDATE_CHECK",
        label: "Update check",
        about: "every few hours a chat looks for a newer rak",
        default: "on",
        now: true,
        kind: Kind::OnOff,
    },
    Setting {
        name: "RAK_BACKGROUND_HELPERS",
        label: "Background helpers",
        about: "let the model run helpers in the background while you keep chatting",
        default: "on",
        now: false,
        kind: Kind::OnOff,
    },
    Setting {
        name: "RAK_TERMINAL_CHECK",
        label: "Terminal check",
        about: "check interactive programs in a real terminal (run_terminal; more calls)",
        default: "off",
        now: false,
        kind: Kind::OnOff,
    },
    Setting {
        name: "RAK_ALLOW_HOURS",
        label: "Allowed actions last",
        about: "hours a continued chat keeps what you allowed (0: asks again)",
        default: "24",
        now: false,
        kind: Kind::Number { presets: &["0", "1", "8", "24", "72"], unit: "hours" },
    },
    Setting {
        name: "RAK_FENCE",
        label: "Fence",
        about: "commands that run without asking write only in the project (macOS, Linux)",
        default: "on",
        now: true,
        kind: Kind::OnOff,
    },
    Setting {
        name: "RAK_VISION_PROVIDER",
        label: "Image reader: provider",
        about: "whose model reads images for one that can't",
        default: "the chat's provider",
        now: true,
        kind: Kind::Provider,
    },
    Setting {
        name: "RAK_VISION_MODEL",
        label: "Image reader: model",
        about: "reads images for a model that can't",
        default: "none",
        now: true,
        kind: Kind::Model { provider_setting: "RAK_VISION_PROVIDER" },
    },
    Setting {
        name: "RAK_HELPER_PROVIDER",
        label: "Helpers: provider",
        about: "whose model delegate's helpers use",
        default: "the chat's provider",
        now: true,
        kind: Kind::Provider,
    },
    Setting {
        name: "RAK_HELPER_MODEL",
        label: "Helpers: model",
        about: "the model delegate's helpers use",
        default: "none: the chat's model",
        now: true,
        kind: Kind::Model { provider_setting: "RAK_HELPER_PROVIDER" },
    },
    Setting {
        name: "RAK_BRAINSTORM_PROVIDER",
        label: "Brainstorm: partner's provider",
        about: "whose model brainstorm talks with when you name none",
        default: "found from the model's name",
        now: true,
        kind: Kind::Provider,
    },
    Setting {
        name: "RAK_BRAINSTORM_MODEL",
        label: "Brainstorm: partner",
        about: "the model brainstorm talks with when you name none",
        default: "none: rak asks which",
        now: true,
        kind: Kind::Model { provider_setting: "RAK_BRAINSTORM_PROVIDER" },
    },
    Setting {
        name: "RAK_BRAINSTORM_ROUNDS",
        label: "Brainstorm: rounds",
        about: "rounds of a brainstorm when you give no number",
        default: "2",
        now: true,
        kind: Kind::Number { presets: &["1", "2", "3", "4", "6"], unit: "rounds" },
    },
    Setting {
        name: "RAK_STT_PROVIDER",
        label: "/mic: speech to text",
        about: "who turns your speech into text",
        default: "whichever has a key, else this computer",
        now: true,
        kind: Kind::Options { options: STT, typed: false },
    },
    Setting {
        name: "RAK_STT_MODEL",
        label: "/mic: model",
        about: "the transcription model",
        default: "the provider's usual",
        now: true,
        kind: Kind::Text { example: "whisper-large-v3" },
    },
    Setting {
        name: "RAK_STT_LANGUAGE",
        label: "/mic: language",
        about: "set it when the language is guessed wrong",
        default: "guessed",
        now: true,
        kind: Kind::Options { options: LANGUAGES, typed: true },
    },
    Setting {
        name: "RAK_STT_BASE_URL",
        label: "/mic: address",
        about: "a Whisper server of your own",
        default: "the provider's",
        now: true,
        kind: Kind::Text { example: "http://localhost:8080/v1" },
    },
    Setting {
        name: "RAK_STT_COMMAND",
        label: "/mic: your own program",
        about: "turns a WAV file into text (whisper.cpp, a script)",
        default: "none",
        now: true,
        kind: Kind::Text { example: "whisper-cli -m ~/models/ggml-base.bin -nt -f" },
    },
    Setting {
        name: "RAK_MIC_COMMAND",
        label: "/mic: your own recorder",
        about: "records the WAV file it is given",
        default: "ffmpeg, rec or arecord",
        now: true,
        kind: Kind::Text { example: "rec -q -c 1 -r 16000" },
    },
    Setting {
        name: "RAK_REMOTE_WAIT_MINUTES",
        label: "Phone: answer wait",
        about: "minutes a question on your phone waits before it counts as no",
        default: "60",
        now: true,
        kind: Kind::Number { presets: &["5", "15", "30", "60", "120"], unit: "minutes" },
    },
    Setting {
        name: "RAK_BASE_URL",
        label: "Server address",
        about: "the default provider at another address",
        default: "the provider's usual",
        now: false,
        kind: Kind::Text { example: "http://localhost:8000/v1" },
    },
    Setting {
        name: "RAK_API_KEY",
        label: "Server key",
        about: "the key for a server named only by its address",
        default: "none",
        now: false,
        kind: Kind::Secret,
    },
];

/// A setting that is off unless switched on: on for any value but an "off" one or nothing.
pub fn is_on(value: Option<&str>) -> bool {
    value.is_some_and(|v| !v.trim().is_empty()) && !is_off(value)
}

/// Pure — unit-tested. Whether a setting saved as on/off reads as off.
pub fn is_off(value: Option<&str>) -> bool {
    super::update::check_off(value)
}

/// Unit-tested. What a setting's row says it is now (the provider row also reads RAK_MODEL).
pub fn shown_value(setting: &Setting, value: Option<&str>) -> String {
    match (&setting.kind, value) {
        (Kind::Setup, Some(provider)) => match key("RAK_MODEL") {
            Some(model) => format!("{provider} · {model}"),
            None => provider.to_string(),
        },
        (Kind::Keys, _) => String::new(),
        (Kind::Secret, Some(_)) => "set".to_string(),
        (Kind::OnOff, Some(v)) => if is_off(Some(v)) { "off" } else { "on" }.to_string(),
        (Kind::Number { unit, .. }, Some(v)) => format!("{v} {unit}"),
        (Kind::Number { unit, .. }, None) => format!("{} {unit} (default)", setting.default),
        (_, Some(v)) => v.to_string(),
        (_, None) => format!("{} (default)", setting.default),
    }
}

/// Pure — unit-tested. A typed value checked for this setting; Err says why not.
pub fn checked(setting: &Setting, typed: &str) -> Result<String, String> {
    let typed = typed.trim();
    if typed.is_empty() {
        return Err("Nothing typed.".to_string());
    }
    match &setting.kind {
        Kind::Number { unit, .. } => match typed.parse::<u32>() {
            Ok(n) => Ok(n.to_string()),
            Err(_) => Err(format!("A whole number of {unit}, like 30.")),
        },
        Kind::Text { .. } if setting.name.ends_with("_URL") => {
            if typed.starts_with("http://") || typed.starts_with("https://") {
                Ok(typed.trim_end_matches('/').to_string())
            } else {
                Err("An address starts with http:// or https://.".to_string())
            }
        }
        Kind::Options { .. } if setting.name == "RAK_STT_LANGUAGE" => {
            if (2..=3).contains(&typed.len()) && typed.chars().all(|c| c.is_ascii_alphabetic()) {
                Ok(typed.to_lowercase())
            } else {
                Err("A language's two-letter code, like ar or en.".to_string())
            }
        }
        _ => Ok(typed.to_string()),
    }
}

/// Pure — unit-tested. The key file's text with this setting saved; None
/// puts it back to its default (an empty line, which reads as unset).
pub fn saved_text(old: Option<&str>, name: &str, value: Option<&str>) -> String {
    set_lines(old.unwrap_or(TEMPLATE), &[(name, value.unwrap_or(""))])
}

fn dim(color: bool, text: &str) -> String {
    paint(color, Style::Dim, text)
}

/// Writes the setting to ~/.config/rak/.env and uses it from now on in this run.
fn save(name: &str, value: Option<&str>, color: bool) -> bool {
    let Some(file) = global_key_file() else {
        println!("{}", paint(color, Style::Yellow, "rak: no home folder to keep settings in."));
        return false;
    };
    // Where it was set before this change: the environment and a project's
    // .env win over this file when rak starts.
    let before = key_source(name);
    let old = std::fs::read_to_string(&file).ok();
    if let Err(e) = write_private(&file, &saved_text(old.as_deref(), name, value)) {
        println!("{}", paint(color, Style::Yellow, &format!("rak: cannot save {}: {e}", file.display())));
        return false;
    }
    give_key(name, value.unwrap_or(""));
    let global = file.display().to_string();
    match before.as_deref() {
        Some("the environment") => {
            println!("{}", dim(color, &format!("{name} is also set in your environment, which wins when rak starts.")))
        }
        Some(at) if at != global && at != "this chat" => {
            let at = short_path(at, &home(), 60);
            println!("{}", dim(color, &format!("{at} also sets {name}, and wins in that folder.")))
        }
        _ => {}
    }
    true
}

/// A line typed in; None when nothing was.
fn ask_line(question: &str, color: bool) -> Option<String> {
    print!("{}", paint(color, Style::Bold, question));
    let _ = std::io::stdout().flush();
    let mut typed = String::new();
    std::io::stdin().read_line(&mut typed).ok()?;
    let typed = typed.trim().to_string();
    (!typed.is_empty()).then_some(typed)
}

/// What the person chose for a setting.
enum Chosen {
    Value(String),
    Default,
    Keep,
}

const DEFAULT_ROW: &str = "default";

/// A picker over `rows`, with a first row that puts the setting back to its default.
fn pick_rows(setting: &Setting, rows: Vec<(String, String)>, current: Option<&str>, typed: bool, color: bool) -> Chosen {
    let mut choices = vec![Choice { name: DEFAULT_ROW.to_string(), note: setting.default.to_string(), dim: false }];
    choices.extend(rows.iter().map(|(name, note)| Choice { name: name.clone(), note: note.clone(), dim: false }));
    let start = current.and_then(|c| rows.iter().position(|(name, _)| name == c)).map(|i| i + 1).or(Some(0));
    match picker::pick(&choices, start, typed, color) {
        Picked::Item(0) => Chosen::Default,
        Picked::Item(i) => Chosen::Value(rows[i - 1].0.clone()),
        Picked::Typed(text) => match checked(setting, &text) {
            Ok(value) => Chosen::Value(value),
            Err(why) => {
                println!("{}", paint(color, Style::Yellow, &why));
                Chosen::Keep
            }
        },
        _ => Chosen::Keep,
    }
}

/// The models of the provider named, or of the default provider.
fn models_of(provider: Option<&str>) -> Result<Vec<String>, String> {
    let name = provider.map(str::to_string).or_else(|| key("RAK_PROVIDER")).unwrap_or_else(|| "ollama".to_string());
    let p = rak::providers::find(&name).ok_or_else(|| format!("no provider named {name}"))?;
    let api_key = p.key.as_deref().and_then(key);
    let model: Box<dyn rak::provider::Model> = if p.chatgpt {
        Box::new(rak::chatgpt::ChatGpt::new(&p.base_url, ""))
    } else if p.anthropic {
        Box::new(rak::anthropic::Anthropic::new(&p.base_url, api_key.unwrap_or_default(), ""))
    } else {
        Box::new(rak::provider::OpenAICompatible::new(&p.base_url, api_key, ""))
    };
    println!("Asking {} for its models…", p.label);
    let mut models = model.list_models()?;
    models.retain(|m| !m.to_lowercase().contains("embed"));
    Ok(models)
}

/// Asks for a new value for one setting; Keep when nothing changes.
fn choose(setting: &Setting, current: Option<&str>, color: bool) -> Chosen {
    match &setting.kind {
        Kind::Options { options, typed } => {
            let rows = options.iter().map(|(v, note)| (v.to_string(), note.to_string())).collect();
            pick_rows(setting, rows, current, *typed, color)
        }
        Kind::OnOff => {
            let rows = [("on".to_string(), String::new()), ("off".to_string(), String::new())];
            let now = match current {
                Some(v) if !v.trim().is_empty() => {
                    if is_off(Some(v)) {
                        "off"
                    } else {
                        "on"
                    }
                }
                _ => setting.default,
            };
            let choices: Vec<Choice> = rows.iter().map(|(n, _)| Choice { name: n.clone(), note: String::new(), dim: false }).collect();
            match picker::pick(&choices, rows.iter().position(|(n, _)| n == now), false, color) {
                Picked::Item(i) if rows[i].0 == setting.default => Chosen::Default,
                Picked::Item(i) => Chosen::Value(if rows[i].0 == "off" { "0" } else { "1" }.to_string()),
                _ => Chosen::Keep,
            }
        }
        Kind::Number { presets, unit } => {
            let rows = presets.iter().map(|v| (v.to_string(), unit.to_string())).collect();
            pick_rows(setting, rows, current, true, color)
        }
        Kind::Provider => {
            let rows = rak::providers::all().iter().map(|p| (p.name.clone(), p.label.clone())).collect();
            pick_rows(setting, rows, current, false, color)
        }
        Kind::Model { provider_setting } => match models_of(key(provider_setting).as_deref()) {
            Ok(models) if !models.is_empty() => {
                let rows = models.into_iter().map(|m| (m, String::new())).collect();
                pick_rows(setting, rows, current, true, color)
            }
            other => {
                if let Err(why) = other {
                    println!("{}", paint(color, Style::Yellow, &format!("Couldn't list the models: {why}")));
                }
                match ask_line("Type the model's name (Enter alone keeps it) › ", color) {
                    Some(name) => Chosen::Value(name),
                    None => Chosen::Keep,
                }
            }
        },
        Kind::Text { example } => {
            if current.is_some() {
                let rows = [(DEFAULT_ROW.to_string(), setting.default.to_string()), ("type a new one".to_string(), String::new())];
                let choices: Vec<Choice> =
                    rows.iter().map(|(n, note)| Choice { name: n.clone(), note: note.clone(), dim: false }).collect();
                match picker::pick(&choices, Some(1), false, color) {
                    Picked::Item(0) => return Chosen::Default,
                    Picked::Item(_) => {}
                    _ => return Chosen::Keep,
                }
            }
            println!("{}", dim(color, &format!("For example: {example}")));
            match ask_line("New value (Enter alone keeps it) › ", color) {
                Some(typed) => match checked(setting, &typed) {
                    Ok(value) => Chosen::Value(value),
                    Err(why) => {
                        println!("{}", paint(color, Style::Yellow, &why));
                        Chosen::Keep
                    }
                },
                None => Chosen::Keep,
            }
        }
        Kind::Setup | Kind::Secret | Kind::Keys => Chosen::Keep,
    }
}

/// Changes one setting. True when something was saved.
fn change(setting: &Setting, color: bool) -> bool {
    let current = key(setting.name);
    match &setting.kind {
        Kind::Setup => return super::setup::run(color).is_some(),
        Kind::Keys => {
            println!("{}", paint(color, Style::Bold, "Which key?"));
            let Some(target) = add_key::pick(&key_source, color) else { return false };
            return add_key::add(&target, key_source(&target.key), color).map(|value| give_key(&target.key, &value)).is_some();
        }
        Kind::Secret => {
            let target = Target { key: setting.name.to_string(), label: "your own server".to_string(), check: None };
            return add_key::add(&target, key_source(setting.name), color).map(|value| give_key(setting.name, &value)).is_some();
        }
        _ => {}
    }
    println!("{}: {}", setting.label, paint(color, Style::Bold, &shown_value(setting, current.as_deref())));
    let value = match choose(setting, current.as_deref(), color) {
        Chosen::Keep => {
            println!("{}", dim(color, "Kept it."));
            return false;
        }
        Chosen::Default => None,
        Chosen::Value(v) => Some(v),
    };
    if value == current || (value.is_none() && current.is_none()) {
        println!("{}", dim(color, "Kept it."));
        return false;
    }
    if !save(setting.name, value.as_deref(), color) {
        return false;
    }
    let when = if setting.now { "From now on." } else { "New chats use it." };
    let shown = global_key_file().map(|f| short_path(&f.to_string_lossy(), &home(), 60)).unwrap_or_default();
    println!(
        "{} {}",
        paint(color, Style::Green, &format!("✓ {}: {}. Saved in {shown}.", setting.label, shown_value(setting, value.as_deref()))),
        dim(color, when)
    );
    true
}

/// The settings list, until Esc. Returns the names of the settings changed.
pub fn menu(color: bool) -> Vec<&'static str> {
    let shown = global_key_file().map(|f| short_path(&f.to_string_lossy(), &home(), 60)).unwrap_or_default();
    println!("{}", paint(color, Style::Bold, "Settings"));
    println!("{}", dim(color, &format!("Kept in {shown} for every chat. Enter changes one, Esc leaves.")));
    let mut changed = Vec::new();
    let mut at = 0;
    loop {
        let listed: Vec<&Setting> = SETTINGS.iter().filter(|s| !super::settings::hidden(s.name)).collect();
        let choices: Vec<Choice> = listed
            .iter()
            .map(|s| {
                let now = shown_value(s, key(s.name).as_deref());
                let note = if now.is_empty() { s.about.to_string() } else { format!("{now} — {}", s.about) };
                Choice { name: s.label.to_string(), note, dim: false }
            })
            .collect();
        let Picked::Item(i) = picker::pick_marked(&choices, Some(at), None, false, color) else { break };
        at = i;
        if change(listed[i], color) {
            changed.push(listed[i].name);
        }
        println!();
    }
    changed
}

const USAGE: &str = "rak settings — change rak's settings without opening its file

usage: rak settings      pick one from a list and change it
       rak settings list print them with their values

They are kept in ~/.config/rak/.env for every chat. In a chat, /settings does the same.";

/// `rak settings [list]`.
pub fn run(args: &[String]) -> ! {
    use std::io::IsTerminal;
    let color = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
    match args.first().map(String::as_str) {
        Some("-h" | "--help" | "help") => {
            println!("{USAGE}");
            std::process::exit(0);
        }
        Some("list") | None if args.len() <= 1 => {}
        _ => {
            eprintln!("rak: rak settings takes no arguments but list\n\n{USAGE}");
            std::process::exit(2);
        }
    }
    let cwd = std::env::current_dir().unwrap_or_default();
    super::settings::load_keys(&cwd, false);
    if !args.is_empty() || !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        for s in SETTINGS.iter().filter(|s| !s.name.is_empty() && !super::settings::hidden(s.name)) {
            println!("  {:<24} {:<32} {}", s.label, shown_value(s, key(s.name).as_deref()), dim(color, s.name));
        }
        std::process::exit(0);
    }
    menu(color);
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cli::settings::{parse_env, KNOWN};

    fn setting(name: &str) -> &'static Setting {
        SETTINGS.iter().find(|s| s.name == name).unwrap()
    }

    #[test]
    fn every_setting_is_known_and_in_the_template() {
        for s in SETTINGS.iter().filter(|s| !s.name.is_empty()) {
            assert!(KNOWN.iter().any(|(name, _)| *name == s.name), "{} is not in settings::KNOWN", s.name);
            let hidden = crate::cli::settings::hidden(s.name);
            assert_eq!(parse_env(TEMPLATE).contains_key(s.name), !hidden, "{}: a line in .env.example unless hidden", s.name);
        }
        // Every known setting that is not a key has a row, so none needs the file.
        for (name, _) in KNOWN.iter().filter(|(n, _)| n.starts_with("RAK_") && *n != "RAK_TELEGRAM_TOKEN" && *n != "RAK_MODEL") {
            assert!(SETTINGS.iter().any(|s| s.name == *name), "{name} has no row in /settings");
        }
    }

    #[test]
    fn values_are_shown_in_plain_words_and_secrets_never() {
        assert_eq!(shown_value(setting("RAK_EFFORT"), None), "the model's own (default)");
        assert_eq!(shown_value(setting("RAK_EFFORT"), Some("high")), "high");
        assert_eq!(shown_value(setting("RAK_SUGGEST"), Some("0")), "off");
        // Off unless switched on.
        assert_eq!(shown_value(setting("RAK_BACKGROUND_HELPERS"), None), "on (default)");
        assert_eq!(shown_value(setting("RAK_BACKGROUND_HELPERS"), Some("0")), "off");
        assert_eq!(shown_value(setting("RAK_TERMINAL_CHECK"), None), "off (default)");
        assert_eq!(shown_value(setting("RAK_TERMINAL_CHECK"), Some("1")), "on");
        assert_eq!(shown_value(setting("RAK_SUGGEST"), Some("1")), "on");
        assert_eq!(shown_value(setting("RAK_ALLOW_HOURS"), None), "24 hours (default)");
        assert_eq!(shown_value(setting("RAK_ALLOW_HOURS"), Some("8")), "8 hours");
        assert_eq!(shown_value(setting("RAK_API_KEY"), Some("sk-secret")), "set");
        assert_eq!(shown_value(setting("RAK_HELPER_MODEL"), None), "none: the chat's model (default)");
        assert_eq!(shown_value(setting("RAK_HELPER_PROVIDER"), None), "the chat's provider (default)");
    }

    #[test]
    fn typed_values_are_checked() {
        assert_eq!(checked(setting("RAK_ALLOW_HOURS"), " 12 ").unwrap(), "12");
        assert!(checked(setting("RAK_ALLOW_HOURS"), "two").is_err());
        assert!(checked(setting("RAK_REMOTE_WAIT_MINUTES"), "-5").is_err());
        assert_eq!(checked(setting("RAK_STT_BASE_URL"), "http://localhost:8080/v1/").unwrap(), "http://localhost:8080/v1");
        assert!(checked(setting("RAK_BASE_URL"), "localhost:8000").is_err());
        assert_eq!(checked(setting("RAK_STT_LANGUAGE"), "AR").unwrap(), "ar");
        assert!(checked(setting("RAK_STT_LANGUAGE"), "arabic").is_err());
        assert!(checked(setting("RAK_MIC_COMMAND"), "  ").is_err());
    }

    #[test]
    fn a_setting_is_saved_on_its_line_and_default_empties_it() {
        let text = saved_text(None, "RAK_EFFORT", Some("high"));
        assert_eq!(parse_env(&text)["RAK_EFFORT"], "high");
        assert!(text.contains("# RAK_ALLOW_HOURS"), "the template's notes are kept");
        let text = saved_text(Some("A=1\nRAK_EFFORT=high\n"), "RAK_EFFORT", None);
        assert_eq!(text, "A=1\nRAK_EFFORT=\n");
        assert_eq!(parse_env(&text)["RAK_EFFORT"], "", "empty reads as unset");
    }
}
