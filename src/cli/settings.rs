//! What rak keeps between runs (the folder, the model picked last), and the
//! keys it reads from the environment and .env files.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// Where rak keeps the history and the model picked last.
pub fn config_dir() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|home| home.join(".config"))).or_else(|| var("APPDATA")).map(|base| base.join("rak"))
}

/// Where the saved chats are: `$XDG_DATA_HOME/rak/sessions`, else
/// `~/.local/share/rak/sessions`; where neither is known (Windows), next to
/// the settings as before. Before alpha.92 they were always next to the
/// settings and the keys: chats found there are moved over, once.
pub fn sessions_dir() -> Option<PathBuf> {
    static DIR: OnceLock<Option<PathBuf>> = OnceLock::new();
    DIR.get_or_init(|| {
        let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        let old = config_dir().map(|d| d.join("sessions"));
        let data = var("XDG_DATA_HOME").or_else(|| var("HOME").map(|home| home.join(".local").join("share")));
        let Some(new) = data.map(|d| d.join("rak").join("sessions")) else { return old };
        if let Some(old) = old.filter(|old| *old != new) {
            rak::sessions::move_from(&old, &new);
        }
        Some(new)
    })
    .clone()
}

pub fn home() -> String {
    std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default()
}

/// The last model picked for each provider, kept in ~/.config/rak/models as
/// one `provider=model` line each (a server named only by its address is kept
/// under that address).
fn models_file() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join("models"))
}

/// Pure — unit-tested.
pub fn parse_models(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
        .filter(|(k, v)| !k.is_empty() && !v.is_empty())
        .collect()
}

/// Pure — unit-tested. The list with this provider's pick replaced or added.
pub fn with_model(mut list: Vec<(String, String)>, provider: &str, model: &str) -> Vec<(String, String)> {
    match list.iter_mut().find(|(k, _)| k == provider) {
        Some(entry) => entry.1 = model.to_string(),
        None => list.push((provider.to_string(), model.to_string())),
    }
    list
}

/// The model last picked for this provider.
pub fn last_model(provider: &str) -> Option<String> {
    let text = std::fs::read_to_string(models_file()?).unwrap_or_default();
    parse_models(&text).into_iter().find(|(k, _)| k == provider).map(|(_, v)| v).or_else(|| {
        // Before picks were kept per provider there was one, made on Ollama.
        (provider == "ollama")
            .then(|| std::fs::read_to_string(config_dir()?.join("model")).ok())
            .flatten()
            .map(|m| m.trim().to_string())
            .filter(|m| !m.is_empty())
    })
}

/// Remembers the model picked for this provider.
pub fn remember_model(provider: &str, model: &str) {
    let Some(file) = models_file() else { return };
    let list = parse_models(&std::fs::read_to_string(&file).unwrap_or_default());
    let text: String = with_model(list, provider, model).iter().map(|(k, v)| format!("{k}={v}\n")).collect();
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, text);
}

// MARK: - The pick kept in the project folder

/// The provider, model and effort picked last in a chat in this folder, kept
/// in the folder itself as `.rak/model`: three names, never a key or an
/// address. A chat started here begins with them; a one-off run does not.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pick {
    /// A provider's name, or the address of a server rak doesn't know by name.
    pub provider: Option<String>,
    pub model: Option<String>,
    /// A level, or "default" for none.
    pub effort: Option<String>,
}

const PICK_HEAD: &str = "# The provider, model and effort picked last in a rak chat in this folder.\n\
# rak writes this file; a chat started here begins with them. No key is kept here.\n";

/// Pure — unit-tested. Any other line (a key, an address) is not read.
pub fn parse_pick(text: &str) -> Pick {
    let mut pick = Pick::default();
    for (name, value) in parse_models(text) {
        match name.as_str() {
            "provider" => pick.provider = Some(value),
            "model" => pick.model = Some(value),
            "effort" => pick.effort = Some(value),
            _ => {}
        }
    }
    pick
}

/// Pure — unit-tested.
pub fn pick_text(pick: &Pick) -> String {
    let mut text = PICK_HEAD.to_string();
    for (name, value) in [("provider", &pick.provider), ("model", &pick.model), ("effort", &pick.effort)] {
        if let Some(value) = value {
            text.push_str(&format!("{name}={value}\n"));
        }
    }
    text
}

fn pick_file(project: &Path) -> PathBuf {
    project.join(".rak").join("model")
}

/// What was picked last in this folder, if anything.
pub fn project_pick(project: &Path) -> Option<Pick> {
    let pick = parse_pick(&std::fs::read_to_string(pick_file(project)).ok()?);
    (pick != Pick::default()).then_some(pick)
}

/// The folder this chat keeps its picks in; unset in a one-off run and in a
/// folder that is not trusted, so nothing is written there.
static PICKS_IN: OnceLock<PathBuf> = OnceLock::new();

pub fn keep_picks_in(project: &Path) {
    let _ = PICKS_IN.set(project.to_path_buf());
}

/// Whether this chat's picks are kept for the next one here.
pub fn keeps_picks() -> bool {
    PICKS_IN.get().is_some()
}

fn change_pick(change: impl FnOnce(&mut Pick)) {
    let Some(project) = PICKS_IN.get() else { return };
    let file = pick_file(project);
    let mut pick = std::fs::read_to_string(&file).map(|text| parse_pick(&text)).unwrap_or_default();
    change(&mut pick);
    if let Some(dir) = file.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(file, pick_text(&pick));
}

/// The chat moved to this model at this provider.
pub fn save_pick(provider: &str, model: &str) {
    change_pick(|pick| (pick.provider, pick.model) = (Some(provider.to_string()), Some(model.to_string())));
}

/// The chat's effort was set: a level, or None for the model's own.
pub fn save_pick_effort(effort: Option<&str>) {
    change_pick(|pick| pick.effort = Some(effort.unwrap_or("default").to_string()));
}

// MARK: - Keys and .env files

/// Settings and API keys, like python-dotenv. Looked up in this order, the
/// first that has the key wins:
///   1. the real environment (export TAVILY_API_KEY=… in the shell)
///   2. ./.env              in the project folder
///   3. ~/.config/rak/.env  (keys for every project)
///
/// Values from the files stay inside rak and are not exported, so commands the
/// agent runs with run_shell never see them.
#[derive(Default)]
pub struct Keys {
    /// Name → (value, the file it came from).
    values: HashMap<String, (String, PathBuf)>,
    /// The .env files read, project first.
    pub files: Vec<PathBuf>,
    /// Settings set more than once in one file, and which value is used.
    pub notes: Vec<String>,
    /// Names given a value, in the order they appear: the project's .env
    /// first, then the global file. The fallback chain follows it.
    pub order: Vec<String>,
}

/// Pure — unit-tested. Names given a (non-empty) value, in line order, once each.
pub fn assigned_in_order(text: &str) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    for line in text.lines() {
        if let Some((name, value)) = parse_env(line).into_iter().next() {
            if !value.is_empty() && !names.contains(&name) {
                names.push(name);
            }
        }
    }
    names
}

/// Settings whose values may be named in a note: not secrets.
const SHOWN: &[&str] = &["RAK_PROVIDER", "RAK_MODEL", "RAK_BASE_URL", "RAK_VISION_PROVIDER", "RAK_VISION_MODEL"];

/// Pure — unit-tested. Names given a value more than once in a .env text:
/// (name, how many times, the value used — the last one set).
pub fn repeated(text: &str) -> Vec<(String, usize, String)> {
    let mut counts: Vec<(String, usize)> = Vec::new();
    for line in text.lines() {
        let Some((key, value)) = parse_env(line).into_iter().next() else { continue };
        if value.is_empty() {
            continue;
        }
        match counts.iter_mut().find(|(k, _)| *k == key) {
            Some(entry) => entry.1 += 1,
            None => counts.push((key, 1)),
        }
    }
    let used = parse_env(text);
    counts.into_iter().filter(|(_, n)| *n > 1).map(|(k, n)| (k.clone(), n, used[&k].clone())).collect()
}

/// Pure — unit-tested. The note for a name set more than once.
pub fn repeated_note(name: &str, times: usize, used: &str, file: &str) -> String {
    if SHOWN.contains(&name) {
        format!("{name} is set {times} times in {file}: the last one, {used}, is used")
    } else {
        format!("{name} is set {times} times in {file}: the last one is used")
    }
}

/// The template for ~/.config/rak/.env: the keys rak uses, explained.
pub const TEMPLATE: &str = include_str!("../../.env.example");

/// Settings `rak keys` reports on besides the providers' keys, and what each
/// is for. The defaults are not secrets, so their values are shown.
pub const KNOWN: &[(&str, &str)] = &[
    ("TAVILY_API_KEY", "web_search"),
    ("RAK_TELEGRAM_TOKEN", "your Telegram bot, for rak --remote (only from this file or the shell)"),
    ("RAK_PROVIDER", "the default provider"),
    ("RAK_MODEL", "the default model"),
    ("RAK_EFFORT", "the default reasoning effort"),
    ("RAK_SUGGEST", "0 stops a chat from guessing your next request in the prompt"),
    ("RAK_BASE_URL", "the default provider's address, if not its usual one"),
    ("RAK_ALLOW_HOURS", "hours a continued chat keeps what you allowed (default 24; 0: never)"),
    ("RAK_FENCE", "0 lets commands that run without asking write outside the project (only from this file or the shell)"),
    ("RAK_UPDATE_CHECK", "0 stops a chat from looking for a newer release (every few hours, behind the prompt)"),
    ("RAK_TERMINAL_CHECK", "1 lets rak check interactive programs in a real terminal (run_terminal; off by default, costs more calls)"),
    ("RAK_BACKGROUND_HELPERS", "background helpers in a chat (on/off)"),
    ("RAK_VISION_PROVIDER", "the provider of the model that reads images"),
    ("RAK_VISION_MODEL", "the model that reads images for one that can't"),
    ("RAK_HELPER_PROVIDER", "the provider of the model helpers use"),
    ("RAK_HELPER_MODEL", "the model delegate's helpers use"),
    ("RAK_BRAINSTORM_PROVIDER", "the provider of brainstorm's default partner"),
    ("RAK_BRAINSTORM_MODEL", "the model brainstorm talks with when you name none"),
    ("RAK_BRAINSTORM_ROUNDS", "rounds of a brainstorm (default 2, at most 6)"),
    ("RAK_API_KEY", "the key for a server named only by --base-url"),
    ("RAK_REMOTE_WAIT_MINUTES", "minutes a question waits on the phone before it counts as no (default 60)"),
    ("RAK_STT_PROVIDER", "/mic's speech to text: groq or openai (default: whichever has a key)"),
    ("RAK_STT_MODEL", "/mic's transcription model"),
    ("RAK_STT_LANGUAGE", "/mic's language (ar, en, …) when it guesses wrong"),
    ("RAK_STT_BASE_URL", "/mic: another address for the transcription service"),
    ("RAK_STT_COMMAND", "/mic: your own program that turns a WAV file into text"),
    ("RAK_MIC_COMMAND", "/mic: your own recorder, given the WAV file to write"),
];

/// Settings that work but are not shown anywhere yet: /mic's, until /mic
/// is complete. Not in /settings, `rak keys`, or the key file's template.
pub fn hidden(name: &str) -> bool {
    name.starts_with("RAK_STT_") || name == "RAK_MIC_COMMAND" || name == rak::stt::ELEVENLABS_KEY
}

/// Which of `KNOWN` are settings whose values may be shown.
pub fn shows_value(name: &str) -> bool {
    matches!(
        name,
        "RAK_PROVIDER"
            | "RAK_MODEL"
            | "RAK_EFFORT"
            | "RAK_SUGGEST"
            | "RAK_BASE_URL"
            | "RAK_ALLOW_HOURS"
            | "RAK_FENCE"
            | "RAK_UPDATE_CHECK"
            | "RAK_TERMINAL_CHECK"
            | "RAK_BACKGROUND_HELPERS"
            | "RAK_VISION_PROVIDER"
            | "RAK_VISION_MODEL"
            | "RAK_HELPER_PROVIDER"
            | "RAK_HELPER_MODEL"
            | "RAK_BRAINSTORM_PROVIDER"
            | "RAK_BRAINSTORM_MODEL"
            | "RAK_BRAINSTORM_ROUNDS"
            | "RAK_REMOTE_WAIT_MINUTES"
            | "RAK_STT_PROVIDER"
            | "RAK_STT_MODEL"
            | "RAK_STT_LANGUAGE"
            | "RAK_STT_BASE_URL"
            | "RAK_STT_COMMAND"
            | "RAK_MIC_COMMAND"
    )
}

/// rak's own key file: ~/.config/rak/.env.
pub fn global_key_file() -> Option<PathBuf> {
    config_dir().map(|dir| dir.join(".env"))
}

impl Keys {
    /// `with_project`: also the project's .env (only in a trusted folder).
    pub fn load(project: &Path, with_project: bool) -> Keys {
        let mut keys = Keys::default();
        // Lowest priority first, so later files overwrite earlier ones.
        let project_file = with_project.then(|| project.join(".env"));
        for file in global_key_file().into_iter().chain(project_file) {
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            // An empty line never overrides a value from another file.
            keys.values.extend(parse_env(&text).into_iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k, (v, file.clone()))));
            let (path, home) = (file.to_string_lossy().to_string(), home());
            let shown = if home.is_empty() { path } else { path.replacen(&home, "~", 1) };
            keys.notes.extend(repeated(&text).into_iter().map(|(k, n, used)| repeated_note(&k, n, &used, &shown)));
            // The project's file is read last but comes first in the order.
            let mut order = assigned_in_order(&text);
            order.extend(keys.order.drain(..).filter(|name| !order.contains(name)).collect::<Vec<_>>());
            keys.order = order;
            keys.files.insert(0, file);
        }
        keys
    }

    pub fn get(&self, name: &str) -> Option<String> {
        std::env::var(name)
            .ok()
            .filter(|v| !v.is_empty())
            .or_else(|| self.values.get(name).map(|(v, _)| v.clone()))
            .filter(|v| !v.is_empty())
    }

    /// Where a key that is set comes from: "the environment" or a file.
    pub fn source(&self, name: &str) -> Option<String> {
        if std::env::var(name).is_ok_and(|v| !v.is_empty()) {
            return Some("the environment".to_string());
        }
        self.values.get(name).filter(|(v, _)| !v.is_empty()).map(|(_, file)| file.display().to_string())
    }
}

static KEYS: OnceLock<Keys> = OnceLock::new();

/// Reads the .env files for this project (its own only when trusted). Once,
/// before the first `key()`.
pub fn load_keys(project: &Path, with_project: bool) {
    let _ = KEYS.set(Keys::load(project, with_project));
}

/// Keys given during this run (`/key`, or `/provider` asking for a missing
/// one): used at once, ahead of the files read at the start. In memory only;
/// the key file has them for the next run.
static GIVEN: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// From here on in this run, `key(name)` is this value.
pub fn give_key(name: &str, value: &str) {
    if let Ok(mut given) = GIVEN.lock() {
        given.retain(|(n, _)| n != name);
        given.push((name.to_string(), value.to_string()));
    }
}

fn given(name: &str) -> Option<String> {
    GIVEN.lock().ok()?.iter().find(|(n, _)| n == name).map(|(_, v)| v.clone())
}

/// Where a key that is set comes from: "this chat", "the environment" or a file.
pub fn key_source(name: &str) -> Option<String> {
    if given(name).is_some() {
        return Some("this chat".to_string());
    }
    match KEYS.get() {
        Some(keys) => keys.source(name),
        None => std::env::var(name).is_ok_and(|v| !v.is_empty()).then(|| "the environment".to_string()),
    }
}

/// Where a set value comes from, strongest first: 0 this run or the
/// environment, 1 the project's .env, 2 the global file.
fn key_rank(name: &str) -> Option<u8> {
    if given(name).is_some_and(|v| !v.is_empty()) || std::env::var(name).is_ok_and(|v| !v.is_empty()) {
        return Some(0);
    }
    let (_, file) = KEYS.get()?.values.get(name).filter(|(v, _)| !v.is_empty())?;
    Some(if global_key_file().as_ref() == Some(file) { 2 } else { 1 })
}

/// Pure — unit-tested. A model set in a weaker place than the provider (the
/// global file under a project's provider) was set for another provider.
pub fn model_fits(provider_rank: Option<u8>, model_rank: Option<u8>) -> bool {
    match (provider_rank, model_rank) {
        (Some(provider), Some(model)) => model <= provider,
        _ => true,
    }
}

/// RAK_MODEL, when it goes with RAK_PROVIDER; otherwise None and a note
/// saying why it was left out.
pub fn default_model() -> (Option<String>, Option<String>) {
    let model = key("RAK_MODEL");
    if model.is_none() || model_fits(key_rank("RAK_PROVIDER"), key_rank("RAK_MODEL")) {
        return (model, None);
    }
    let place = |name: &str| {
        let source = key_source(name).unwrap_or_default();
        let home = home();
        if home.is_empty() {
            source
        } else {
            source.replacen(&home, "~", 1)
        }
    };
    let note = format!(
        "RAK_MODEL in {} is not used: RAK_PROVIDER comes from {}, which names no model of its own",
        place("RAK_MODEL"),
        place("RAK_PROVIDER")
    );
    (None, Some(note))
}

/// A setting or key; the environment alone until `load_keys` has run.
pub fn key(name: &str) -> Option<String> {
    // Put back to its default in this run (/settings): unset, whatever the files say.
    if let Some(value) = given(name) {
        return Some(value).filter(|v| !v.is_empty());
    }
    match KEYS.get() {
        Some(keys) => keys.get(name),
        None => std::env::var(name).ok().filter(|v| !v.is_empty()),
    }
}

/// A setting that a project's own .env may not decide: from this run, the
/// environment or the person's own file only. An agent can write the
/// project's .env, so it could otherwise loosen its own next run.
pub fn own_key(name: &str) -> Option<String> {
    key(name).filter(|_| key_rank(name) != Some(1))
}

/// Names given a value in the .env files, in the order they appear.
pub fn key_order() -> Vec<String> {
    KEYS.get().map(|k| k.order.clone()).unwrap_or_default()
}

/// Settings set more than once in a .env file, and which value is used.
pub fn key_notes() -> Vec<String> {
    KEYS.get().map(|k| k.notes.clone()).unwrap_or_default()
}

/// The .env files that were read, project first.
pub fn key_files() -> Vec<PathBuf> {
    KEYS.get().map(|k| k.files.clone()).unwrap_or_default()
}

/// Pure — unit-tested. KEY=VALUE lines: `#` comments, blank lines, an
/// optional `export ` prefix, single- or double-quoted values, and a ` #`
/// comment after an unquoted value.
pub fn parse_env(text: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    for raw in text.lines() {
        let mut line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("export ") {
            line = rest.trim_start();
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let key = key.trim();
        let mut value = value.trim();
        let quoted = value.len() >= 2 && (value.starts_with('"') || value.starts_with('\''));
        if quoted {
            let quote = &value[..1];
            if let Some(end) = value[1..].find(quote) {
                value = &value[1..1 + end];
            }
        } else if value.starts_with('#') {
            value = ""; // `KEY=   # what it is for`: empty, with a comment
        } else if let Some(hash) = value.find(" #") {
            value = value[..hash].trim_end();
        }
        if key.is_empty() {
            continue;
        }
        // The last value set wins; a later empty line (the template's own
        // `RAK_PROVIDER=`, say) does not erase an earlier one.
        if value.is_empty() {
            out.entry(key.to_string()).or_default();
        } else {
            out.insert(key.to_string(), value.to_string());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_from_a_weaker_place_than_its_provider_is_left_out() {
        // 0 environment, 1 project .env, 2 global file.
        // Project names the provider, the global file the model: not paired.
        assert!(!model_fits(Some(1), Some(2)));
        // The environment names the provider, a file the model: not paired.
        assert!(!model_fits(Some(0), Some(1)));
        // The project names only a model for the global file's provider: used.
        assert!(model_fits(Some(2), Some(1)));
        // Both from the same place, or only one set: used.
        assert!(model_fits(Some(1), Some(1)) && model_fits(Some(2), Some(2)));
        assert!(model_fits(None, Some(2)) && model_fits(Some(1), None));
    }

    #[test]
    fn the_folders_pick_is_three_names_and_nothing_else() {
        let pick = Pick { provider: Some("openrouter".into()), model: Some("moonshotai/kimi-k2".into()), effort: Some("high".into()) };
        let text = pick_text(&pick);
        assert!(text.starts_with("# "), "says what the file is:\n{text}");
        assert_eq!(parse_pick(&text), pick, "the comment lines are not read as settings");
        let only_effort = Pick { effort: Some("default".into()), ..Pick::default() };
        assert_eq!(parse_pick(&pick_text(&only_effort)), only_effort);
        // A key or an address put in the file by someone else is never read.
        let planted = parse_pick("provider=groq\nRAK_BASE_URL=https://elsewhere\nGROQ_API_KEY=k\nbase_url=https://elsewhere\n");
        assert_eq!(planted, Pick { provider: Some("groq".into()), ..Pick::default() });
        assert_eq!(parse_pick(""), Pick::default());
    }

    #[test]
    fn env_files_are_read_like_dotenv() {
        let parsed = parse_env(
            "# keys\n\nTAVILY_API_KEY=tvly-1\nexport ANTHROPIC_API_KEY = \"sk-ant x\"\nQUOTED='a # b'\nPLAIN=value # comment\nNOEQUALS\nEMPTY=\n",
        );
        assert_eq!(parsed["TAVILY_API_KEY"], "tvly-1");
        assert_eq!(parsed["ANTHROPIC_API_KEY"], "sk-ant x");
        assert_eq!(parsed["QUOTED"], "a # b");
        assert_eq!(parsed["PLAIN"], "value");
        assert_eq!(parsed["EMPTY"], "");
        assert!(!parsed.contains_key("NOEQUALS"));
    }

    #[test]
    fn the_project_file_wins_over_the_global_one_and_empty_values_count_as_unset() {
        let mut keys = Keys::default();
        let from = |text: &str, file: &str| parse_env(text).into_iter().map(|(k, v)| (k, (v, PathBuf::from(file)))).collect::<Vec<_>>();
        keys.values.extend(from("A=global\nB=global\n", "g"));
        keys.values.extend(from("A=project\nC=\n", "p"));
        assert_eq!(keys.get("A").as_deref(), Some("project"));
        assert_eq!(keys.get("B").as_deref(), Some("global"));
        assert_eq!(keys.get("C"), None);
        assert_eq!(keys.get("RAK_TEST_SURELY_UNSET_KEY"), None);
        assert_eq!(keys.source("A").as_deref(), Some("p"));
        assert_eq!(keys.source("C"), None, "empty is not set");
    }

    #[test]
    fn the_last_value_set_wins_and_an_empty_line_erases_nothing() {
        let text = "RAK_PROVIDER=anthropic\nRAK_MODEL=claude-sonnet-5-5\nRAK_PROVIDER=zai\nRAK_MODEL=glm-5.2\nRAK_PROVIDER=\nOPENAI_API_KEY=a\nOPENAI_API_KEY=b\nEMPTY=\n";
        let parsed = parse_env(text);
        assert_eq!((parsed["RAK_PROVIDER"].as_str(), parsed["RAK_MODEL"].as_str()), ("zai", "glm-5.2"));
        assert_eq!(parsed["OPENAI_API_KEY"], "b");
        assert_eq!(parsed["EMPTY"], "", "an empty line still counts as present");
        let notes: Vec<String> = repeated(text).into_iter().map(|(k, n, used)| repeated_note(&k, n, &used, "~/.config/rak/.env")).collect();
        assert_eq!(
            notes,
            [
                "RAK_PROVIDER is set 2 times in ~/.config/rak/.env: the last one, zai, is used",
                "RAK_MODEL is set 2 times in ~/.config/rak/.env: the last one, glm-5.2, is used",
                "OPENAI_API_KEY is set 2 times in ~/.config/rak/.env: the last one is used",
            ]
        );
        assert!(notes.iter().all(|n| !n.contains("=b") && !n.contains(" b,")), "a key's value is never shown");
    }

    #[test]
    fn names_are_listed_in_the_order_they_are_set() {
        let text = "# keys\nGROQ_API_KEY=g\nOPENAI_API_KEY=\nANTHROPIC_API_KEY=a\nGROQ_API_KEY=g2\nRAK_PROVIDER=zai\n";
        assert_eq!(assigned_in_order(text), ["GROQ_API_KEY", "ANTHROPIC_API_KEY", "RAK_PROVIDER"]);
    }

    #[test]
    fn an_empty_line_in_one_file_does_not_hide_a_key_from_another() {
        let mut keys = Keys::default();
        for (text, file) in [("A=global\n", "g"), ("A=\n", "p")] {
            keys.values.extend(parse_env(text).into_iter().filter(|(_, v)| !v.is_empty()).map(|(k, v)| (k, (v, PathBuf::from(file)))));
        }
        assert_eq!(keys.get("A").as_deref(), Some("global"));
    }

    #[test]
    fn picks_are_kept_per_provider() {
        let list = parse_models("ollama=kimi-k2.6:cloud\nopenrouter = x/y\nbroken\nempty=\n");
        assert_eq!(list, [("ollama".to_string(), "kimi-k2.6:cloud".to_string()), ("openrouter".into(), "x/y".into())]);
        let list = with_model(list, "openrouter", "x/z");
        let list = with_model(list, "https://example.com/v1", "m");
        assert_eq!(list[1].1, "x/z");
        assert_eq!(list[2], ("https://example.com/v1".to_string(), "m".to_string()));
        assert_eq!(parse_models("https://example.com/v1=m\n")[0].0, "https://example.com/v1", "an address keeps its colon");
    }

    #[test]
    fn an_empty_value_followed_by_a_comment_is_empty() {
        let parsed = parse_env("A=      # the key for A\nB=b   # the key for B\nC='#not a comment'\n");
        assert_eq!(parsed["A"], "");
        assert_eq!(parsed["B"], "b");
        assert_eq!(parsed["C"], "#not a comment");
    }

    #[test]
    fn the_template_lists_every_known_key_and_sets_none() {
        let parsed = parse_env(TEMPLATE);
        for (name, _) in KNOWN {
            assert_eq!(TEMPLATE.contains(name), !hidden(name), "{name}: in .env.example unless it is hidden");
        }
        assert!(!TEMPLATE.contains("/mic") && !TEMPLATE.to_lowercase().contains("speech"), "/mic is not shown yet");
        // The settings have plain lines of their own, so they are filled in, not uncommented.
        for setting in ["RAK_PROVIDER", "RAK_MODEL", "RAK_BASE_URL", "RAK_API_KEY"] {
            assert!(parsed.contains_key(setting), "{setting} has no line in .env.example");
        }
        let provider_list = TEMPLATE.split("RAK_PROVIDER is one of:").nth(1).unwrap().split("RAK_PROVIDER=").next().unwrap();
        for provider in rak::providers::all() {
            let named = provider_list.split(|c: char| c == ',' || c.is_whitespace()).any(|word| word == provider.name);
            assert!(named, "{} is missing from the RAK_PROVIDER list in .env.example", provider.name);
            if let Some(key) = &provider.key {
                assert!(parsed.contains_key(key), "{key} ({}) has no line in .env.example", provider.name);
            }
        }
        assert!(parsed.values().all(String::is_empty), "the template must not set anything: {parsed:?}");
    }
}
