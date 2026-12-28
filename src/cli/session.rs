//! One run of rak: what it holds, how it is set up from the options, and
//! one request run and reported.

use super::args::{usage_error, Options, VERSION};
use super::editor::Editor;
use super::log::Log;
use super::output::{self, Ui};
use super::settings::{config_dir, key, last_model, load_keys, remember_model};
use super::style::{paint, Style};
use super::{approval, chain, chat, commands, markdown, menu, signals};
use rak::agent::{system_prompt, Agent, Config, Outcome, RunResult};
use rak::anthropic::Anthropic;
use rak::interrupt::Stop;
use rak::mcp;
use rak::provider::{Model, OpenAICompatible};
use rak::providers::{self, Provider};
use rak::text::grouped;
use rak::tools::web::WebSearch;
use rak::tools::{core_tools, Ctx};
use serde_json::json;
use std::cell::{Cell, RefCell};
use std::io::IsTerminal;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Instant;

/// Everything one run of rak holds.
pub struct Session {
    pub agent: Agent,
    /// The last request's answer (a workflow step reads its reply here).
    pub last_answer: String,
    pub o: Options,
    pub log: Log,
    pub ui: Rc<RefCell<Ui>>,
    pub auto: Rc<Cell<bool>>,
    pub stop: Stop,
    pub cwd: PathBuf,
    pub model: String,
    pub backend: Backend,
    pub window: usize,
    /// Where the window's number came from, for /usage.
    pub window_source: &'static str,
    /// The instruction files loaded (rak/rules.md, AGENTS.md, CLAUDE.md).
    pub instruction_files: Vec<String>,
    /// rak/project.md or rak/roadmap.md was there when the session started.
    pub has_notes: bool,
    /// Notes from earlier sessions put in this session's prompt.
    pub memory_notes: usize,
    /// The profile block now in the instructions (empty when none), so /me can replace it.
    pub profile_block: String,
    pub skills: rak::skills::Shared,
    /// The skills switched off, and the file that remembers them.
    pub skills_off: rak::skills::Shared,
    pub skills_off_file: Option<PathBuf>,
    /// Where `/skills add` saves: the user's skills folder, else the project's.
    pub skill_folder: PathBuf,
    pub requests: usize,
    /// The built-in tools' names, and what the MCP servers brought.
    pub core_tools: Vec<String>,
    pub mcp_servers: Vec<(String, usize)>,
    pub mcp_summary: Option<String>,
    pub mcp_problems: Vec<String>,
    /// The start note for a small window (`small_window_note`): shown with
    /// the start warnings, not under /mcp.
    pub window_note: Option<String>,
    pub server_of: Rc<RefCell<std::collections::HashMap<String, String>>>,
    /// What the next prompt starts with: a skill picked from /skills, waiting for its request.
    pub next_line: Option<String>,
    /// A request already typed (at the profile question): run at the next prompt without waiting.
    pub run_line: Option<String>,
    /// After a chat is continued: what is still allowed, or that it lapsed. None: nothing was.
    pub continued_note: Option<String>,
    /// What /undo put back, told to the model with the next request.
    pub undo_note: Option<String>,
    /// What the person allowed without asking (A, a, s): saved with the chat.
    pub granted: Rc<RefCell<approval::Granted>>,
    /// Tools of the user's own saved during a request: they join when it ends.
    pub fresh_tools: rak::tools::user::Fresh,
    /// This session's place in the folder's room (--talk); None otherwise.
    pub talk: Option<std::sync::Arc<rak::talk::Member>>,
    /// The phone, while this chat is attached with /remote (remote.rs).
    pub remote: Rc<RefCell<Option<std::sync::Arc<super::remote::Link>>>>,
    /// Where those tools live: this project's folder, and the one for every project.
    pub tool_folders: (PathBuf, Option<PathBuf>),
    /// MCP servers still connecting: a chat shows its prompt first, and
    /// `finish_mcp` brings their tools in before the first request.
    pub mcp_pending: Option<mcp::Connecting>,
    /// MCP servers that did not connect because they want a sign-in. They are
    /// tried again before a request once the sign-ins file has changed (a
    /// `/mcp login`, or `rak mcp login` run anywhere), and their tools join.
    pub mcp_sign_in: Vec<mcp::ServerConfig>,
    /// When that file was last changed, as seen when they failed.
    pub mcp_auth_seen: Option<std::time::SystemTime>,
    /// Where chats are saved (`~/.config/rak/sessions`), this project's folder
    /// in it, and this chat's id.
    pub sessions_dir: Option<PathBuf>,
    pub project_key: String,
    pub chat_id: String,
    pub todo: rak::tools::todo::TodoList,
    /// The chat's `/goal`.
    pub goal: super::goal_command::Shared,
    /// The next request, guessed in the background after each one in a chat.
    pub suggestion: std::sync::Arc<std::sync::Mutex<rak::suggest::Suggestion>>,
    /// Background helpers started by delegate, and their results.
    pub jobs: rak::helper_jobs::HelperJobs,
    /// True while a request only reports ended helpers (`PauseBackground`):
    /// shared with `Helpers`, which then refuses background calls.
    pub background_paused: Rc<Cell<bool>>,
    /// Text rak adds to the next request, after the person's own; taken by `run_one`.
    pub extra: Option<String>,
    /// The model delegate's helpers use, and what they spent since it was last counted.
    pub helper_model: Rc<RefCell<(Backend, String, usize)>>,
    /// The helper model (--helper-model), when one is set: helpers stay on it
    /// whatever the chat's model is.
    pub helper_fixed: Option<(Backend, String, usize)>,
    /// Where helpers run, shared with `Helpers`; set by `sync_helper_model`.
    pub helper_place: Rc<Cell<HelperPlace>>,
    /// The reasoning effort helpers use, kept up to date by /effort.
    pub helper_effort: Rc<RefCell<(Option<String>, bool)>>,
    pub helper_usage: Rc<Cell<rak::provider::Usage>>,
    /// Whether this request has brainstormed (once per request); `run_one` clears it.
    pub brainstormed: Rc<Cell<bool>>,
    /// The brainstorm tool, for /brainstorm on|off; None when the chat has no such tool.
    pub brainstorm: Option<Rc<super::brainstorm_tool::BrainstormTool>>,
    /// Tool calls the helpers made since last counted, and in this whole chat.
    pub helper_calls: Rc<Cell<usize>>,
    pub helper_calls_total: usize,
    /// Where the fallback chain stands, and what its hook needs.
    pub chain: Rc<RefCell<chain::State>>,
    pub asker: chain::Asker,
    /// The model that looks at images for a main model that can't (vision.rs),
    /// and whether the main model sees (None: the server didn't say).
    pub vision: Option<std::sync::Arc<std::sync::Mutex<rak::vision::Vision>>>,
    pub main_sees: Option<bool>,
    /// The tools' shared state: the background jobs (/jobs) live here.
    pub ctx: std::sync::Arc<Ctx>,
}

impl Session {
    /// Saves the chat; a no-op without a config folder or before the first request.
    pub fn save_chat(&self) {
        let Some(dir) = &self.sessions_dir else { return };
        if self.agent.history().is_empty() {
            return;
        }
        let allowed = self.granted.borrow().to_json();
        if let Err(why) = rak::sessions::save(dir, &self.project_key, &self.chat_id, self.agent.history(), &self.model, &allowed) {
            self.ui.borrow_mut().progress(Some(Style::Yellow), &format!("chat not saved: {why}"));
        }
    }

    /// Picks up a saved chat; it is saved under its own id from then on.
    pub fn resume(&mut self, path: &std::path::Path) -> Result<usize, String> {
        let history = rak::sessions::load(path)?;
        let count = history.len();
        self.agent.restore(history);
        // What was allowed in that chat is allowed again for RAK_ALLOW_HOURS
        // after it was given (24 by default); the caller says which it was.
        let mut granted = approval::Granted::from_json(&rak::sessions::load_allowed(path));
        self.continued_note = granted.on_continue(rak::sessions::now_seconds(), approval::allow_hours(key("RAK_ALLOW_HOURS").as_deref()));
        *self.granted.borrow_mut() = granted;
        self.chat_id = rak::sessions::id_of(path);
        rak::sessions::set_current(&self.chat_id);
        Ok(count)
    }
}

/// Added to the system prompt with code_map, delegate and todo; each sentence
/// only names a tool that is allowed. None when none of the three is.
fn big_projects(code_map: bool, delegate: bool, todo: bool) -> Option<String> {
    let mut parts = Vec::new();
    if code_map {
        parts.push(
            "In a codebase you don't know yet, start with code_map, then read only the parts you need \
     (read_file with start_line and end_line).",
        );
    } else {
        parts.push("In a codebase you don't know yet, read only the parts you need (read_file with start_line and end_line).");
    }
    if delegate {
        parts.push(
            "Give a question that means reading many files to delegate, so your own context \
     keeps room for the work.",
        );
    }
    if todo {
        parts.push("For work with three or more steps, keep a todo list.");
    }
    (code_map || delegate || todo).then(|| format!("\n\n{}", parts.join(" ")))
}

/// Pure, unit-tested. A prompt line naming the only Python there is, so the
/// model doesn't try the missing one first; None when both or neither exist.
pub fn python_note(has_python3: bool, has_python: bool) -> Option<&'static str> {
    match (has_python3, has_python) {
        (true, false) => Some("Python here is `python3` (there is no `python`)."),
        (false, true) => Some("Python here is `python` (there is no `python3`)."),
        _ => None,
    }
}

/// Added in --check-only mode, after the read-only note.
const CHECK_ONLY: &str = "\n\nCHECK-ONLY MODE: besides reading, you have run_shell to run tests, builds and other checks. \
     The operating system refuses any write to the project folder, so you cannot change files; report what must change \
     instead. Commands that only write elsewhere (a temporary folder, the build folder rak set) still work.";

/// A read-only prompt turned into a check-only one: the "no commands"
/// paragraph replaced by the check-only note, in the same place.
fn check_only_prompt(read_only: &str) -> String {
    if read_only.contains(rak::agent::READ_ONLY_NOTE) {
        read_only.replacen(rak::agent::READ_ONLY_NOTE, CHECK_ONLY, 1)
    } else {
        format!("{read_only}{CHECK_ONLY}")
    }
}

/// Which API rak speaks, where, and with which key.
#[derive(Clone, Debug, PartialEq)]
pub struct Backend {
    /// The provider's name ("openrouter"), or None for a server named only by
    /// its address.
    pub provider: Option<String>,
    pub anthropic: bool,
    /// A ChatGPT plan: the sign-in's token, read when a request is sent.
    pub chatgpt: bool,
    pub base_url: String,
    pub api_key: Option<String>,
}

impl Backend {
    /// Where the last model picked here is remembered: the provider's name,
    /// or the address of a server rak doesn't know by name.
    pub fn memory_key(&self) -> String {
        self.provider.clone().unwrap_or_else(|| self.base_url.clone())
    }
}

/// A one-off run with no model anywhere: what to do first.
const NOT_SET_UP: &str = "rak isn't set up yet: run rak setup (or just rak for a chat that sets itself up), or pass -m NAME.";

/// Pure — unit-tested. The model to start with:
/// 1. `-m` on the command line;
/// 2. in a chat, the model last picked for this provider;
/// 3. RAK_MODEL, when this is the default provider it was set for (not one
///    chosen with --provider or --base-url);
/// 4. outside a chat, the model last picked for this provider.
///
/// None: in a chat, list the provider's models to pick from.
pub fn choose_model(o: &Options, chat: bool, last_pick: Option<String>) -> Option<String> {
    let flag = o.model.clone().filter(|_| o.model_flag);
    let default = o.model.clone().filter(|_| !o.model_flag && !o.provider_flag && !o.base_url_flag);
    if chat {
        flag.or(last_pick).or(default)
    } else {
        flag.or(default).or(last_pick)
    }
}

/// Where rak keeps its keys: never opened to the file tools by /add-dir.
pub fn protected_folders() -> Vec<PathBuf> {
    config_dir().into_iter().collect()
}

/// Pure — unit-tested. Starts the chat at the provider picked last in this
/// folder, the way `/provider` moves one: its own address and key. Nothing
/// changes when it is the default provider already, or a server known only
/// by its address. A provider whose key is gone is left out, with a note.
pub fn start_at_pick(o: &mut Options, pick: &super::settings::Pick, has_key: &dyn Fn(&str) -> bool) -> Option<String> {
    let provider = providers::find(pick.provider.as_deref()?)?;
    if o.provider.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(&provider.name)) {
        return None;
    }
    if provider.chatgpt && !has_key(providers::CHATGPT_SIGN_IN) {
        return Some(format!(
            "this folder's last pick was {}, but you are not signed in to ChatGPT now; starting with the default. /provider {} signs in.",
            provider.label, provider.name
        ));
    }
    if let Some(name) = provider.key.as_ref().filter(|name| !has_key(name)) {
        return Some(format!(
            "this folder's last pick was {}, but {name} is not set now; starting with the default. /provider {} asks for the key.",
            provider.label, provider.name
        ));
    }
    o.provider = Some(provider.name.clone());
    o.provider_flag = true;
    (o.base_url, o.base_url_flag, o.api_key_env) = (None, false, None);
    None
}

/// Where the last pick is remembered for these options, before a model is
/// chosen (a claude-* model can move a run to Anthropic, so the candidate counts).
fn memory_key_for(o: &Options, candidate: Option<&str>) -> Option<String> {
    let route = route(o, candidate, key("ANTHROPIC_API_KEY").is_some()).ok()?;
    Some(route.provider.map(|p| p.name.clone()).unwrap_or(route.base_url))
}

/// Which variable the key comes from.
#[derive(Debug, PartialEq)]
pub enum KeySource {
    /// No key: a server on this machine.
    None,
    /// This variable, and it must be set; the text says who wants it.
    Required(String, String),
    /// This variable when it is set, otherwise no key.
    IfSet(&'static str),
}

/// Where a run goes, before any key is read.
#[derive(Debug, PartialEq)]
pub struct Route {
    pub provider: Option<&'static Provider>,
    pub base_url: String,
    pub key: KeySource,
}

/// Pure — unit-tested. Where a run goes and which key it sends.
///
/// - `--provider NAME`: that provider's own address and its own key.
/// - Nothing named: Ollama on this machine, or Anthropic for a claude-*
///   model when ANTHROPIC_API_KEY is set.
/// - `ollama` with no address given: OLLAMA_HOST, if set.
/// - An address alone (`--base-url`): that server, with RAK_API_KEY if set.
/// - `--api-key-env NAME` always picks the key.
///
/// Defaults from the .env files never mix with flags: `--provider` on the
/// command line ignores RAK_BASE_URL, and `--base-url` ignores RAK_PROVIDER.
/// So one provider's key never goes to another's server.
pub fn route(o: &Options, model: Option<&str>, has_anthropic_key: bool) -> Result<Route, String> {
    let (provider, base_url) = match (o.provider_flag, o.base_url_flag) {
        (true, false) => (o.provider.as_deref(), None),
        (false, true) => (None, o.base_url.as_deref()),
        _ => (o.provider.as_deref(), o.base_url.as_deref()),
    };
    let named = match provider {
        Some(name) => Some(providers::find(name).ok_or(format!("unknown provider `{name}`. Known: {}", providers::names()))?),
        None => match base_url {
            Some(url) if url.contains("anthropic.com") => providers::find("anthropic"),
            Some(_) => None,
            None if has_anthropic_key && model.is_some_and(|m| m.starts_with("claude-")) => providers::find("anthropic"),
            None => providers::find("ollama"),
        },
    };
    let key = match (o.api_key_env.as_deref(), named) {
        (Some(name), _) => KeySource::Required(name.to_string(), "named with --api-key-env".to_string()),
        (None, Some(p)) => match &p.key {
            Some(name) => KeySource::Required(name.clone(), format!("{} needs it", p.label)),
            None => KeySource::None,
        },
        (None, None) => KeySource::IfSet("RAK_API_KEY"),
    };
    // Ollama's own variable points `ollama` at another machine, after --base-url and RAK_BASE_URL.
    let ollama_host = || named.filter(|p| p.name == "ollama").and(o.ollama_host.as_deref()).and_then(providers::ollama_host_url);
    let base_url = base_url.map(str::to_string).or_else(ollama_host).or_else(|| named.map(|p| p.base_url.clone())).unwrap_or_default();
    Ok(Route { provider: named, base_url, key })
}

/// For people: "OpenRouter", or the address of a server rak doesn't know by name.
pub fn provider_label(backend: &Backend) -> String {
    match backend.provider.as_deref().and_then(providers::find) {
        Some(p) => p.label.clone(),
        None => backend.base_url.clone(),
    }
}

/// The backend for the options and model, or why there can't be one.
pub fn backend(o: &Options, model: Option<&str>) -> Result<Backend, String> {
    let route = route(o, model, key("ANTHROPIC_API_KEY").is_some())?;
    let api_key = match &route.key {
        KeySource::None => None,
        KeySource::IfSet(name) => key(name),
        KeySource::Required(name, why) => Some(key(name).ok_or(format!(
            "{name} is not set ({why}). Give it with `rak keys set {name}` (or `rak setup`), or add it to ~/.config/rak/.env; `rak keys` shows which keys are set"
        ))?),
    };
    Ok(Backend {
        provider: route.provider.map(|p| p.name.clone()),
        anthropic: route.provider.is_some_and(|p| p.anthropic),
        chatgpt: route.provider.is_some_and(|p| p.chatgpt),
        base_url: route.base_url,
        api_key,
    })
}

/// The effort to send this model: the chat's default is left out for a model
/// whose server already refused the field.
pub fn effort_for(o: &Options, backend: &Backend, model: &str) -> Option<String> {
    if o.effort_auto && rak::provider::refused_effort(&backend.base_url, model) {
        return None;
    }
    o.effort.clone()
}

/// Pure — unit-tested. The API key, when the backend is OpenAI's own API:
/// that goes by the Responses route (see chatgpt/mod.rs). Another address
/// for the openai provider (a proxy, Azure) keeps chat completions.
pub fn responses_key(backend: &Backend) -> Option<String> {
    let official =
        backend.provider.as_deref() == Some("openai") && backend.base_url.trim_end_matches('/') == rak::chatgpt::DEFAULT_BASE_URL;
    backend.api_key.clone().filter(|_| official)
}

pub fn make_provider(o: &Options, backend: &Backend, model: &str, stop: &Stop) -> Box<dyn Model + Send> {
    if backend.anthropic {
        let mut provider = Anthropic::new(&backend.base_url, backend.api_key.clone().unwrap_or_default(), model);
        provider.effort = effort_for(o, backend, model);
        provider.effort_optional = o.effort_auto;
        provider.max_tokens = o.max_tokens;
        provider.stop = stop.clone();
        return Box::new(provider);
    }
    if backend.chatgpt {
        // No max_tokens: the plan route refuses a reply cap.
        let mut provider = rak::chatgpt::ChatGpt::new(&backend.base_url, model);
        provider.effort = effort_for(o, backend, model);
        provider.effort_optional = o.effort_auto;
        provider.stop = stop.clone();
        return Box::new(provider);
    }
    if let Some(key) = responses_key(backend) {
        // OpenAI's own API takes tools with an effort only on /v1/responses.
        let mut provider = rak::chatgpt::ChatGpt::with_api_key(&backend.base_url, model, key);
        provider.effort = effort_for(o, backend, model);
        provider.effort_optional = o.effort_auto;
        provider.max_tokens = o.max_tokens;
        provider.stop = stop.clone();
        return Box::new(provider);
    }
    let mut provider = OpenAICompatible::new(&backend.base_url, backend.api_key.clone(), model);
    provider.effort = effort_for(o, backend, model);
    provider.effort_optional = o.effort_auto;
    provider.max_tokens = o.max_tokens;
    provider.stop = stop.clone();
    Box::new(provider)
}

/// The vision model from --vision-model / RAK_VISION_MODEL, on
/// --vision-provider / RAK_VISION_PROVIDER, else on the main provider. None
/// when no vision model is named; an error when it can't be reached (no key).
pub fn make_vision(o: &Options, stop: &Stop) -> Result<Option<rak::vision::Vision>, String> {
    let Some(model) = o.vision_model.clone() else { return Ok(None) };
    let mut vo = o.clone();
    if let Some(provider) = &o.vision_provider {
        vo.provider = Some(provider.clone());
        vo.base_url = None;
    }
    // A description wants no reasoning budget or reply cap from the main model.
    vo.effort = None;
    vo.effort_auto = false;
    vo.max_tokens = None;
    let backend = backend(&vo, Some(&model))?;
    let name = format!("{}/{model}", backend.provider.as_deref().unwrap_or(backend.base_url.as_str()));
    Ok(Some(rak::vision::Vision::new(make_provider(&vo, &backend, &model, stop), name)))
}

/// Pure — unit-tested. The options a helper on the helper model is made
/// with: on its own provider (the chat's address and key setting don't go
/// with it, as chain::offer does for a fallback), and never the chat
/// model's --context.
pub fn helper_options(o: &Options) -> Options {
    let mut h = o.clone();
    h.context = None;
    if let Some(provider) = o.helper_provider.as_ref().filter(|p| o.provider.as_deref() != Some(p.as_str())) {
        h.provider = Some(provider.clone());
        h.provider_flag = true;
        (h.base_url, h.base_url_flag, h.api_key_env) = (None, false, None);
    }
    h
}

/// Pure — unit-tested. The options a helper's model is made with. On the
/// chat's model: the chat's effort (`effort`, kept up to date by /effort)
/// and reply cap. On a helper model of its own (`own_model`): neither, as
/// `make_vision` does, since they were meant for the chat's model.
pub fn helper_make_options(o: &Options, effort: (Option<String>, bool), own_model: bool) -> Options {
    let mut h = o.clone();
    if own_model {
        (h.effort, h.effort_auto, h.max_tokens) = (None, false, None);
    } else {
        (h.effort, h.effort_auto) = effort;
    }
    h
}

/// The helper model from --helper-model / RAK_HELPER_MODEL, on
/// --helper-provider / RAK_HELPER_PROVIDER, else on the chat's provider.
/// None when none is named; an error when it can't be reached (no key).
pub fn make_helper_backend(o: &Options, stop: &Stop) -> Result<Option<(Backend, String, usize)>, String> {
    let Some(model) = o.helper_model.clone() else { return Ok(None) };
    let h = helper_options(o);
    let backend = backend(&h, Some(&model))?;
    let provider = make_provider(&h, &backend, &model, stop);
    let (window, _) = window_for(&h, provider.as_ref());
    Ok(Some((backend, model, window)))
}

/// Pure — unit-tested. The model helpers use: the helper model when one is
/// set, else the chat's.
pub fn helper_target<T: Clone>(fixed: Option<&T>, chat: T) -> T {
    fixed.cloned().unwrap_or(chat)
}

/// Where helpers run, kept up to date by `sync_helper_model`: on a helper
/// model of their own (it gets no effort or reply cap meant for the chat's),
/// and whether on the chat's server (where background helpers leave the chat
/// one request; `delegate::background_limit`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HelperPlace {
    pub own_model: bool,
    pub shares_chat_server: bool,
}

/// Pure — unit-tested. `fixed`: the helper model's backend, when one is set.
pub fn helper_place(fixed: Option<&Backend>, chat: &Backend) -> HelperPlace {
    HelperPlace { own_model: fixed.is_some(), shares_chat_server: fixed.is_none_or(|b| b.base_url == chat.base_url) }
}

/// While a request only reports ended background helpers: no new background
/// helper starts (`Host::background_paused`). Set by `new`, cleared when
/// dropped, so an early return or a panic can't leave it set.
pub struct PauseBackground(Rc<Cell<bool>>);

impl PauseBackground {
    pub fn new(flag: &Rc<Cell<bool>>) -> Self {
        flag.set(true);
        PauseBackground(flag.clone())
    }
}

impl Drop for PauseBackground {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// After the chat's model, window or helper settings change: helpers follow
/// the chat unless a helper model is set.
pub fn sync_helper_model(s: &Session) {
    *s.helper_model.borrow_mut() = helper_target(s.helper_fixed.as_ref(), (s.backend.clone(), s.model.clone(), s.window));
    s.helper_place.set(helper_place(s.helper_fixed.as_ref().map(|(b, _, _)| b), &s.backend));
}

/// --context wins; then what the server says; then a guess.
pub fn window_for(o: &Options, provider: &dyn Model) -> (usize, &'static str) {
    // Asking the server is a request: only when --context didn't say.
    match o.context {
        Some(n) => (n, "set with --context"),
        None => provider.window_and_source().unwrap_or((128_000, "assumed — the server didn't say; set it with --context")),
    }
}

/// Pure — unit-tested. The start note for a window of 16,384 tokens or
/// fewer: where the number came from and how to get more room.
pub fn small_window_note(window: usize, source: &str, model: &str) -> Option<String> {
    if window > rak::agent::SMALL_WINDOW {
        return None;
    }
    let more = if source.contains("Ollama") {
        " For more room, set OLLAMA_CONTEXT_LENGTH on the server."
    } else if source.contains("llama.cpp") {
        " For more room, start llama-server with a larger -c."
    } else {
        ""
    };
    Some(format!("The window for {model} is {} tokens ({source}), so rak trims and summarizes early.{more}", grouped(window as u64)))
}

/// Sets up a run from the options and does it: a chat, or one request.
/// Returns the exit code.
pub fn run(mut o: Options) -> i32 {
    let cwd = o.cwd.clone().unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    if !cwd.is_dir() {
        usage_error(&format!("{} is not a folder", cwd.display()));
    }
    // Several agents in one folder would each rewrite the project's journal.
    if o.talk {
        o.no_notes = true;
    }
    // What the folder brings of its own (.rak/mcp.json, skills, routines, a
    // .env with rak settings) is used only in a trusted folder: asked once in
    // a terminal, never in an unattended run.
    let can_ask = std::io::stdin().is_terminal() && std::io::stderr().is_terminal() && !(o.yes && o.task.is_some());
    let (trusted, trust_note) = super::trust::decide(&cwd, o.trust, can_ask, std::io::stderr().is_terminal());
    // First run: a chat with no key file and nothing chosen asks for a
    // provider, its key and a model, and saves them, before anything is read.
    let can_set_up = o.task.is_none() && !o.json && o.replay.is_none() && std::io::stdin().is_terminal() && std::io::stdout().is_terminal();
    let chosen = o.model.is_some() || o.provider.is_some() || o.base_url.is_some() || {
        let keys = super::settings::Keys::load(&cwd, trusted);
        ["RAK_PROVIDER", "RAK_MODEL", "RAK_BASE_URL"].iter().any(|name| keys.get(name).is_some())
    };
    let has_key_file = super::settings::global_key_file().is_some_and(|file| file.exists());
    if super::setup::needed(can_set_up, has_key_file, chosen) {
        let color = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        if super::setup::run(color).is_none() {
            println!("Nothing was saved. Run `rak setup` when you're ready, or start with a model: rak -m NAME");
            std::process::exit(1);
        }
    }
    load_keys(&cwd, trusted);
    // A chat starts with what was picked last in this folder (.rak/model),
    // unless the command line or the environment names a provider. Read only
    // in a trusted folder; a one-off run follows the settings alone.
    let starts_chat = o.task.is_none() && std::io::stdin().is_terminal() && !o.json;
    let named = o.provider.is_some() || o.base_url.is_some();
    let pick = if starts_chat && trusted { super::settings::project_pick(&cwd) } else { None };
    if starts_chat && trusted {
        super::settings::keep_picks_in(&cwd);
    }
    // Defaults may also come from the .env files.
    // The model goes with the provider: one from the global file is not
    // paired with a provider from the project's .env.
    if o.model.is_none() {
        let (model, note) = super::settings::default_model();
        if let Some(note) = note {
            eprintln!("rak: {note}");
        }
        o.model = model;
    }
    o.provider = o.provider.or_else(|| key("RAK_PROVIDER"));
    o.base_url = o.base_url.or_else(|| key("RAK_BASE_URL"));
    o.ollama_host = o.ollama_host.or_else(|| key("OLLAMA_HOST"));
    o.no_suggest = o.no_suggest || super::settings_command::is_off(key("RAK_SUGGEST").as_deref());
    // Opt-in: on kimi it cost about twice the input for no more working programs (bench/terminal).
    o.terminal_check = o.terminal_check || super::settings_command::is_on(key("RAK_TERMINAL_CHECK").as_deref());
    if let Some(pick) = pick.as_ref().filter(|_| !named) {
        let is_set = |name: &str| match name {
            providers::CHATGPT_SIGN_IN => rak::chatgpt::auth::status().is_some(),
            _ => key(name).is_some(),
        };
        if let Some(note) = start_at_pick(&mut o, pick, &is_set) {
            eprintln!("rak: {note}");
        }
    }
    if let Some(typed) = pick.as_ref().and_then(|p| p.effort.clone()).filter(|_| o.effort.is_none() && !o.effort_none) {
        match super::args::effort_level(&typed) {
            Some(level) => o.effort = Some(level),
            None => o.effort_none = super::args::is_default_effort(&typed),
        }
    }
    if o.effort.is_none() && !o.effort_none {
        if let Some(typed) = key("RAK_EFFORT").filter(|e| !e.trim().is_empty()) {
            match super::args::effort_level(&typed) {
                Some(level) => o.effort = Some(level),
                None if super::args::is_default_effort(&typed) => o.effort_none = true,
                None => eprintln!("rak: RAK_EFFORT={typed} is not a level (low, medium, high, xhigh, max or default); ignoring it"),
            }
        }
    }
    o.vision_model = o.vision_model.or_else(|| key("RAK_VISION_MODEL")).filter(|m| !m.trim().is_empty());
    o.vision_provider = o.vision_provider.or_else(|| key("RAK_VISION_PROVIDER")).filter(|p| !p.trim().is_empty());
    o.helper_model = o.helper_model.or_else(|| key("RAK_HELPER_MODEL")).filter(|m| !m.trim().is_empty());
    o.helper_provider = o.helper_provider.or_else(|| key("RAK_HELPER_PROVIDER")).filter(|p| !p.trim().is_empty());
    o.background_helpers = !super::settings_command::is_off(key("RAK_BACKGROUND_HELPERS").as_deref());

    let stdin_tty = std::io::stdin().is_terminal();
    let stdout_tty = std::io::stdout().is_terminal();
    let chat = o.task.is_none() && stdin_tty && !o.json;
    // A chat starts at medium effort when none is set; a one-off run sends
    // none unless asked, so scripts and benchmarks get the model's own default.
    if chat && o.effort.is_none() && !o.effort_none {
        o.effort = Some(super::args::CHAT_EFFORT.to_string());
        o.effort_auto = true;
    }
    let no_color = std::env::var_os("NO_COLOR").is_some();
    let out_color = stdout_tty && !no_color;
    let err_color = std::io::stderr().is_terminal() && !no_color;

    // One stop flag for the loop, the model stream and a running command.
    let ctx = Ctx::new(&cwd, o.any_path);
    for folder in &o.add_dirs {
        if let Err(why) = ctx.add_folder(folder, &protected_folders()) {
            usage_error(&format!("--add-dir: {why}"));
        }
    }
    output::set_project(&ctx.cwd);
    let stop = ctx.stop.clone();
    #[cfg(unix)]
    signals::install(stop.clone());

    let mut editor = Editor::new(config_dir().map(|d| d.join("history")), menu::commands(commands::HELP), out_color);

    // The model: named with -m, or the last one picked for this provider, or
    // RAK_MODEL, or (in a chat) picked now from the provider's list.
    let candidate = o.model.clone().filter(|_| o.model_flag || (!o.provider_flag && !o.base_url_flag));
    let memory = memory_key_for(&o, candidate.as_deref());
    // The model picked last in this folder, when the chat starts at the provider it was picked at.
    let picked_here = pick.as_ref().filter(|p| p.provider.is_some() && p.provider == memory).and_then(|p| p.model.clone());
    let model_name = match choose_model(&o, chat, picked_here.or_else(|| memory.as_deref().and_then(last_model))) {
        // A chat says so before the first prompt when the server hasn't got it.
        Some(name) if chat && o.replay.is_none() => check_listed(&o, name, &stop, out_color),
        Some(name) => name,
        None if chat => {
            let backend = backend(&o, None).unwrap_or_else(|why| usage_error(&why));
            println!("No model picked yet for {}. These are its models:", provider_label(&backend));
            let picked = chat::pick_model(make_provider(&o, &backend, "", &stop).as_ref(), None, out_color);
            let Some(name) = picked else { usage_error("no model named. Pass --model NAME or set RAK_MODEL") };
            remember_model(&backend.memory_key(), &name);
            super::settings::save_pick(&backend.memory_key(), &name);
            name
        }
        None => {
            eprintln!("{}", no_model_message(&o));
            std::process::exit(2);
        }
    };

    let backend = backend(&o, Some(&model_name)).unwrap_or_else(|why| usage_error(&why));
    let provider = make_provider(&o, &backend, &model_name, &stop);
    // Developer runs (from SwiftAgentKit's replay harness): play a recording
    // instead of a model, or record this one's replies.
    let provider: Box<dyn rak::provider::Model> = match (&o.replay, &o.record) {
        (Some(file), _) => match rak::replay::Replay::from_file(file) {
            Ok(replay) => Box::new(replay),
            Err(why) => usage_error(&why),
        },
        (None, Some(file)) => Box::new(rak::replay::Recording::new(provider, file)),
        (None, None) => provider,
    };
    let (window, window_source) = window_for(&o, provider.as_ref());

    // The project's instructions (rak/rules.md, AGENTS.md, CLAUDE.md) and its
    // notes in rak/ (project.md, roadmap.md): loaded, so a session starts
    // oriented instead of spending its first steps reading them.
    let project_notes = rak::notes::read(&ctx.cwd);
    let notes = project_notes.instructions_text();
    let mut config = Config {
        system_prompt: system_prompt(&ctx.cwd, o.read_only, notes.as_deref()),
        // In a room one request spans the whole conversation, waits included.
        max_turns: turn_limit(o.max_turns, chat && !o.talk),
        context_window: window,
    };
    // The /init suggestion is for a chat; a one-off run has nobody to type it.
    if chat || project_notes.exists() {
        config.system_prompt.push_str(&rak::notes::prompt_block(&project_notes));
    }
    if let Some(text) = &project_notes.where_ {
        let cwd = ctx.cwd.clone();
        config.system_prompt.push_str(&rak::notes::where_block(text, |path| cwd.join(path).exists()));
    }
    let instruction_files: Vec<String> = project_notes.instructions.iter().map(|(name, _)| name.clone()).collect();
    let has_notes = project_notes.exists();
    // Skills: the project's own (.rak/skills) win over the user's (~/.config/rak/skills).
    let skill_folders = rak::skills::folders(&ctx.cwd, config_dir().as_deref());
    // --tools: only the tools named there (none: no tools at all).
    let allowed = |name: &str| tool_allowed(o.tools.as_deref(), name);
    // Plus the ones built into rak for this system; --no-skills leaves all of
    // them out, and so does a --tools list without use_skill.
    let skills_on = !o.no_skills && allowed("use_skill");
    let skill_sources: Vec<PathBuf> = if trusted { skill_folders.clone() } else { skill_folders[1..].to_vec() };
    let all_skills = if !skills_on { Vec::new() } else { rak::skills::load_with_built_in(&skill_sources, std::env::consts::OS) };
    // The ones the person switched off stay on disk and out of the agent's sight.
    let skills_off_file = config_dir().map(|dir| rak::skills::off_file(&dir));
    let off_names = skills_off_file.as_deref().map(rak::skills::read_off).unwrap_or_default();
    let (loaded, loaded_off) = rak::skills::split_off(all_skills, &off_names);
    // The index is fixed for the session, so the prompt stays cacheable; a skill
    // saved now is loadable at once and listed from the next session.
    config.system_prompt.push_str(&rak::skills::index(&loaded));
    // Notes from earlier sessions, read once: the prompt stays the same all session.
    let (memory_file, user_memory_file) = rak::memory::files(&ctx.cwd, config_dir().as_deref());
    let memory_notes = if o.no_memory {
        0
    } else {
        let (project_notes, user_notes) = rak::memory::load(&memory_file, user_memory_file.as_deref());
        config.system_prompt.push_str(&rak::memory::prompt_block(&project_notes, &user_notes));
        project_notes.len() + user_notes.len()
    };
    // The person's own profile (user.md), read with the memory: one small file.
    let profile_block = rak::profile::prompt_block(&rak::profile::load(config_dir().as_deref()));
    config.system_prompt.push_str(&profile_block);
    let skills: rak::skills::Shared = std::sync::Arc::new(std::sync::RwLock::new(loaded));
    let skills_off: rak::skills::Shared = std::sync::Arc::new(std::sync::RwLock::new(loaded_off));
    let log = Log::open(o.log.as_ref());
    let live = stdout_tty && !o.json && !o.no_stream;
    let ui = Rc::new(RefCell::new(Ui {
        chat,
        show: !o.quiet && !o.json,
        out_color,
        err_color,
        live,
        renderer: (out_color && !o.json).then(markdown::Renderer::default),
        line_open: false,
        asked: false,
        // Where progress goes, when that is a terminal: never a pipe or --json.
        thinking: (!o.quiet && !o.json && if chat { stdout_tty } else { std::io::stderr().is_terminal() })
            .then(|| super::thinking::Thinking::new(chat, if chat { out_color } else { err_color })),
    }));

    // What is kept for later sessions (skills, routines, memory notes, the
    // journal) needs someone to approve it. An unattended run (one request
    // with -y, as a benchmark or CI runs it) keeps nothing, so it never
    // writes files of its own into the project it was given.
    let keeps = (chat || !o.yes) && !o.read_only;
    let mut tools = core_tools(&ctx, o.read_only);
    // --check-only: a checker that runs tests but cannot change the project.
    // The sandbox enforces it; with no sandbox the run stays plain read-only.
    if o.check_only {
        match rak::tools::shell::RunShell::guarded(ctx.clone()) {
            Some(shell) => {
                config.system_prompt = check_only_prompt(&config.system_prompt);
                tools.push(Box::new(shell));
            }
            None => eprintln!(
                "{}",
                paint(err_color, Style::Yellow, "--check-only: the sandbox can't be applied here (not macOS, or already inside a sandbox); this run is read-only with no commands.")
            ),
        }
    }
    // Web search, when there is a Tavily key. It only reads, so read-only mode keeps it.
    if let Some(tavily) = key("TAVILY_API_KEY") {
        tools.push(Box::new(WebSearch::new(tavily)));
    }
    // This project's earlier chats, for questions about them. A chat only: a
    // one-off run has none to ask about, and pays nothing for the tool.
    if let Some(dir) = config_dir().filter(|_| chat && allowed("past_chats")) {
        tools.push(Box::new(rak::tools::chats::PastChats { dir: dir.join("sessions"), key: rak::sessions::project_key(&ctx.cwd) }));
    }
    if skills_on {
        tools.push(Box::new(rak::skills::UseSkill::new(skills.clone())));
        // Switching one off or on changes what later sessions see, so read-only leaves it out.
        if keeps && allowed("set_skill") {
            tools.push(Box::new(rak::skills::SetSkill { on: skills.clone(), off: skills_off.clone(), file: skills_off_file.clone() }));
        }
        // Writing skills changes what later sessions do, so read-only leaves it out.
        if keeps && allowed("save_skill") {
            config.system_prompt.push_str(rak::skills::save::LEARNING);
            let user = skill_folders.get(1).cloned();
            tools.push(Box::new(rak::skills::save::SaveSkill::new(skills.clone(), skill_folders[0].clone(), user)));
        }
    }
    // Engines (videos with Remotion, PDFs with Typst), kept in one place for every project.
    // Downloading one changes the machine, so read-only leaves it out.
    if let Some(home) = rak::engines::home().filter(|_| !o.read_only && allowed("use_engine")) {
        let say = std::sync::Arc::new(move |line: &str| eprintln!("{}", paint(err_color, Style::Dim, line)));
        tools.push(Box::new(rak::engines::UseEngine { home, stop: stop.clone(), say }));
    }
    // Routines: saved steps that run with no model between them. Saving one
    // changes what later sessions can do, so read-only leaves them out.
    let routine_folders = rak::routines::folders(&ctx.cwd, config_dir().as_deref());
    if keeps {
        tools.push(Box::new(rak::routines::SaveRoutine { project: routine_folders.0.clone(), user: routine_folders.1.clone() }));
    }
    // Workflows: saving, scheduling or removing one changes what runs later
    // on its own, so read-only and unattended runs leave the tool out.
    if keeps && allowed("workflow") {
        tools.push(Box::new(super::workflow_command::WorkflowTool { project: ctx.cwd.clone(), options: o.clone() }));
    }
    // Keeping a note changes what later sessions do, so read-only leaves it out.
    if !o.no_memory && keeps {
        tools.push(Box::new(rak::memory::Remember { project_file: memory_file.clone(), user_file: user_memory_file.clone() }));
    }
    // Images: a model that sees gets them itself; one that can't goes
    // through the vision model when one is set (vision.rs).
    let main_sees = provider.sees_images();
    let vision = match make_vision(&o, &stop) {
        Ok(vision) => vision.map(|mut v| {
            v.active = main_sees != Some(true);
            std::sync::Arc::new(std::sync::Mutex::new(v))
        }),
        Err(why) => {
            eprintln!("{}", paint(err_color, Style::Yellow, &format!("The vision model can't be used: {why}")));
            None
        }
    };
    // view_image, unless nothing can see.
    if main_sees != Some(false) || vision.is_some() {
        tools.push(Box::new(rak::tools::image::ViewImage(ctx.clone(), vision.clone())));
    }
    // delegate: a helper agent with read-only tools and a fresh context, on
    // the chat's current model (`helper_model`, kept up to date by /model).
    let helper_fixed = match make_helper_backend(&o, &stop) {
        Ok(fixed) => fixed,
        Err(why) => {
            eprintln!(
                "{}",
                paint(err_color, Style::Yellow, &format!("The helper model can't be used: {why}; helpers use the chat's model."))
            );
            None
        }
    };
    let helper_model = Rc::new(RefCell::new(helper_target(helper_fixed.as_ref(), (backend.clone(), model_name.clone(), window))));
    let helper_effort = Rc::new(RefCell::new((o.effort.clone(), o.effort_auto)));
    let helper_place = Rc::new(Cell::new(helper_place(helper_fixed.as_ref().map(|(b, _, _)| b), &backend)));
    // Approvals and fallbacks: -y (or /yes) runs everything; otherwise ask at
    // the terminal, and with no terminal to ask, approvals stop.
    let auto = Rc::new(Cell::new(o.yes));
    let interactive = stdin_tty && std::io::stderr().is_terminal();
    let asker = chain::Asker { o: o.clone(), stop: stop.clone(), ui: ui.clone(), auto: auto.clone(), interactive, color: err_color };
    // A writing helper's edits and commands are asked about like the agent's
    // own; the question is set up below, with the agent's.
    let helper_approve: HelperApprove = Default::default();
    let background_paused = Rc::new(Cell::new(false));
    let delegate = rak::delegate::Delegate::new(Box::new(Helpers {
        approve: helper_approve.clone(),
        current: helper_model.clone(),
        effort: helper_effort.clone(),
        o: o.clone(),
        stop: stop.clone(),
        ui: ui.clone(),
        ctx: ctx.clone(),
        asker: asker.clone(),
        notes: notes.clone(),
        tavily: key("TAVILY_API_KEY"),
        chains: RefCell::new(Vec::new()),
        on_terminal: chat && interactive,
        background_setting: o.background_helpers,
        paused: background_paused.clone(),
        place: helper_place.clone(),
    }));
    let (helper_usage, helper_calls) = (delegate.usage.clone(), delegate.calls.clone());
    let helper_jobs = delegate.jobs.clone();
    tools.push(Box::new(delegate));
    // brainstorm: a few rounds with another model, no tools on its side; not
    // in a workflow's steps, where nobody asked for it.
    let brainstormed = Rc::new(Cell::new(false));
    let brainstorm = (o.workflow.is_none() && allowed("brainstorm")).then(|| {
        Rc::new(super::brainstorm_tool::BrainstormTool {
            o: o.clone(),
            stop: stop.clone(),
            ui: ui.clone(),
            usage: helper_usage.clone(),
            used: brainstormed.clone(),
            lists: RefCell::new(Vec::new()),
            mode: RefCell::new(None),
        })
    });
    if let Some(b) = &brainstorm {
        tools.push(Box::new(super::brainstorm_tool::Shared(b.clone())));
    }
    // When to use code_map, delegate and todo: without this line, models
    // searched and read whole files of a 45-file project instead.
    if let Some(text) = big_projects(allowed("code_map"), allowed("delegate"), allowed("todo")) {
        config.system_prompt.push_str(&text);
    }
    if allowed("run_shell") {
        if let Some(line) = python_note(super::term::on_path("python3"), super::term::on_path("python")) {
            config.system_prompt.push('\n');
            config.system_prompt.push_str(line);
        }
    }
    // The task list, for work with several steps.
    let todo = rak::tools::todo::TodoList::default();
    tools.push(Box::new(rak::tools::todo::Todo(todo.clone())));
    // The user's own tools: one script each (tools::user). The project's are
    // programs that came with the folder, so they wait for its trust; a
    // read-only run keeps only the ones marked as changing nothing.
    let tool_folders = rak::tools::user::folders(&ctx.cwd, config_dir().as_deref());
    let fresh_tools: rak::tools::user::Fresh = Default::default();
    let own_from: Vec<PathBuf> = trusted.then(|| tool_folders.0.clone()).into_iter().chain(tool_folders.1.clone()).collect();
    let (own, mut own_tool_problems) = rak::tools::user::load(&own_from);
    {
        for spec in own {
            if tools.iter().any(|t| t.name() == spec.name) {
                own_tool_problems.push(format!("{}: left out, rak has a tool named {} already", spec.file.display(), spec.name));
            } else if !o.read_only || spec.safe {
                tools.push(Box::new(rak::tools::user::UserTool { spec, cwd: ctx.cwd.clone(), key_of: key, stop: stop.clone() }));
            }
        }
        // Saving one changes what later sessions can run, so read-only leaves it out.
        if keeps && allowed("save_tool") {
            let mut taken: Vec<String> = tools.iter().map(|t| t.name().to_string()).collect();
            taken.extend(["save_tool", "load_tools", "run_routine", "artifact_read", "artifact_search"].map(String::from));
            tools.push(Box::new(rak::tools::user::SaveTool {
                project: tool_folders.0.clone(),
                user: tool_folders.1.clone(),
                cwd: ctx.cwd.clone(),
                key_of: key,
                stop: stop.clone(),
                fresh: fresh_tools.clone(),
                taken,
            }));
        }
    }
    // Talk mode: this session joins the folder's room and gets the two
    // message tools. Without a talk option nothing here runs: no folder is
    // looked at, no thread starts.
    let talk = o.talk.then(|| {
        let role = o.talk_role.as_deref().unwrap_or("");
        let member = rak::talk::join(&ctx.cwd, o.talk_name.as_deref(), &model_name, role, o.continue_last)
            .unwrap_or_else(|why| usage_error(&format!("--talk: {why}")));
        config.system_prompt.push_str(&rak::talk::prompt_block(&member, o.talk_limit));
        tools.extend(rak::talk::tools(member.clone(), stop.clone(), o.talk_limit, o.continue_last));
        member
    });
    // The built-in tools, as the welcome panel lists them: only those a
    // --tools list keeps.
    let core_tool_names: Vec<String> = tools.iter().map(|t| t.name().to_string()).filter(|name| allowed(name)).collect();

    // Tools from MCP servers join the built-in ones.
    let (listed, mut mcp_problems) = if o.no_mcp { (Vec::new(), Vec::new()) } else { mcp::load(&mcp_files(&ctx.cwd, trusted)) };
    let servers: Vec<mcp::ServerConfig> = listed.into_iter().map(|(server, _)| server).collect();
    // A chat shows its prompt first and connects behind it: a server started
    // with npx takes most of a second. With a --tools list the servers'
    // tool names are needed now, to say which names match nothing.
    let behind = chat && o.tools.is_none() && !servers.is_empty();
    let (mut connected, mcp_pending) = if behind {
        (mcp::Connected::default(), Some(mcp::start(&servers, &ctx.cwd, o.read_only, &stop)))
    } else {
        (mcp::connect_all(&servers, &ctx.cwd, o.read_only, &stop), None)
    };
    if chat {
        // The certificates, read while the person types their first request.
        rak::http::warm_up();
    }
    if chat {
        connected.problems = connected.problems.iter().map(|p| chat_words(p)).collect();
    }
    mcp_problems.append(&mut connected.problems);
    let mcp_sign_in = std::mem::take(&mut connected.sign_in);
    let mcp_auth_seen = if mcp_sign_in.is_empty() { None } else { auth_changed_at() };
    // Settings set twice in a .env file: shown with the MCP warnings.
    mcp_problems.extend(super::settings::key_notes());
    mcp_problems.extend(trust_note);
    mcp_problems.append(&mut own_tool_problems);
    let mcp_summary = connected.summary();
    let mut deferred = connected.to_defer();
    tools.append(&mut connected.tools);
    // Checking interactive programs in a real terminal: a group, so its
    // definition is sent only when the model loads it.
    let terminal = cfg!(unix) && o.terminal_check && !o.read_only && !o.check_only && allowed("run_terminal");
    ctx.terminal_check.store(terminal, std::sync::atomic::Ordering::SeqCst);
    if terminal {
        tools.push(Box::new(rak::tools::terminal::RunTerminal::new(ctx.clone())));
        deferred.push(rak::agent::ToolGroup {
            id: rak::tools::terminal::GROUP_ID.to_string(),
            description: rak::tools::terminal::GROUP_DESCRIPTION.to_string(),
            tools: vec!["run_terminal".to_string()],
        });
        config.system_prompt.push_str(rak::tools::terminal::TERMINAL_LINE);
    }
    if let Some(list) = &o.tools {
        // A name that matches nothing is said, not silently ignored.
        let mut known: Vec<String> = tools.iter().map(|t| t.name().to_string()).collect();
        known.push(rak::routines::RUN.to_string());
        // The skill tools were left out above when the list doesn't name them.
        for name in ["use_skill", "save_skill"] {
            if !o.no_skills && !known.iter().any(|k| k == name) {
                known.push(name.to_string());
            }
        }
        for name in list.iter().filter(|n| !known.contains(n)) {
            mcp_problems.push(format!("--tools: there is no tool named {name}. The tools are: {}.", known.join(", ")));
        }
        // The message tools stay: --talk asked for them by name.
        tools.retain(|t| allowed(t.name()) || (o.talk && [rak::talk::SEND, rak::talk::WAIT].contains(&t.name())));
        for group in deferred.iter_mut() {
            group.tools.retain(|name| allowed(name));
        }
        deferred.retain(|group| !group.tools.is_empty());
        config.system_prompt.push_str(&tools_note(&tools.iter().map(|t| t.name()).collect::<Vec<_>>()));
    }

    // rak's own rarely used tools wait in groups, like an MCP server's
    // (src/tool_groups.rs). An explicit --tools list means those tools, so
    // it sends them all from the start.
    {
        let present: Vec<&str> = tools.iter().map(|t| t.name()).collect();
        let taken: Vec<&str> = deferred.iter().map(|g| g.id.as_str()).collect();
        let own = own_groups_for(o.tools.as_deref(), &present, &taken);
        deferred.extend(own);
    }

    let learns = tools.iter().any(|t| t.name() == "save_skill");
    let mut agent = Agent::new(provider, tools, config);
    agent.defer(deferred);
    // Counted from here: start-up before this takes milliseconds.
    agent.sees_images = main_sees;
    agent.vision = vision.clone();
    agent.time_limit = o.time_limit.map(|secs| (std::time::Instant::now(), std::time::Duration::from_secs(secs)));
    // --review: a one-off run is checked once against the request before it
    // finishes. Opt-in: on alpha.19 it cost more and fixed nothing measured.
    agent.review = o.review && !chat && !o.read_only;
    if !o.read_only {
        agent.gate = rak::notes::Gate::from_instructions(&project_notes.instructions);
    }
    if !o.read_only && allowed(rak::routines::RUN) {
        let project_routines = trusted.then(|| routine_folders.0.clone());
        agent.enable_routines(project_routines.into_iter().chain(routine_folders.1.clone()).collect());
    }
    agent.stop = stop.clone();
    if learns {
        agent.refusal_note.push_str(rak::skills::save::AFTER_REFUSAL);
    }
    let goal = super::goal_command::Shared::default();
    let (goal_check, goal_shell, goal_ui, goal_stop) = (goal.clone(), super::goal_command::shell(&ctx), ui.clone(), stop.clone());
    let no_fence = o.no_fence || o.any_path;
    let open_steps = todo.clone();
    // A builder in talk mode that worked on the project but sent nothing is sent back
    // once to send its work for review.
    let mut review_check = talk.clone().and_then(rak::talk::ReviewCheck::new);
    agent.finish_check = Some(Box::new(move |acted| {
        if let Some(note) = goal_check.planning() {
            return note;
        }
        if goal_check.waiting() {
            return None;
        }
        let fenced = super::approval::fence_on(no_fence, super::settings::own_key("RAK_FENCE").as_deref());
        goal_check
            .check(&goal_shell, fenced, &goal_ui, &goal_stop)
            .or_else(|| open_steps.open_note())
            .or_else(|| review_check.as_mut().and_then(|check| check.note(acted)))
    }));
    let (marks, goal_text) = (todo.clone(), goal.clone());
    agent.reply_text = Some(Box::new(move |text: &str| {
        goal_text.read_reply(text);
        let marked = marks.mark_from_text(text);
        (marked.ticked, marked.note)
    }));
    // In a chat, past the usual limit while the plan moves; a limit the
    // person gave stays what they said.
    if chat && o.max_turns.is_none() && !o.talk {
        let (steps, progress_goal, running_goal) = (todo.clone(), goal.clone(), goal.clone());
        agent.plan_progress = Some(Box::new(move || progress_goal.progress(&steps)));
        agent.goal_running = Some(Box::new(move || running_goal.stage()));
    }
    let (now, goal_now) = (todo.clone(), goal.clone());
    agent.task_list_now = Some(Box::new(move || match (goal_now.kept(), now.current()) {
        (Some(goal), Some(steps)) => Some(format!("{goal}\n\n{steps}")),
        (goal, steps) => goal.or(steps),
    }));

    agent.stream = live;

    // Approvals: -y (or /yes) runs everything; otherwise ask at the terminal,
    // and with no terminal to ask, stop rather than let the model look for
    // another way.
    let server_of = Rc::new(RefCell::new(std::mem::take(&mut connected.server_of)));
    let granted: Rc<RefCell<approval::Granted>> = Default::default();
    let remote: Rc<RefCell<Option<std::sync::Arc<super::remote::Link>>>> = Default::default();
    let asking = approval::Prompter {
        ui: ui.clone(),
        auto: auto.clone(),
        stop: stop.clone(),
        server_of: server_of.clone(),
        granted: granted.clone(),
        interactive,
        color: err_color,
        remote: remote.clone(),
        no_fence,
        goal: goal.mode.clone(),
    };
    // Writing helpers get a clone: the same auto mode (-y, /yes) and the
    // same "always" answers (a, s, A), so in auto mode they are not asked either.
    *helper_approve.borrow_mut() = Some(Box::new(approval::prompter(asking.clone())));
    agent.on_approval(approval::prompter(asking));

    // What the agent does is shown on the phone too, while one follows.
    let named = o.clone();
    let mut report = output::reporter(log.clone(), ui.clone(), move |why: &str| name_address(why, &named));
    let mirror = remote.clone();
    agent.on_event(move |event: &rak::agent::Event<'_>| {
        report(event);
        if let rak::agent::Event::ToolStarted { name, args } = event {
            if let Some(link) = mirror.borrow().as_ref().filter(|link| link.live()) {
                link.step(&output::describe(name, args));
            }
        }
    });

    log.write(json!({ "event": "start", "version": VERSION, "model": model_name, "base_url": backend.base_url, "provider": backend.provider.as_deref().unwrap_or("custom"), "cwd": ctx.cwd,
        "effort": o.effort, "auto_approve": o.yes, "read_only": o.read_only, "tools": agent.tool_names() }));

    let window_note = small_window_note(window, window_source, &model_name);
    let mut session = Session {
        agent,
        o,
        log,
        ui,
        auto,
        stop,
        cwd: ctx.cwd.clone(),
        model: model_name,
        backend,
        window,
        window_source,
        instruction_files,
        has_notes,
        memory_notes,
        profile_block,
        skill_folder: skill_folders.last().cloned().unwrap_or_default(),
        skills,
        skills_off,
        skills_off_file,
        requests: 0,
        core_tools: core_tool_names,
        mcp_servers: connected.servers,
        mcp_summary,
        mcp_problems,
        window_note,
        server_of,
        continued_note: None,
        undo_note: None,
        // A reviewer's first request is ready in its chat: Enter sends it.
        run_line: None,
        next_line: talk.as_ref().and_then(|m| rak::talk::job(&m.me.role)).and_then(|j| j.first).map(str::to_string),
        granted,
        mcp_pending,
        mcp_sign_in,
        mcp_auth_seen,
        fresh_tools,
        tool_folders,
        talk,
        remote,
        sessions_dir: config_dir().map(|d| d.join("sessions")),
        project_key: rak::sessions::project_key(&ctx.cwd),
        chat_id: rak::sessions::new_id(),
        todo,
        goal,
        suggestion: Default::default(),
        jobs: helper_jobs,
        background_paused,
        extra: None,
        helper_model,
        helper_fixed,
        helper_place,
        helper_effort,
        helper_usage,
        brainstormed,
        brainstorm,
        helper_calls,
        helper_calls_total: 0,
        last_answer: String::new(),
        chain: Rc::new(RefCell::new(chain::State::default())),
        asker,
        vision,
        main_sees,
        ctx: ctx.clone(),
    };

    if session.o.continue_last {
        let last = session.sessions_dir.as_ref().and_then(|dir| rak::sessions::list(dir, &session.project_key).into_iter().next());
        let note = match last {
            Some(saved) => match session.resume(&saved.path) {
                Ok(_) => match session.continued_note.clone() {
                    Some(still) => format!("(continuing this folder's last chat: {})\n{still}", saved.title),
                    None => format!("(continuing this folder's last chat: {})", saved.title),
                },
                Err(why) => format!("(could not continue the last chat: {why})"),
            },
            None => "(no earlier chat in this folder — starting fresh)".to_string(),
        };
        session.ui.borrow_mut().progress(Some(Style::Dim), &note);
    }

    if chat {
        chat::run(&mut session, &mut editor);
        return 0;
    }

    // A workflow: its steps, one request each, in this session.
    if let Some(plan) = session.o.workflow.take() {
        return super::workflow_command::execute(&mut session, &plan);
    }

    // One request: from the arguments, or from a pipe.
    let piped = (!stdin_tty && session.o.task.is_none()).then(|| {
        let mut text = String::new();
        let _ = std::io::Read::read_to_string(&mut std::io::stdin(), &mut text);
        text.trim().to_string()
    });
    let Some(task) = session.o.task.clone().or(piped).filter(|t| !t.is_empty()) else {
        // usage_error exits without running destructors: stop the MCP
        // servers' programs first, or one that ignores its closed input
        // outlives rak.
        drop(session);
        usage_error("nothing to do: give a request, or pipe one in");
    };
    {
        let mut ui = session.ui.borrow_mut();
        if let Some(summary) = &session.mcp_summary {
            ui.progress(Some(Style::Dim), summary);
        }
        if let Some(member) = &session.talk {
            ui.progress(Some(Style::Dim), &super::talk_command::room_line(member));
        }
        for problem in session.mcp_problems.iter().chain(&session.window_note) {
            ui.progress(Some(Style::Yellow), problem);
        }
        if let Some(warning) = broad_folder_warning(&session.cwd, &super::settings::home(), false) {
            ui.progress(Some(Style::Yellow), &warning);
        }
    }
    exit_code(&run_one(&mut session, &task))
    // Dropping the session stops the MCP servers' programs.
}

/// Pure — unit-tested. A warning when rak was started in a folder far wider
/// than a project — the home folder or the top of the disk — where its tools
/// can reach everything the person owns.
pub fn broad_folder_warning(cwd: &Path, home: &str, chat: bool) -> Option<String> {
    let same = |a: &Path, b: &Path| a == b || matches!((std::fs::canonicalize(a), std::fs::canonicalize(b)), (Ok(x), Ok(y)) if x == y);
    let what = if !home.is_empty() && same(cwd, Path::new(home)) {
        "your home folder"
    } else if cwd.parent().is_none() {
        "the top of the disk"
    } else {
        return None;
    };
    let instead = if chat {
        "For a project, quit (Ctrl-D) and start rak inside that project's folder."
    } else {
        "For a project, run rak inside that project's folder, or name it with -C."
    };
    Some(format!("⚠ rak started in {what}: its tools can reach every file in it. {instead}"))
}

/// After a request that changed something in a project with notes: one small
/// call writes the journal line and names roadmap edits (Naseem's after-run
/// update), and where.md lines when the request searched. A request that
/// changed nothing but searched gets a smaller call for where.md alone. Never
/// in read-only mode, unattended, or with --no-notes.
fn update_notes(s: &mut Session, task: &str, answer: &str, outcome: &Outcome) {
    let unattended = s.o.yes && !s.ui.borrow().chat;
    if s.o.no_notes || s.o.read_only || unattended || matches!(outcome, Outcome::Stopped) {
        return;
    }
    // Read now: the request may have just written the notes.
    let snapshot = rak::notes::read(&s.cwd);
    if !snapshot.exists() {
        return;
    }
    let looked = looked_calls(&s.agent.messages, task);
    let ended = match outcome {
        Outcome::Done => answer.to_string(),
        other => format!("(the request stopped early: {}) {answer}", outcome_name(other)),
    };
    if !s.agent.acted() {
        if looked.len() >= rak::notes::LOOK_MIN && matches!(outcome, Outcome::Done) {
            update_where(s, &snapshot, task, &ended, &looked);
        }
        return;
    }
    let now = rak::notes::now_local();
    let prompt = rak::notes::update_prompt(&snapshot, task, &ended, s.agent.changed_files(), &now, &looked);
    let Some(update) = s.agent.aside(&prompt).as_deref().and_then(rak::notes::parse_update) else {
        s.ui.borrow_mut().progress(Some(Style::Dim), "  notes: no update written (the reply could not be used)");
        return;
    };
    match rak::notes::apply(&update, &s.cwd, &now[..10]) {
        Ok(applied) => {
            s.log.write(json!({ "event": "notes", "journal": update.journal_line, "edits": update.edits.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>(), "moved": applied.moved, "added": applied.added, "where": update.where_edits.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>() }));
            s.ui.borrow_mut().progress(Some(Style::Dim), &format!("  {}", rak::notes::summary(&update, applied)));
        }
        Err(e) => s.ui.borrow_mut().progress(Some(Style::Yellow), &format!("  notes: could not write rak/: {e}")),
    }
}

/// where.md alone, after a request that only looked.
fn update_where(s: &mut Session, snapshot: &rak::notes::Snapshot, task: &str, ended: &str, looked: &[String]) {
    let prompt = rak::notes::where_prompt(snapshot, task, ended, looked);
    let Some(reply) = s.agent.aside(&prompt) else { return };
    let edits = rak::notes::parse_where(&reply);
    match rak::notes::write_where(&edits, &s.cwd) {
        Ok((0, 0)) => {}
        Ok((added, dropped)) => {
            s.log.write(json!({ "event": "notes", "where": edits.iter().map(|e| format!("{e:?}")).collect::<Vec<_>>() }));
            s.ui.borrow_mut().progress(Some(Style::Dim), &format!("  notes updated: {}", rak::notes::where_summary(added, dropped)));
        }
        Err(e) => s.ui.borrow_mut().progress(Some(Style::Yellow), &format!("  notes: could not write rak/: {e}")),
    }
}

/// Pure — unit-tested. The reads and searches of the latest request: the
/// calls after the last message that holds the request.
pub fn looked_calls(messages: &[serde_json::Value], task: &str) -> Vec<String> {
    let start_of: String = task.chars().take(60).collect();
    let start = messages
        .iter()
        .rposition(|m| m["role"] == "user" && m["content"].as_str().is_some_and(|c| c.contains(start_of.trim())))
        .unwrap_or(0);
    messages[start..]
        .iter()
        .filter_map(|m| m["tool_calls"].as_array())
        .flatten()
        .filter_map(|call| {
            let name = call["function"]["name"].as_str()?;
            let target = rak::compact::call_target(call["function"]["arguments"].as_str().unwrap_or("{}"));
            rak::notes::looking_call(name, &target)
        })
        .collect()
}

/// delegate's side on the chat's thread: makes each helper on the chat's
/// current model, shows its steps indented, and asks the fallback questions
/// for it (each helper has its own place in the chain).
/// Pure — unit-tested. Whether a `--tools` list keeps this tool: no list
/// keeps every tool, and an empty one (`--tools none`) keeps none.
pub fn tool_allowed(list: Option<&[String]>, name: &str) -> bool {
    list.is_none_or(|list| list.iter().any(|n| n == name))
}

/// Background helpers need a chat at a terminal (results
/// come back at its prompt), the setting on, and a helper model that serves
/// more than one request at once.
pub fn offers_background(chat_on_terminal: bool, setting_on: bool, limit: usize) -> bool {
    chat_on_terminal && setting_on && limit > 1
}

/// Pure — unit-tested. The model's text with what rak adds to this request.
fn with_extra(text: String, extra: Option<&str>) -> String {
    match extra {
        Some(extra) => format!("{text}\n\n{extra}"),
        None => text,
    }
}

type Read<T> = Result<(String, Vec<T>), String>;

/// Pure — unit-tested. Reads the images in the person's text only, then adds
/// rak's extra text, so paths in it are never attached. When the read fails
/// the extra comes back, to be sent with the next request.
fn read_then_extra<T>(told: &str, extra: Option<String>, attach: impl FnOnce(&str) -> Read<T>) -> (Read<T>, Option<String>) {
    match attach(told) {
        Ok((text, images)) => (Ok((with_extra(text, extra.as_deref()), images)), None),
        Err(why) => (Err(why), extra),
    }
}

/// How a writing helper's tool is approved: set once the session's question is.
type HelperApprove = Rc<RefCell<Option<Box<dyn FnMut(&str, &serde_json::Value) -> rak::agent::Approval>>>>;

struct Helpers {
    approve: HelperApprove,
    current: Rc<RefCell<(Backend, String, usize)>>,
    effort: Rc<RefCell<(Option<String>, bool)>>,
    o: Options,
    stop: Stop,
    ui: Rc<RefCell<Ui>>,
    ctx: std::sync::Arc<Ctx>,
    asker: chain::Asker,
    notes: Option<String>,
    tavily: Option<String>,
    chains: RefCell<Vec<chain::State>>,
    /// A chat at a terminal: background helpers' results can come back at its prompt.
    on_terminal: bool,
    /// RAK_BACKGROUND_HELPERS.
    background_setting: bool,
    /// Shared with `Session::background_paused`.
    paused: Rc<Cell<bool>>,
    /// Shared with `Session::helper_place`.
    place: Rc<Cell<HelperPlace>>,
}

impl rak::delegate::Host for Helpers {
    fn make(&self, writes: Option<&[String]>, stop: Option<&Stop>) -> rak::delegate::Helper {
        let stop = stop.unwrap_or(&self.stop).clone();
        let (backend, model, window) = self.current.borrow().clone();
        // A writing helper: its own context whose edits reach only its lane,
        // and a shell sandboxed to the same lane. Without the sandbox (not
        // macOS, or nested) it still edits its lane but runs no commands.
        let lane = writes.filter(|_| !self.o.read_only && !self.o.check_only).map(|w| self.ctx.limited_to(w));
        let mut tools = rak::tools::reading_tools(lane.as_ref().unwrap_or(&self.ctx));
        if let Some(ctx) = &lane {
            tools.push(Box::new(rak::tools::fs::WriteFile(ctx.clone())));
            tools.push(Box::new(rak::tools::fs::EditFile(ctx.clone())));
            tools.push(Box::new(rak::tools::patch::ApplyPatch(ctx.clone())));
            if let Some(shell) = rak::tools::shell::RunShell::for_lane(ctx.clone()) {
                tools.push(Box::new(shell));
            }
        }
        if let Some(tavily) = &self.tavily {
            tools.push(Box::new(WebSearch::new(tavily.clone())));
        }
        // A --tools list holds for a helper too: a tool left out of the run
        // is not reachable through delegate.
        tools.retain(|t| tool_allowed(self.o.tools.as_deref(), t.name()));
        let mut system_prompt = system_prompt(&self.ctx.cwd, lane.is_none(), self.notes.as_deref());
        match (&lane, writes) {
            (Some(_), Some(paths)) => {
                system_prompt.push_str(rak::delegate::WRITER_NOTE);
                system_prompt.push_str(&format!("\nYour assigned paths: {}.", paths.join(", ")));
            }
            _ => system_prompt.push_str(rak::delegate::HELPER_NOTE),
        }
        rak::delegate::Helper {
            model: {
                let o = helper_make_options(&self.o, self.effort.borrow().clone(), self.place.get().own_model);
                make_provider(&o, &backend, &model, &stop)
            },
            tools,
            config: Config { system_prompt, max_turns: 25, context_window: window },
            stop,
            falls_back: !fallback_chain(&backend).is_empty(),
            input_budget: (self.o.helper_budget > 0).then_some(self.o.helper_budget),
        }
    }
    fn offers_background(&self) -> bool {
        offers_background(self.on_terminal, self.background_setting, self.limit())
    }
    fn background_paused(&self) -> bool {
        self.paused.get()
    }
    fn background_limit(&self) -> usize {
        rak::delegate::background_limit(self.limit(), self.place.get().shares_chat_server)
    }
    fn limit(&self) -> usize {
        // The end-to-end check's fake server is on 127.0.0.1, where the limit is 1.
        #[cfg(debug_assertions)]
        if let Some(n) = std::env::var("RAK_TEST_HELPER_LIMIT").ok().and_then(|v| v.parse().ok()) {
            return n;
        }
        let current = self.current.borrow();
        rak::delegate::limit_for(&current.0.base_url, &current.1)
    }
    fn begin(&self, count: usize) {
        let (backend, model, _) = self.current.borrow().clone();
        let fresh =
            || chain::State { links: fallback_chain(&backend), current_label: chain::label(&backend, &model), ..Default::default() };
        *self.chains.borrow_mut() = (0..count).map(|_| fresh()).collect();
    }
    fn show(&self, helper: Option<usize>, step: rak::delegate::Step) {
        let tag = helper.map(|n| format!("[{n}] ")).unwrap_or_default();
        match step {
            rak::delegate::Step::Tool { name, args } => {
                self.ui.borrow_mut().progress(Some(Style::Dim), &format!("    ↳ {tag}{}", output::describe(name, args)));
            }
            rak::delegate::Step::Summary(line) => {
                let style = if line.starts_with("done") { Style::Green } else { Style::Yellow };
                let mark = if helper.is_some() { format!("    ✓ {tag}") } else { "    ✓ helper: ".into() };
                let mark = if line.starts_with("done") { mark } else { mark.replacen('✓', "✗", 1) };
                self.ui.borrow_mut().progress(Some(style), &output::fit(&format!("{mark}{line}")));
            }
            rak::delegate::Step::FellBack { to, why, failure } => {
                let mut ui = self.ui.borrow_mut();
                let asked = std::mem::take(&mut ui.asked);
                let lines = output::fallback_note(to, why, failure, asked, &|why| name_address(why, &self.o));
                for (i, (line, may_cut)) in lines.iter().enumerate() {
                    let (style, mark) = if i == 0 { (Style::Yellow, format!("    ↪ {tag}")) } else { (Style::Dim, "      ".to_string()) };
                    let line = format!("{mark}{line}");
                    ui.progress(Some(style), &if *may_cut { output::fit(&line) } else { line });
                }
            }
        }
    }
    fn resolve(&self, path: &str) -> std::path::PathBuf {
        rak::tools::real_path(&self.ctx.resolve(path))
    }
    fn approve(&self, _helper: Option<usize>, name: &str, args: &serde_json::Value) -> rak::agent::Approval {
        // Not set up (it always is before a request runs): refuse.
        match self.approve.borrow_mut().as_mut() {
            Some(ask) => ask(name, args),
            None => rak::agent::Approval::No,
        }
    }
    fn fall_back(&self, index: usize, why: &str, failure: rak::fallback::Failure) -> rak::delegate::Offer {
        let mut chains = self.chains.borrow_mut();
        match chains.get_mut(index) {
            Some(state) => chain::offer(&self.asker, state, why, failure),
            None => rak::delegate::Offer::NoneLeft,
        }
    }
}

/// Runs one request and prints what came of it.
/// The providers to fall back to from this backend (see chain.rs).
pub fn fallback_chain(from: &Backend) -> Vec<chain::Link> {
    let order = super::settings::key_order();
    let is_set = |name: &str| match name {
        providers::CHATGPT_SIGN_IN => rak::chatgpt::auth::status().is_some(),
        _ => key(name).is_some(),
    };
    chain::chain(providers::all(), from.provider.as_deref(), &order, &is_set, &|p| last_model(p))
}

/// Before a request: back on the chosen provider if the last request fell
/// back for a passing reason, and the chain built afresh from it.
fn prepare_fallback(s: &mut Session) {
    let state = s.chain.clone();
    let mut st = state.borrow_mut();
    if st.current.take().is_some() {
        let model = make_provider(&s.o, &s.backend, &s.model, &s.stop);
        if s.o.context.is_none() {
            // Arms the re-check after the first call (see `running_window`); the answer isn't needed.
            let _ = model.window_and_source();
        }
        s.agent.set_model(model);
        s.agent.set_context_window(s.window);
        s.ui.borrow_mut().progress(Some(Style::Dim), &format!("(back on {})", chain::label(&s.backend, &s.model)));
    }
    st.links = fallback_chain(&s.backend);
    st.next = 0;
    st.for_good = false;
    st.current_label = chain::label(&s.backend, &s.model);
    let mut asker = s.asker.clone();
    asker.o = s.o.clone();
    s.agent.fallback = (!st.links.is_empty()).then(|| chain::hook(asker, state.clone()));
}

/// After a request: a fallback made because the chosen provider can't work
/// (a bad key, a missing model) becomes the chat's provider and model.
fn settle_fallback(s: &mut Session) {
    let state = s.chain.clone();
    let mut st = state.borrow_mut();
    if !st.for_good {
        return;
    }
    let Some((o, backend, model, window, window_source)) = st.current.take() else { return };
    let chosen = chain::label(&s.backend, &s.model);
    let before = (s.o.clone(), s.backend.clone());
    (s.o, s.backend, s.model, s.window) = (o, backend, model, window);
    s.window_source = window_source;
    sync_helper_model(s);
    st.for_good = false;
    let mut ui = s.ui.borrow_mut();
    let fix = chain::config_fix(&chosen, &st.why, ui.chat);
    let note = if ui.chat { format!("Staying with {} for this chat. {fix}", st.current_label) } else { fix };
    ui.progress(Some(Style::Yellow), &note);
    // A model the server doesn't have: offer its list now, rather than only say where it is.
    let offer = ui.chat && chain::missing_model(&st.why);
    drop(ui);
    drop(st);
    if offer {
        super::chat::offer_models(s, before.0, before.1);
    }
}

/// After a request on the chat's own model: a window the agent learned
/// (Ollama's running size, a cut prompt) is the chat's from now on, so going
/// back on this model after a fallback, and helpers, plan with it.
fn keep_learned_window(s: &mut Session) {
    let on_fallback = s.chain.borrow().current.is_some();
    let learned = learned_window(on_fallback, (s.agent.context_window(), s.agent.window_source), (s.window, s.window_source));
    if let Some((window, source)) = learned {
        (s.window, s.window_source) = (window, source);
        sync_helper_model(s);
    }
}

/// Pure — unit-tested. The chat's window and its source after a request,
/// when the agent's (`agent`) differs from the chat's (`chat`) on the chat's
/// own model; None to leave them.
pub fn learned_window(
    on_fallback: bool,
    agent: (usize, Option<&'static str>),
    chat: (usize, &'static str),
) -> Option<(usize, &'static str)> {
    if on_fallback || agent.0 == chat.0 {
        return None;
    }
    Some((agent.0, agent.1.unwrap_or(chat.1)))
}

/// The images a request names (pasted with Ctrl+V, or dragged in as paths),
/// made ready for the model: the request's text with each as `[image N]`, and
/// the images for a model that sees them; for one that can't, the vision
/// model's description is in the text instead. With no model that can see
/// them, the hint is shown and the request goes as typed. An error when the
/// vision model failed.
fn attach_images(s: &mut Session, task: &str) -> Result<(String, Vec<rak::tools::Image>), String> {
    let cwd = s.cwd.clone();
    let resolve = |p: &str| if Path::new(p).is_absolute() { PathBuf::from(p) } else { cwd.join(p) };
    let home = super::settings::home();
    // Paths in the text count when someone is at a terminal (dragged in);
    // unattended, only an explicit [image: PATH].
    let bare = s.ui.borrow().chat || s.asker.interactive;
    let (text, paths) = rak::vision::attachments(task, &home, bare, &|p| resolve(p).is_file());
    if paths.is_empty() {
        return Ok((task.to_string(), Vec::new()));
    }
    let mut images = Vec::new();
    for (i, path) in paths.iter().enumerate() {
        match rak::tools::image::load(&resolve(path), path) {
            Ok((image, _)) => images.push(image),
            Err(why) => s.ui.borrow_mut().progress(Some(Style::Yellow), &format!("  [image {}] left out: {why}", i + 1)),
        }
    }
    if images.is_empty() {
        return Ok((text, Vec::new()));
    }
    s.log.write(json!({ "event": "images", "count": images.len() }));
    match rak::vision::route(s.main_sees, s.vision.is_some()) {
        rak::vision::Route::Direct => Ok((text, images)),
        rak::vision::Route::Hint => {
            s.ui.borrow_mut().progress(Some(Style::Yellow), rak::vision::HINT);
            Ok((task.to_string(), Vec::new()))
        }
        rak::vision::Route::Describe => {
            let vision = s.vision.clone().expect("Describe is chosen only with a vision model");
            let mut vision = vision.lock().map_err(|_| "the vision model is not available".to_string())?;
            let what = if images.len() == 1 { "the image".to_string() } else { format!("{} images", images.len()) };
            s.ui.borrow_mut().progress(Some(Style::Dim), &format!("  looking at {what} with {}", vision.name));
            let description = vision.describe(&images, &text).map_err(|why| format!("The vision model could not look at {what}: {why}"))?;
            Ok((rak::vision::described_task(&text, images.len(), &vision.name, &description), Vec::new()))
        }
    }
}

/// Brings in the MCP servers a chat started connecting behind its prompt:
/// waits for them, adds their tools, and says what joined. Nothing when
/// there are none pending. Called before a request and by /tools and /mcp.
pub fn finish_mcp(s: &mut Session) {
    let Some(pending) = s.mcp_pending.take() else { return };
    if !pending.ready() {
        s.ui.borrow_mut().progress(Some(Style::Dim), &format!("waiting for MCP: {}…", pending.names().join(", ")));
    }
    let mut connected = pending.finish();
    connected.problems = connected.problems.iter().map(|p| chat_words(p)).collect();
    if !connected.sign_in.is_empty() {
        if s.mcp_sign_in.is_empty() {
            s.mcp_auth_seen = auth_changed_at();
        }
        s.mcp_sign_in.append(&mut connected.sign_in);
    }
    let summary = connected.summary();
    s.agent.defer_more(connected.to_defer());
    s.agent.add_tools(std::mem::take(&mut connected.tools));
    s.server_of.borrow_mut().extend(std::mem::take(&mut connected.server_of));
    s.mcp_servers.append(&mut connected.servers);
    let mut ui = s.ui.borrow_mut();
    if let Some(summary) = &summary {
        ui.progress(Some(Style::Dim), summary);
    }
    for problem in &connected.problems {
        ui.progress(Some(Style::Yellow), problem);
    }
    drop(ui);
    // A server that joins later (after a sign-in) adds to what is shown.
    s.mcp_summary = match (s.mcp_summary.take(), summary) {
        (Some(before), Some(now)) => Some(format!("{before}; {now}")),
        (before, now) => now.or(before),
    };
    s.mcp_problems.append(&mut connected.problems);
    s.log.write(json!({ "event": "mcp", "servers": s.mcp_servers.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), "tools": s.agent.tool_names() }));
}

/// Tools saved with save_tool during the request that just ended become
/// callable: the model sees them from the next request on.
fn join_fresh_tools(s: &mut Session) {
    let saved: Vec<rak::tools::user::Spec> = std::mem::take(&mut *s.fresh_tools.lock().unwrap());
    for spec in saved {
        let name = spec.name.clone();
        let asks = if spec.safe { "runs without asking" } else { "asks before each run" };
        s.agent.replace_tool(Box::new(rak::tools::user::UserTool { spec, cwd: s.cwd.clone(), key_of: key, stop: s.stop.clone() }));
        if !s.core_tools.contains(&name) {
            s.core_tools.push(name.clone());
        }
        s.ui.borrow_mut().progress(Some(Style::Dim), &format!("Your tool {name} is ready: it {asks}. /tools remove {name} deletes it."));
    }
}

/// `/tools remove NAME`: deletes one of the user's own tools, here and on disk.
pub fn remove_own_tool(s: &mut Session, name: &str) -> Result<PathBuf, String> {
    let folders: Vec<PathBuf> = std::iter::once(s.tool_folders.0.clone()).chain(s.tool_folders.1.clone()).collect();
    let mut last = format!("no tool of your own is named {name} (/tools lists them)");
    for folder in folders {
        match rak::tools::user::remove(&folder, name) {
            Ok(file) => {
                s.agent.remove_tool(name);
                s.core_tools.retain(|have| have != name);
                return Ok(file);
            }
            Err(why) if folder.is_dir() && !why.starts_with("no tool named") => last = why,
            Err(_) => {}
        }
    }
    Err(last)
}

/// `/mcp add [SOURCE]`: the same conversation as `rak mcp add`, and the
/// server's tools join this chat at once.
pub fn add_mcp_in_chat(s: &mut Session, source: &str, color: bool) {
    use super::mcp_command::{names_in, save};
    // Servers still connecting come in first, so "you already have" is right.
    finish_mcp(s);
    let files = mcp::config_files(&s.cwd, config_dir().as_deref());
    let Some(user_file) = files.get(1).cloned() else {
        println!("{}", paint(color, Style::Yellow, "No home folder to keep mcp.json in."));
        return;
    };
    let request = super::mcp_add::Request {
        source: source.trim().to_string(),
        project: false,
        yes: false,
        can_ask: true,
        windows: cfg!(windows),
        have: names_in(&files),
    };
    let saved = match super::mcp_add::choose_at_terminal(&request, color).and_then(|chosen| save(chosen, &files[0], &user_file, &s.cwd)) {
        Ok(saved) => saved,
        Err(why) => {
            println!("{}", paint(color, Style::Yellow, &why));
            return;
        }
    };
    if saved.is_empty() {
        return;
    }
    let later = if s.o.no_mcp {
        Some("This chat was started with --no-mcp")
    } else if s.o.tools.is_some() {
        Some("This chat has a --tools list")
    } else {
        None
    };
    if let Some(why) = later {
        println!("{}", paint(color, Style::Dim, &format!("{why}: the server is used from the next chat.")));
        return;
    }
    // One that replaces a server this chat is using waits for the next chat.
    let (fresh, replaced): (Vec<_>, Vec<_>) =
        saved.into_iter().partition(|server| !s.mcp_servers.iter().any(|(name, _)| name == &server.name));
    for server in &replaced {
        let note = format!("{} is connected in this chat as it was: the new one is used from the next chat.", server.name);
        println!("{}", paint(color, Style::Dim, &note));
    }
    if !fresh.is_empty() {
        s.stop.clear();
        s.mcp_pending = Some(mcp::start(&fresh, &s.cwd, s.o.read_only, &s.stop));
        finish_mcp(s);
        // One that wants a sign-in gets it at once, in the browser.
        let wanting: Vec<String> =
            s.mcp_sign_in.iter().filter(|w| fresh.iter().any(|f| f.name == w.name)).map(|w| w.name.clone()).collect();
        for name in wanting {
            println!("{name} needs you to sign in.");
            login_mcp_in_chat(s, &name, color);
        }
    }
}

/// Pure — unit-tested. A connection problem as a chat says it: a sign-in is
/// given there with /mcp login.
pub fn chat_words(problem: &str) -> String {
    problem.replace("run `rak mcp login ", "type `/mcp login ")
}

/// When the sign-ins file last changed; None when there is none.
fn auth_changed_at() -> Option<std::time::SystemTime> {
    std::fs::metadata(mcp::oauth::file()?).and_then(|m| m.modified()).ok()
}

/// Servers that wanted a sign-in are tried again once the sign-ins file has
/// changed: their tools join this chat. Costs nothing when none is waiting.
pub fn join_signed_in(s: &mut Session) {
    if s.mcp_sign_in.is_empty() || s.mcp_pending.is_some() {
        return;
    }
    let now = auth_changed_at();
    if now == s.mcp_auth_seen {
        return;
    }
    s.mcp_auth_seen = now;
    let waiting = std::mem::take(&mut s.mcp_sign_in);
    s.mcp_problems.retain(|p| !waiting.iter().any(|w| p.starts_with(&format!("{}: ", w.name))));
    s.stop.clear();
    s.mcp_pending = Some(mcp::start(&waiting, &s.cwd, s.o.read_only, &s.stop));
    finish_mcp(s);
}

/// `/mcp login NAME`: signs in to the server in the browser, and its tools
/// join this chat.
pub fn login_mcp_in_chat(s: &mut Session, name: &str, color: bool) {
    finish_mcp(s);
    let dim = |text: &str| paint(color, Style::Dim, text);
    let name = name.trim();
    if name.is_empty() {
        let waiting: Vec<&str> = s.mcp_sign_in.iter().map(|w| w.name.as_str()).collect();
        println!("{}", dim("/mcp login NAME signs in to an MCP server that asks for it: your browser opens."));
        if !waiting.is_empty() {
            println!("{}", dim(&format!("Waiting for a sign-in: {}.", waiting.join(", "))));
        }
        return;
    }
    let files = mcp_files(&s.cwd, super::trust::is_trusted(&s.cwd));
    let Some(server) = mcp::load(&files).0.into_iter().map(|(server, _)| server).find(|server| server.name == name) else {
        println!("{}", paint(color, Style::Yellow, &format!("No MCP server named {name} (/mcp lists them).")));
        return;
    };
    s.stop.clear();
    // Ctrl-C stops the wait for the browser, not rak.
    signals::set_running(true);
    let stop = s.stop.clone();
    let outcome = super::mcp_login::sign_in(&server, color, &|| stop.requested());
    signals::set_running(false);
    s.stop.clear();
    match outcome {
        Ok(true) => println!("Signed in to {name}."),
        Ok(false) => println!("{}", dim(&format!("{name} did not ask for a sign-in."))),
        Err(why) => {
            println!("{}", paint(color, Style::Yellow, &format!("Not signed in: {why}")));
            return;
        }
    }
    if s.o.no_mcp || s.o.tools.is_some() {
        println!("{}", dim("This chat has no MCP servers (--no-mcp or a --tools list): the server is used from the next chat."));
        return;
    }
    if s.mcp_servers.iter().any(|(have, _)| have == name) {
        println!("{}", dim(&format!("{name} is connected in this chat; it uses the new sign-in from now on.")));
        return;
    }
    s.mcp_sign_in.retain(|w| w.name != name);
    s.mcp_problems.retain(|p| !p.starts_with(&format!("{name}: ")));
    s.mcp_auth_seen = auth_changed_at();
    s.mcp_pending = Some(mcp::start(&[server], &s.cwd, s.o.read_only, &s.stop));
    finish_mcp(s);
}

/// Pure — unit-tested. An error with what to do next, when rak can tell:
/// Whether the model is one of the listed ones; for Ollama a name without a
/// tag is the `:latest` one.
fn is_listed(model: &str, listed: &[String]) -> bool {
    listed.iter().any(|m| m == model || (!model.contains(':') && *m == format!("{model}:latest")))
}

/// The server's models, when it lists some that can chat and `model` isn't
/// one of them. None when it is, or the list can't be had within a few
/// seconds (`QUICK_LIST`): a slow server is not checked, not waited on.
pub fn unlisted(lister: &dyn Model, model: &str) -> Option<Vec<String>> {
    let listed = lister.list_models_quickly().ok()?;
    let can_chat = listed.iter().any(|m| !m.to_lowercase().contains("embed"));
    (can_chat && !is_listed(model, &listed)).then_some(listed)
}

/// A chat about to start with an Ollama model its server doesn't have: says
/// so and opens the picker over the server's models. The model to start
/// with: the one picked, or the one named when the picker is left with Esc.
/// Only Ollama: its list is quick to get and its names are exact (other
/// servers list dated ids for names they also accept).
fn check_listed(o: &Options, model: String, stop: &Stop, color: bool) -> String {
    let Ok(backend) = backend(o, Some(&model)) else { return model };
    if backend.provider.as_deref() != Some("ollama") {
        return model;
    }
    let Some(listed) = unlisted(make_provider(o, &backend, "", stop).as_ref(), &model) else { return model };
    let server = backend.base_url.trim_end_matches('/').trim_end_matches("/v1");
    println!(
        "{}",
        paint(color, Style::Yellow, &format!("Ollama at {server} has no model named {model}. Pick one of its models (Esc keeps {model}):"))
    );
    match chat::pick_from(listed, None, color) {
        Some(name) => {
            remember_model(&backend.memory_key(), &name);
            super::settings::save_pick(&backend.memory_key(), &name);
            name
        }
        None => {
            println!("{}", paint(color, Style::Dim, &format!("Keeping {model}. /model picks another any time.")));
            model
        }
    }
}

/// A missing model's error, its suggestion kept only when the server lists
/// that model (asked only for such an error).
fn listed_suggestion_only(s: &Session, problem: &str) -> String {
    if !is_unknown_model(problem) || !problem.contains(" Try ") {
        return problem.to_string();
    }
    keep_listed_suggestion(problem, make_provider(&s.o, &s.backend, "", &s.stop).list_models_quickly())
}

/// Pure — unit-tested. `only_listed_suggestion`, when the server listed its
/// models; when it couldn't, its suggestion is kept.
fn keep_listed_suggestion(problem: &str, listed: Result<Vec<String>, String>) -> String {
    match listed {
        Ok(listed) => only_listed_suggestion(problem, &listed),
        Err(_) => problem.to_string(),
    }
}

/// Pure — unit-tested. A missing model's error without the server's own
/// "Try NAME." when NAME isn't one of its listed models.
pub fn only_listed_suggestion(problem: &str, listed: &[String]) -> String {
    let Some(at) = problem.rfind(" Try ") else { return problem.to_string() };
    let suggested = problem[at + " Try ".len()..].trim_end_matches('.');
    if !is_unknown_model(problem) || suggested.contains(' ') || is_listed(suggested, listed) {
        return problem.to_string();
    }
    problem[..at].to_string()
}

/// Whether an error says the server has no such model.
fn is_unknown_model(problem: &str) -> bool {
    let lower = problem.to_ascii_lowercase();
    lower.contains("model")
        && ["not found", "does not exist", "no such model", "unknown model", "model_not_found", "invalid model", "not a valid model"]
            .iter()
            .any(|sign| lower.contains(sign))
}

/// Pure — unit-tested. When nothing answers at the model server's address,
/// or no connection to it can be made: where that address came from
/// (--base-url, RAK_BASE_URL, OLLAMA_HOST, or a provider's built-in one) and
/// what to do about it. Any other problem, or an address that came from none
/// of those, is left as it is.
pub fn name_address(problem: &str, o: &Options) -> String {
    let (url, cannot_connect) = match (rak::provider::nothing_answers_at(problem), rak::provider::cannot_connect_at(problem)) {
        (Some(url), _) => (url, None),
        (None, Some((url, why))) => (url, Some(why)),
        (None, None) => return problem.to_string(),
    };
    let same = |other: &str| other.trim_end_matches('/') == url.trim_end_matches('/');
    let given = o.base_url.as_deref().filter(|b| same(b) && (o.base_url_flag || !o.provider_flag));
    let ollama_host = o.ollama_host.as_deref().filter(|h| providers::ollama_host_url(h).is_some_and(|h| same(&h)));
    let default = providers::all().iter().find(|p| same(&p.base_url));
    let (from, what, next) = if given.is_some() && o.base_url_flag {
        ("given with --base-url".to_string(), "the model server running there", "give the right address with --base-url.".to_string())
    } else if given.is_some() {
        (
            "from RAK_BASE_URL".to_string(),
            "the model server running there",
            "change RAK_BASE_URL (`rak settings` changes it; it may also be set in the environment).".to_string(),
        )
    } else if let Some(host) = ollama_host {
        (format!("from OLLAMA_HOST={host}"), "Ollama running there", "set OLLAMA_HOST to the host:port where it runs.".to_string())
    } else if default.is_some_and(|p| p.name == "ollama") {
        (
            "Ollama's default address".to_string(),
            "Ollama running on this machine",
            "if it runs on another machine, set OLLAMA_HOST=host:port.".to_string(),
        )
    } else if let Some(name) = default.and_then(|p| p.label.strip_suffix(" on this machine")) {
        (format!("{name}'s default address"), "it running on this machine", "give its address with --base-url.".to_string())
    } else {
        return problem.to_string();
    };
    match cannot_connect {
        None => format!("nothing answers at {url} ({from}): is {what}? Start it, or {next}"),
        Some(why) if ollama_host.is_some() && given.is_none() => format!(
            "could not reach {url} ({from}): {why}. Is that machine on, and Ollama listening on the network there \
             (OLLAMA_HOST=0.0.0.0 on it)? Or {next}"
        ),
        Some(why) => format!("could not reach {url} ({from}): {why}. Is {what}, and reachable from here? Start it, or {next}"),
    }
}

/// Pure — unit-tested. What a one-off run with no model says: set up, when
/// nothing is; otherwise (a provider or address given or saved, a model saved
/// for another) name a model for this server.
fn no_model_message(o: &Options) -> &'static str {
    let nothing_set_up = o.model.is_none() && o.provider.is_none() && o.base_url.is_none();
    if nothing_set_up && !o.provider_flag && !o.base_url_flag {
        NOT_SET_UP
    } else {
        NO_MODEL_FOR_SERVER
    }
}

const NO_MODEL_FOR_SERVER: &str = "rak: no model named for that server: name one with -m NAME.";

/// a model name the provider doesn't know says how to see the right names.
pub fn with_next_step(problem: &str, chat: bool) -> String {
    if !is_unknown_model(problem) || problem.ends_with(rak::fallback::DECLINED) {
        return problem.to_string();
    }
    let problem = problem.trim_end_matches('.');
    if chat {
        format!("{problem}. Check the model's name: /models lists this provider's models, and /model picks one.")
    } else {
        format!("{problem}. Check the model's name (-m NAME); in a chat, /models lists this provider's models.")
    }
}

/// In a chat, the next request is guessed in the background with a small
/// call to the chat's model, at low effort; the prompt shows it when it comes.
fn start_suggestion(s: &Session, task: &str, answer: &str) {
    if !s.ui.borrow().chat || s.o.no_suggest || answer.trim().is_empty() || answer == rak::agent::NO_ANSWER {
        return;
    }
    // A goal that waits asks the person to decide (a changed check, say): a guess there could decide for them.
    if s.goal.goal.borrow().as_ref().is_some_and(|g| g.waiting) {
        return;
    }
    let slot = s.suggestion.clone();
    if let Ok(mut now) = slot.lock() {
        now.text = None;
        now.pending = true;
    }
    let (backend, model, _) = s.helper_model.borrow().clone();
    let mut o = s.o.clone();
    (o.effort, o.effort_auto) = (Some("low".to_string()), true);
    let mut provider = make_provider(&o, &backend, &model, &rak::interrupt::Stop::new());
    let prompt = rak::suggest::prompt(task, answer);
    std::thread::spawn(move || {
        let reply = provider.chat(&[json!({ "role": "user", "content": prompt })], &[]).ok();
        if let Ok(mut now) = slot.lock() {
            if let Some(reply) = &reply {
                now.usage.add(reply.usage);
                now.text = rak::suggest::parse(&reply.content);
            }
            now.pending = false;
        }
    });
}

pub fn run_one(s: &mut Session, task: &str) -> Outcome {
    // A guess not taken is gone; what guessing spent counts from here.
    if let Ok(mut guess) = s.suggestion.lock() {
        guess.text = None;
        let spent = std::mem::take(&mut guess.usage);
        s.agent.usage.add(spent);
    }
    finish_mcp(s);
    join_signed_in(s);
    let started = Instant::now();
    let (usage_before, calls_before) = (s.agent.usage, s.agent.tool_calls);
    s.log.write(json!({ "event": "request", "text": task }));
    s.requests += 1;
    s.stop.clear();
    s.brainstormed.set(false);
    s.todo.begin_request();
    s.ctx.undo.lock().unwrap().begin(task);
    prepare_fallback(s);
    let switches_before = s.agent.switches.len();
    signals::set_running(true);
    // The model wrote those files; it is told what /undo put back.
    let told = match s.undo_note.take() {
        Some(note) => format!("{note}\n\n{task}"),
        None => task.to_string(),
    };
    let (read, left) = read_then_extra(&told, s.extra.take(), |t| attach_images(s, t));
    s.extra = left;
    let RunResult { outcome, answer, turns } = match read {
        Ok((text, images)) if images.is_empty() => s.agent.run(&text),
        Ok((text, images)) => s.agent.run_with_images(&text, images),
        Err(why) => RunResult { outcome: Outcome::Failed(why), answer: String::new(), turns: 0 },
    };
    let fell_back_to: Vec<String> = s.agent.switches[switches_before..].to_vec();
    let fell_back_why: Vec<String> = s.agent.switch_reasons[switches_before..].to_vec();
    s.last_answer = answer.clone();
    settle_fallback(s);
    keep_learned_window(s);
    // A goal's checks being worked out is not work to note, nor a request to guess after.
    let planning = s.goal.mode.get() == rak::goal::Mode::Planning;
    if !planning {
        update_notes(s, task, &answer, &outcome);
    }
    if matches!(outcome, Outcome::Done) && !planning {
        start_suggestion(s, task, &answer);
    }
    // What delegate's helpers and the vision model spent counts as this request's too.
    let helpers = s.helper_usage.take();
    s.agent.usage.add(helpers);
    if let Some(vision) = s.vision.as_ref().and_then(|v| v.lock().ok().map(|mut v| v.take_usage())) {
        s.agent.usage.add(vision);
    }
    let helper_calls = s.helper_calls.take();
    s.helper_calls_total += helper_calls;
    signals::set_running(false);
    join_fresh_tools(s);
    let seconds = (started.elapsed().as_secs_f64() * 10.0).round() / 10.0;
    let input = s.agent.usage.input - usage_before.input;
    let output = s.agent.usage.output - usage_before.output;
    let cached = s.agent.usage.cached - usage_before.cached;
    let tool_calls = s.agent.tool_calls - calls_before;

    // Out of turns on the very wait that brought the checker's final PASS:
    // the work is finished and approved, so this is done, not a stop.
    let outcome = match outcome {
        Outcome::MaxTurns if s.talk.as_ref().is_some_and(|m| m.approved()) && ended_on_wait(&s.agent.messages) => {
            s.ui.borrow_mut().progress(Some(Style::Dim), "talk: the turn limit came on the wait that brought PASS: done");
            Outcome::Done
        }
        other => other,
    };
    let problem = match &outcome {
        Outcome::Done => None,
        Outcome::Failed(why) => Some(with_next_step(&name_address(&listed_suggestion_only(s, why), &s.o), s.ui.borrow().chat)),
        // Stopped while a question waited (Ctrl-C, or /stop from the phone): a stop, not a no.
        Outcome::Refused { .. } if s.stop.requested() => Some("stopped".to_string()),
        Outcome::Refused { tool } if s.ui.borrow().chat => {
            Some(format!("stopped: you said no to {tool}. Nothing was changed by it — say what to do instead."))
        }
        Outcome::Refused { tool } => Some(format!("stopped: {tool} was not approved. Nothing was changed by it.")),
        Outcome::MaxTurns => {
            let chat = s.ui.borrow().chat;
            Some(limit_text(turns, chat, s.o.max_turns.is_some(), &s.todo.open_steps(), s.goal.running()))
        }
        Outcome::OverBudget => Some("stopped at the token budget.".to_string()),
        Outcome::Loop => Some("stopped: the model kept repeating the same call with the same result.".to_string()),
        Outcome::Stopped => Some("stopped".to_string()),
    };
    if let Some(link) = s.remote.borrow().as_ref().filter(|link| link.live()) {
        link.finish(&answer, problem.as_deref());
    }
    let summary = json!({
        "outcome": outcome_name(&outcome), "answer": answer, "error": problem, "turns": turns, "tool_calls": tool_calls,
        "helper_tool_calls": helper_calls,
        "input_tokens": input, "cached_tokens": cached, "output_tokens": output, "seconds": seconds,
        "fell_back_to": fell_back_to,
        "fell_back_why": fell_back_why,
        "existing_tests_edited": s.ctx.undo.lock().unwrap().existing_tests_edited(&s.ctx.cwd),
    });
    let mut entry = summary.clone();
    entry["event"] = json!("finish");
    s.log.write(entry);
    s.save_chat();
    // A one-shot session in a room that ends without its last message: the
    // final answer (a verdict, a hand-off) is delivered to the others.
    if !s.ui.borrow().chat {
        if let Some(n) = s.talk.as_ref().and_then(|m| m.hand_over(&answer)) {
            s.ui.borrow_mut().progress(Some(Style::Dim), &format!("talk: final answer delivered to the room as message {n}"));
        }
    }

    if s.o.json {
        println!("{summary}");
        return outcome;
    }
    let mut ui = s.ui.borrow_mut();
    ui.end_line();
    if !ui.live && !answer.trim().is_empty() && !planning {
        ui.answer(answer.trim());
    }
    if let Some(problem) = &problem {
        if ui.chat {
            let failed = matches!(outcome, Outcome::Failed(_));
            let text = if problem.ends_with(rak::fallback::DECLINED) {
                // The question just above showed the error.
                rak::fallback::DECLINED.to_string()
            } else if failed {
                format!("error: {problem}")
            } else {
                format!("({problem})")
            };
            println!("{}", paint(ui.out_color, if failed { Style::Red } else { Style::Yellow }, &text));
        } else {
            eprintln!("rak: {problem}");
        }
    }
    ui.progress(
        Some(Style::Dim),
        &format!(
            "  {} · {} · {input} tokens in{} · {output} out · {seconds} s",
            output::plural(turns, "turn"),
            output::calls(tool_calls, helper_calls),
            if cached > 0 { format!(" ({cached} cached)") } else { String::new() }
        ),
    );
    outcome
}

// MARK: - Chat

/// The mcp.json files to read: the project's only when its folder is trusted.
pub fn mcp_files(project: &Path, trusted: bool) -> Vec<PathBuf> {
    let files = mcp::config_files(project, config_dir().as_deref());
    if trusted {
        files
    } else {
        files[1..].to_vec()
    }
}

/// Pure — unit-tested. What the system prompt says when --tools narrowed the
/// tools: the general advice above it names tools this run may not have.
pub fn tools_note(names: &[&str]) -> String {
    if names.is_empty() {
        "\n\nThis run has no tools: you cannot read files, search or run commands. Answer from the conversation \
         alone, and say what you would need to see to be sure."
            .to_string()
    } else {
        format!("\n\nThis run has only these tools: {}. Work with them; don't ask for others.", names.join(", "))
    }
}

/// Pure — unit-tested. Model calls allowed per request: what --max-turns
/// says (0 for no limit), else 30 in a chat, where the person can say
/// "go on", and no limit for one request, which nobody is there to restart.
pub fn turn_limit(asked: Option<usize>, chat: bool) -> usize {
    match asked {
        Some(0) => usize::MAX,
        Some(n) => n,
        None if chat => 30,
        None => usize::MAX,
    }
}

/// Pure — unit-tested. What the person reads when the turn limit ended a
/// request: how to go on, and in a chat which steps of the plan are left.
pub fn limit_text(turns: usize, chat: bool, asked: bool, open: &[String], goal: bool) -> String {
    if !chat || asked {
        return format!("stopped at the turn limit ({turns}). Raise it with --max-turns.");
    }
    // A goal runs to its end while something changes, so reaching the limit
    // means the last turns changed nothing: say that, not just the number.
    if goal {
        return format!(
            "paused after {turns} model calls, because the last 30 changed no file and finished no step. Say \"go on\" to              carry on, or say what to do instead."
        );
    }
    let mut left = open.iter().take(3).map(|step| rak::text::one_line(step, 60)).collect::<Vec<_>>().join(" · ");
    if open.len() > 3 {
        left.push_str(&format!(" · and {} more", open.len() - 3));
    }
    let left = if left.is_empty() { String::new() } else { format!(" Still open: {left}.") };
    format!("paused after {turns} model calls.{left} Say \"go on\" to continue.")
}

/// Pure — unit-tested. The last tool the model called was wait_message.
pub fn ended_on_wait(messages: &[serde_json::Value]) -> bool {
    let last = messages.iter().rev().find_map(|m| m["tool_calls"].as_array().and_then(|calls| calls.last()));
    last.and_then(|call| call["function"]["name"].as_str()) == Some(rak::talk::WAIT)
}

pub fn exit_code(outcome: &Outcome) -> i32 {
    match outcome {
        Outcome::Done => 0,
        Outcome::Failed(_) => 1,
        Outcome::Refused { .. } => 3,
        Outcome::MaxTurns | Outcome::OverBudget => 4,
        Outcome::Loop => 5,
        Outcome::Stopped => 130,
    }
}

pub fn outcome_name(outcome: &Outcome) -> &'static str {
    match outcome {
        Outcome::Done => "done",
        Outcome::Failed(_) => "failed",
        Outcome::Refused { .. } => "refused",
        Outcome::MaxTurns => "max_turns",
        Outcome::OverBudget => "over_budget",
        Outcome::Loop => "loop",
        Outcome::Stopped => "stopped",
    }
}

/// Pure, unit-tested. rak's own groups for this session: none with an
/// explicit --tools list.
fn own_groups_for(tools_option: Option<&[String]>, present: &[&str], taken: &[&str]) -> Vec<rak::agent::ToolGroup> {
    if tools_option.is_some() {
        return Vec::new();
    }
    rak::tool_groups::own_groups(present, taken)
}

#[cfg(test)]
mod tests {
    #[test]
    fn own_groups_are_made_unless_tools_were_listed() {
        let present = ["read_file", "delegate", "apply_patch"];
        let made = own_groups_for(None, &present, &[]);
        assert_eq!(made.iter().map(|g| g.id.as_str()).collect::<Vec<_>>(), ["helpers", "patch"]);
        let listed = vec!["delegate".to_string()];
        assert!(own_groups_for(Some(&listed), &present, &[]).is_empty());
    }

    #[test]
    fn a_helper_provider_of_its_own_drops_the_chat_s_address_and_window() {
        let mut o = super::super::args::parse_args(Vec::new());
        o.provider = Some("openai".into());
        o.base_url = Some("http://example.test/v1".into());
        o.base_url_flag = true;
        o.api_key_env = Some("MY_KEY".into());
        o.context = Some(8_000);
        o.helper_provider = Some("ollama-cloud".into());
        let h = super::helper_options(&o);
        assert_eq!(h.provider.as_deref(), Some("ollama-cloud"));
        assert_eq!(h.base_url, None);
        assert!(!h.base_url_flag);
        assert_eq!(h.api_key_env, None);
        assert_eq!(h.context, None, "--context is the chat model's window");
        // Same provider: the address stays.
        o.helper_provider = Some("openai".into());
        assert_eq!(super::helper_options(&o).base_url.as_deref(), Some("http://example.test/v1"));
    }

    fn at(base_url: &str) -> super::Backend {
        super::Backend { provider: None, anthropic: false, chatgpt: false, base_url: base_url.into(), api_key: None }
    }

    #[test]
    fn where_helpers_run_follows_the_helper_model() {
        let chat = at("https://ollama.com/v1");
        let none = super::helper_place(None, &chat);
        assert!(!none.own_model && none.shares_chat_server, "no helper model: the chat's model and server");
        let same = super::helper_place(Some(&at("https://ollama.com/v1")), &chat);
        assert!(same.own_model && same.shares_chat_server, "its own model on the chat's server");
        let other = super::helper_place(Some(&at("https://openrouter.ai/api/v1")), &chat);
        assert!(other.own_model && !other.shares_chat_server);
    }

    #[test]
    fn a_helper_on_its_own_model_gets_no_effort_or_reply_cap_meant_for_the_chat() {
        let mut o = super::super::args::parse_args(Vec::new());
        o.max_tokens = Some(4_000);
        let effort = (Some("high".to_string()), true);
        // No helper model: the chat's effort (kept up to date by /effort) and cap, as before.
        let chat = super::helper_make_options(&o, effort.clone(), false);
        assert_eq!((chat.effort.as_deref(), chat.effort_auto, chat.max_tokens), (Some("high"), true, Some(4_000)));
        // A helper model: neither, as for the vision model.
        let own = super::helper_make_options(&o, effort, true);
        assert_eq!((own.effort, own.effort_auto, own.max_tokens), (None, false, None));
    }

    #[test]
    fn background_work_is_paused_for_a_delivery_and_resumed_after_it_even_on_a_panic() {
        let flag = std::rc::Rc::new(std::cell::Cell::new(false));
        {
            let _paused = super::PauseBackground::new(&flag);
            assert!(flag.get());
        }
        assert!(!flag.get(), "cleared when the delivery ends");
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _paused = super::PauseBackground::new(&flag);
            panic!("the request failed");
        }));
        assert!(caught.is_err());
        assert!(!flag.get(), "cleared on the way out of a failure too");
    }

    #[test]
    fn background_helpers_are_offered_only_where_they_can_work() {
        assert!(super::offers_background(true, true, 2));
        assert!(!super::offers_background(false, true, 3), "a one-off run or piped input");
        assert!(!super::offers_background(true, false, 3), "switched off");
        assert!(!super::offers_background(true, true, 1), "a model on this machine: chat and helper would wait for each other");
    }

    #[test]
    fn extra_text_is_appended_with_a_blank_line() {
        assert_eq!(super::with_extra("hi".into(), Some("more")), "hi\n\nmore");
        assert_eq!(super::with_extra("hi".into(), None), "hi");
    }

    #[test]
    fn extra_text_goes_after_the_images_are_read() {
        let mut seen = String::new();
        let (read, left) = super::read_then_extra("look at a.png", Some("Background helper 1: see b.png".into()), |t| {
            seen = t.to_string();
            Ok((t.to_string(), vec![1u8]))
        });
        assert_eq!(seen, "look at a.png", "attach never saw the extra's paths");
        assert!(!seen.contains("b.png"));
        let (text, images) = read.unwrap();
        assert_eq!((text.as_str(), images.len()), ("look at a.png\n\nBackground helper 1: see b.png", 1));
        assert_eq!(left, None);
    }

    #[test]
    fn extra_text_survives_a_failed_image_read() {
        let (read, left) = super::read_then_extra::<u8>("look at a.png", Some("answer".into()), |_| Err("no such file".into()));
        assert_eq!(read.unwrap_err(), "no such file");
        assert_eq!(left.as_deref(), Some("answer"));
    }

    #[test]
    fn helpers_follow_the_chat_unless_a_helper_model_is_set() {
        assert_eq!(super::helper_target(None, ("chat", 1)), ("chat", 1));
        assert_eq!(super::helper_target(Some(&("helper", 2)), ("chat", 1)), ("helper", 2));
    }

    #[test]
    fn no_helper_model_means_none() {
        let mut o = super::super::args::parse_args(Vec::new());
        o.helper_model = None;
        assert!(super::make_helper_backend(&o, &rak::interrupt::Stop::new()).unwrap().is_none());
    }

    #[test]
    fn the_big_project_text_names_only_the_tools_that_are_on() {
        use super::big_projects;
        let all = big_projects(true, true, true).unwrap();
        assert_eq!(
            all,
            "\n\nIn a codebase you don't know yet, start with code_map, then read only the parts you need \
     (read_file with start_line and end_line). Give a question that means reading many files to delegate, so your own context \
     keeps room for the work. For work with three or more steps, keep a todo list."
        );
        let no_todo = big_projects(true, true, false).unwrap();
        assert!(!no_todo.contains("todo") && no_todo.contains("code_map") && no_todo.contains("delegate"), "{no_todo}");
        let no_map = big_projects(false, true, true).unwrap();
        assert!(!no_map.contains("code_map") && no_map.contains("delegate") && no_map.contains("todo"), "{no_map}");
        let no_delegate = big_projects(true, false, true).unwrap();
        assert!(!no_delegate.contains("delegate") && no_delegate.contains("todo"), "{no_delegate}");
        assert_eq!(big_projects(false, false, false), None);
        let only_todo = big_projects(false, false, true).unwrap();
        assert!(!only_todo.contains("code_map") && !only_todo.contains("delegate") && only_todo.contains("todo"), "{only_todo}");
    }

    #[test]
    fn the_python_line_only_when_one_python_is_there() {
        use super::python_note;
        assert_eq!(python_note(true, false), Some("Python here is `python3` (there is no `python`)."));
        assert_eq!(python_note(false, true), Some("Python here is `python` (there is no `python3`)."));
        assert_eq!(python_note(true, true), None);
        assert_eq!(python_note(false, false), None);
    }

    use super::small_window_note;

    #[test]
    fn only_openai_s_own_api_goes_by_the_responses_route() {
        let backend = |provider: &str, url: &str| super::Backend {
            provider: Some(provider.into()),
            anthropic: false,
            chatgpt: false,
            base_url: url.into(),
            api_key: Some("k".into()),
        };
        assert_eq!(super::responses_key(&backend("openai", "https://api.openai.com/v1/")).as_deref(), Some("k"));
        assert_eq!(super::responses_key(&backend("openai", "https://my-proxy.example/v1")), None, "another address keeps chat completions");
        assert_eq!(super::responses_key(&backend("openrouter", "https://api.openai.com/v1")), None);
    }

    #[test]
    fn an_unknown_model_says_how_to_find_the_right_name_and_other_errors_are_left_alone() {
        let ollama = "the model server answered 404: model 'kimi-k2.6:cloud' not found";
        assert!(super::with_next_step(ollama, true).ends_with("/models lists this provider's models, and /model picks one."));
        assert!(super::with_next_step(ollama, false).contains("-m NAME"));
        let other = "the model server answered 500: overloaded";
        assert_eq!(super::with_next_step(other, true), other);
        let file = "cannot read notes.md: not found";
        assert_eq!(super::with_next_step(file, false), file);
    }

    #[test]
    fn with_no_model_only_a_run_with_nothing_set_up_is_told_to_set_up() {
        let mut o = options(None, false, None, false);
        o.model = None;
        assert_eq!(no_model_message(&o), NOT_SET_UP);
        // Set up (a model saved) but another server given: name a model for it.
        let mut o = options(None, false, Some("http://localhost:9/v1"), true);
        o.model = Some("kimi-k2.6:cloud".into());
        assert_eq!(no_model_message(&o), NO_MODEL_FOR_SERVER);
        let mut o = options(Some("openrouter"), true, None, false);
        o.model = None;
        assert_eq!(no_model_message(&o), NO_MODEL_FOR_SERVER);
        // RAK_PROVIDER set, no model: not "isn't set up".
        let mut o = options(Some("ollama"), false, None, false);
        o.model = None;
        assert_eq!(no_model_message(&o), NO_MODEL_FOR_SERVER);
        assert!(NO_MODEL_FOR_SERVER.contains("-m NAME"));
    }

    #[test]
    fn a_failed_model_list_keeps_the_servers_suggestion() {
        let problem = "the model server answered 404: model 'kimi' not found. Try kimi-k2.6:cloud.";
        assert_eq!(keep_listed_suggestion(problem, Err("401".into())), problem);
        assert_eq!(keep_listed_suggestion(problem, Ok(vec![])), "the model server answered 404: model 'kimi' not found.");
    }

    #[test]
    fn nothing_answering_says_where_the_address_came_from_and_what_to_do() {
        let down = |url: &str| rak::provider::nothing_answers(url);
        // Ollama's built-in address: start it, or point at another machine.
        let o = options(None, false, None, false);
        assert_eq!(
            name_address(&down("http://localhost:11434/v1"), &o),
            "nothing answers at http://localhost:11434/v1 (Ollama's default address): is Ollama running on this machine? \
             Start it, or if it runs on another machine, set OLLAMA_HOST=host:port."
        );
        // Another provider's built-in address.
        assert_eq!(
            name_address(&down("http://localhost:1234/v1"), &o),
            "nothing answers at http://localhost:1234/v1 (LM Studio's default address): is it running on this machine? \
             Start it, or give its address with --base-url."
        );
        // OLLAMA_HOST.
        let mut o = options(None, false, None, false);
        o.ollama_host = Some("http://host.docker.internal:11999".into());
        assert_eq!(
            name_address(&down("http://host.docker.internal:11999/v1"), &o),
            "nothing answers at http://host.docker.internal:11999/v1 (from OLLAMA_HOST=http://host.docker.internal:11999): \
             is Ollama running there? Start it, or set OLLAMA_HOST to the host:port where it runs."
        );
        // --base-url, and RAK_BASE_URL from the settings or the environment.
        let o = options(None, false, Some("http://gpu:8000/v1"), true);
        assert_eq!(
            name_address(&down("http://gpu:8000/v1"), &o),
            "nothing answers at http://gpu:8000/v1 (given with --base-url): is the model server running there? \
             Start it, or give the right address with --base-url."
        );
        let o = options(None, false, Some("http://gpu:8000/v1/"), false);
        assert_eq!(
            name_address(&down("http://gpu:8000/v1"), &o),
            "nothing answers at http://gpu:8000/v1 (from RAK_BASE_URL): is the model server running there? \
             Start it, or change RAK_BASE_URL (`rak settings` changes it; it may also be set in the environment)."
        );
        // A connection that never succeeds (a timeout, an unreachable network):
        // the same, with why, and that the machine must be reachable.
        let timed_out = |url: &str| rak::provider::cannot_connect(url, "connection timed out");
        let mut o = options(None, false, None, false);
        o.ollama_host = Some("10.255.255.1:11434".into());
        assert_eq!(
            name_address(&timed_out("http://10.255.255.1:11434/v1"), &o),
            "could not reach http://10.255.255.1:11434/v1 (from OLLAMA_HOST=10.255.255.1:11434): connection timed out. \
             Is that machine on, and Ollama listening on the network there (OLLAMA_HOST=0.0.0.0 on it)? \
             Or set OLLAMA_HOST to the host:port where it runs."
        );
        let o = options(None, false, Some("http://gpu:8000/v1"), true);
        assert_eq!(
            name_address(&timed_out("http://gpu:8000/v1"), &o),
            "could not reach http://gpu:8000/v1 (given with --base-url): connection timed out. \
             Is the model server running there, and reachable from here? Start it, or give the right address with --base-url."
        );
        let unplaced = timed_out("http://elsewhere:9/v1");
        assert_eq!(name_address(&unplaced, &o), unplaced, "already says what to do");
        // An address rak can't place, and any other error: left as they are.
        let unknown = down("http://elsewhere:9/v1");
        assert_eq!(name_address(&unknown, &o), unknown);
        assert_eq!(name_address("the model server answered 500: overloaded", &o), "the model server answered 500: overloaded");
    }

    /// A model server that answers GET /v1/models with these ids, once per connection.
    fn fake_models_server(ids: &[&str]) -> String {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let body = json!({ "object": "list", "data": ids.iter().map(|id| json!({ "id": id, "object": "model" })).collect::<Vec<_>>() })
            .to_string();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().map_while(Result::ok) {
                let mut reader = BufReader::new(&stream);
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    line.clear();
                }
                let reply = if first.starts_with("GET /v1/models ") {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                } else {
                    "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                };
                let _ = stream.write_all(reply.as_bytes());
            }
        });
        url
    }

    #[test]
    fn a_chat_start_finds_a_model_the_server_does_not_list() {
        let url = fake_models_server(&["glm-5.3:cloud", "nomic-embed-text:latest", "qwen2.5:latest"]);
        let lister = OpenAICompatible::new(&url, None, "");
        let listed = vec!["glm-5.3:cloud".to_string(), "nomic-embed-text:latest".to_string(), "qwen2.5:latest".to_string()];
        assert_eq!(super::unlisted(&lister, "kimi-k9:cloud"), Some(listed), "not there: the server's list, to pick from");
        assert_eq!(super::unlisted(&lister, "qwen2.5:latest"), None);
        assert_eq!(super::unlisted(&lister, "qwen2.5"), None, "Ollama's :latest is the name without a tag");
        assert_eq!(
            super::unlisted(&lister, "glm-5.3"),
            Some(vec!["glm-5.3:cloud".into(), "nomic-embed-text:latest".into(), "qwen2.5:latest".into()])
        );
        // A list that can't be had, or has nothing to chat with: no check.
        assert_eq!(super::unlisted(&OpenAICompatible::new("http://127.0.0.1:9/v1", None, ""), "anything"), None);
        let embeddings_only = fake_models_server(&["nomic-embed-text:latest"]);
        assert_eq!(super::unlisted(&OpenAICompatible::new(&embeddings_only, None, ""), "anything"), None);
    }

    #[test]
    fn a_stalled_server_delays_the_chat_start_check_by_a_few_seconds_at_most() {
        // Accepts the connection and never answers.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            let held: Vec<_> = listener.incoming().map_while(Result::ok).collect();
            drop(held);
        });
        let started = std::time::Instant::now();
        assert_eq!(super::unlisted(&OpenAICompatible::new(&url, None, ""), "anything"), None, "no answer: no check");
        let took = started.elapsed();
        assert!(took < std::time::Duration::from_secs(4), "{took:?}");
    }

    #[test]
    fn a_missing_model_s_error_suggests_only_listed_models_and_ends_with_one_period() {
        let ollama = "the model server answered 404: model \"kimi-k9\" not found. Try glm-5.3-flash:cloud.";
        let listed = vec!["glm-5.3:cloud".to_string(), "qwen2.5:latest".to_string()];
        assert_eq!(
            super::with_next_step(&super::only_listed_suggestion(ollama, &listed), false),
            "the model server answered 404: model \"kimi-k9\" not found. Check the model's name (-m NAME); in a chat, /models lists this provider's models."
        );
        let on_list = "the model server answered 404: model \"glm-5\" not found. Try glm-5.3:cloud.";
        assert_eq!(super::only_listed_suggestion(on_list, &listed), on_list, "a listed suggestion stays");
        assert_eq!(super::only_listed_suggestion(on_list, &[]), "the model server answered 404: model \"glm-5\" not found.");
        let other = "the model server answered 500: Try again.";
        assert_eq!(super::only_listed_suggestion(other, &[]), other, "not a missing model");
    }

    #[test]
    fn a_run_ended_on_wait_only_when_the_last_tool_call_was_a_wait() {
        let call = |name: &str| serde_json::json!({ "role": "assistant", "tool_calls": [{ "function": { "name": name } }] });
        let summary = serde_json::json!({ "role": "assistant", "content": "done" });
        assert!(super::ended_on_wait(&[call("edit_file"), call("wait_message"), summary.clone()]));
        assert!(!super::ended_on_wait(&[call("wait_message"), call("run_shell"), summary]));
        assert!(!super::ended_on_wait(&[]));
    }

    #[test]
    fn check_only_prompt_does_not_also_forbid_commands() {
        let read_only = rak::agent::system_prompt(std::path::Path::new("/w"), true, Some("Run make check."));
        let p = check_only_prompt(&read_only);
        assert!(!p.contains("READ-ONLY mode"), "the no-commands paragraph must go: {p}");
        assert!(p.contains("CHECK-ONLY MODE") && p.contains("run_shell"));
        assert!(p.ends_with("Run make check."), "project notes stay last");
        assert_eq!(p.matches("CHECK-ONLY").count(), 1);
    }

    #[test]
    fn the_prompt_says_which_tools_a_narrowed_run_has() {
        assert!(tools_note(&[]).contains("no tools"));
        assert!(tools_note(&["read_file", "search_files"]).contains("only these tools: read_file, search_files."));
        assert_eq!(super::super::args::tool_list("none"), Vec::<String>::new());
        assert_eq!(super::super::args::tool_list(" read_file, search_files ,"), vec!["read_file", "search_files"]);
    }

    #[test]
    fn a_chat_that_reached_its_limit_says_what_is_open_and_how_to_go_on() {
        let steps = |n: usize| (1..=n).map(|i| format!("{i}. Phase {i}")).collect::<Vec<_>>();
        assert_eq!(limit_text(30, true, false, &[], false), "paused after 30 model calls. Say \"go on\" to continue.");
        assert_eq!(
            limit_text(60, true, false, &steps(5), false),
            "paused after 60 model calls. Still open: 1. Phase 1 · 2. Phase 2 · 3. Phase 3 · and 2 more. Say \"go on\" to continue."
        );
        assert_eq!(limit_text(50, true, true, &steps(1), false), "stopped at the turn limit (50). Raise it with --max-turns.");
        assert_eq!(limit_text(50, false, true, &[], false), "stopped at the turn limit (50). Raise it with --max-turns.");
    }

    #[test]
    fn a_one_off_run_has_no_turn_limit_unless_asked_and_a_chat_has_thirty() {
        assert_eq!(turn_limit(None, true), 30);
        assert_eq!(turn_limit(None, false), usize::MAX);
        assert_eq!(turn_limit(Some(0), true), usize::MAX, "0 means no limit");
        assert_eq!(turn_limit(Some(50), false), 50);
    }

    #[test]
    fn a_home_or_disk_top_start_is_warned_about() {
        let home = std::env::temp_dir();
        let warning = super::broad_folder_warning(&home, &home.to_string_lossy(), true).unwrap();
        assert!(warning.contains("your home folder") && warning.contains("Ctrl-D"), "{warning}");
        let project = home.join("project");
        assert_eq!(super::broad_folder_warning(&project, &home.to_string_lossy(), true), None);
        assert!(super::broad_folder_warning(std::path::Path::new("/"), "", false).unwrap().contains("-C"));
        assert_eq!(super::broad_folder_warning(&project, "", false), None, "no home known");
    }

    use super::*;

    #[test]
    fn looked_calls_are_the_latest_request_s_reads_and_searches() {
        let call = |name: &str, args: &str| json!({ "role": "assistant", "content": "", "tool_calls": [{ "id": "1", "type": "function", "function": { "name": name, "arguments": args } }] });
        let messages = vec![
            json!({ "role": "user", "content": "first request" }),
            call("read_file", r#"{"path":"old.rs"}"#),
            json!({ "role": "user", "content": "where is login checked?" }),
            call("search_files", r#"{"pattern":"login"}"#),
            call("read_file", r#"{"path":"src/auth.rs"}"#),
            call("write_file", r#"{"path":"x.rs"}"#),
        ];
        let looked = looked_calls(&messages, "where is login checked?");
        assert_eq!(looked.len(), 2, "{looked:?}");
        assert!(looked[1] == "read_file src/auth.rs" && looked[0].starts_with("search_files"), "{looked:?}");
    }

    #[test]
    fn a_sign_in_is_offered_in_a_chat_with_its_slash_command() {
        let problem = format!("canva: couldn't connect — {}", rak::mcp::oauth::sign_in_needed("canva", None));
        assert_eq!(chat_words(&problem), "canva: couldn't connect — needs a sign-in: type `/mcp login canva` to sign in in your browser");
        assert_eq!(chat_words("x: could not reach y"), "x: could not reach y");
    }

    fn options(provider: Option<&str>, provider_flag: bool, base_url: Option<&str>, base_url_flag: bool) -> Options {
        let mut o = super::super::args::parse_args(Vec::new());
        (o.provider, o.provider_flag) = (provider.map(str::to_string), provider_flag);
        (o.base_url, o.base_url_flag) = (base_url.map(str::to_string), base_url_flag);
        o.ollama_host = None;
        o
    }

    fn required(name: &str) -> KeySource {
        let label = providers::all().iter().find(|p| p.key.as_deref() == Some(name)).map(|p| p.label.clone()).unwrap();
        KeySource::Required(name.into(), format!("{label} needs it"))
    }

    #[test]
    fn a_tools_list_keeps_only_what_it_names_and_a_helpers_tools_follow_it() {
        let list = vec!["read_file".to_string(), "delegate".to_string()];
        assert!(tool_allowed(None, "fetch_url"), "no list: every tool");
        assert!(tool_allowed(Some(&list), "read_file") && !tool_allowed(Some(&list), "fetch_url"));
        assert!(!tool_allowed(Some(&[]), "read_file"), "--tools none");
        // What a helper is given, cut the same way: fetch_url is gone when the run left it out.
        let ctx = Ctx::new(&std::env::temp_dir(), false);
        let names = |list: Option<&[String]>| -> Vec<String> {
            rak::tools::reading_tools(&ctx).iter().map(|t| t.name().to_string()).filter(|n| tool_allowed(list, n)).collect()
        };
        assert!(names(None).contains(&"fetch_url".to_string()));
        assert_eq!(names(Some(&list)), ["read_file"]);
    }

    #[test]
    fn a_chat_starts_at_the_folders_pick_unless_its_key_is_gone() {
        use super::super::settings::Pick;
        let pick = |provider: &str| Pick { provider: Some(provider.into()), model: Some("m".into()), effort: None };
        // The key file's default is OpenRouter with an address of its own; the folder picked Groq.
        let mut o = options(Some("openrouter"), false, Some("https://proxy.example/v1"), false);
        assert_eq!(start_at_pick(&mut o, &pick("groq"), &|_| true), None);
        assert_eq!((o.provider.as_deref(), o.provider_flag, o.base_url.as_deref()), (Some("groq"), true, None), "Groq's own address");
        let r = route(&o, Some("m"), false).unwrap();
        assert_eq!(r.key, required("GROQ_API_KEY"), "and its own key, never the default provider's");
        // Its key is gone: the default stays, and the note says how to give it.
        let mut o = options(Some("openrouter"), false, None, false);
        let note = start_at_pick(&mut o, &pick("groq"), &|_| false).unwrap();
        assert!(note.contains("GROQ_API_KEY") && note.contains("/provider groq"), "{note}");
        assert_eq!((o.provider.as_deref(), o.provider_flag), (Some("openrouter"), false));
        // The default provider already, a keyless one, and a name rak doesn't know.
        let mut o = options(Some("openrouter"), false, Some("https://proxy.example/v1"), false);
        assert_eq!(start_at_pick(&mut o, &pick("OpenRouter"), &|_| true), None);
        assert_eq!((o.provider_flag, o.base_url.as_deref()), (false, Some("https://proxy.example/v1")), "left as the key file has it");
        let mut o = options(None, false, None, false);
        assert_eq!(start_at_pick(&mut o, &pick("ollama"), &|_| false), None);
        assert_eq!(o.provider.as_deref(), Some("ollama"));
        // The ChatGPT plan has no key: it is the sign-in that may be gone.
        let mut o = options(Some("openrouter"), false, None, false);
        let note = start_at_pick(&mut o, &pick("chatgpt"), &|name| name != providers::CHATGPT_SIGN_IN).unwrap();
        assert!(note.contains("not signed in") && note.contains("/provider chatgpt"), "{note}");
        assert_eq!((o.provider.as_deref(), o.provider_flag), (Some("openrouter"), false));
        let mut o = options(Some("openrouter"), false, None, false);
        assert_eq!(start_at_pick(&mut o, &pick("chatgpt"), &|_| true), None);
        assert_eq!(o.provider.as_deref(), Some("chatgpt"));
        let mut o = options(Some("openrouter"), false, None, false);
        assert_eq!(start_at_pick(&mut o, &pick("https://elsewhere/v1"), &|_| true), None);
        assert_eq!(o.provider.as_deref(), Some("openrouter"), "an address in the file moves nothing");
    }

    #[test]
    fn the_starting_model_follows_the_flag_then_the_last_pick_then_rak_model() {
        let with = |model: Option<&str>, model_flag: bool, provider_flag: bool| {
            let mut o = options(Some("openrouter"), provider_flag, None, false);
            (o.model, o.model_flag) = (model.map(str::to_string), model_flag);
            o
        };
        let last = || Some("last/pick".to_string());
        // -m wins everywhere.
        assert_eq!(choose_model(&with(Some("flag/m"), true, false), true, last()).as_deref(), Some("flag/m"));
        // In a chat the last pick beats RAK_MODEL; in a one-off run RAK_MODEL wins.
        assert_eq!(choose_model(&with(Some("env/m"), false, false), true, last()).as_deref(), Some("last/pick"));
        assert_eq!(choose_model(&with(Some("env/m"), false, false), false, last()).as_deref(), Some("env/m"));
        // RAK_MODEL belongs to the default provider, not one chosen with --provider.
        assert_eq!(choose_model(&with(Some("env/m"), false, true), true, None), None);
        assert_eq!(choose_model(&with(Some("env/m"), false, true), false, last()).as_deref(), Some("last/pick"));
        // Nothing at all: a chat lists the models.
        assert_eq!(choose_model(&with(None, false, false), true, None), None);
    }

    #[test]
    fn a_named_provider_gets_its_own_address_and_key() {
        let r = route(&options(Some("openrouter"), true, None, false), Some("x/y"), true).unwrap();
        assert_eq!((r.base_url.as_str(), r.key), ("https://openrouter.ai/api/v1", required("OPENROUTER_API_KEY")));
        let r = route(&options(Some("ollama-cloud"), false, None, false), None, false).unwrap();
        assert_eq!((r.base_url.as_str(), r.key), ("https://ollama.com/v1", required("OLLAMA_API_KEY")));
        let r = route(&options(Some("lmstudio"), true, None, false), None, false).unwrap();
        assert_eq!(r.key, KeySource::None, "a server on this machine takes no key");
        assert!(route(&options(Some("nope"), true, None, false), None, false).unwrap_err().contains("Known: ollama"));
    }

    #[test]
    fn with_nothing_named_rak_uses_ollama_or_anthropic_for_claude() {
        let r = route(&options(None, false, None, false), Some("kimi-k2.6:cloud"), true).unwrap();
        assert_eq!((r.provider.unwrap().name.as_str(), r.key), ("ollama", KeySource::None));
        let r = route(&options(None, false, None, false), Some("claude-haiku-5-5"), true).unwrap();
        assert!(r.provider.unwrap().anthropic);
        let r = route(&options(None, false, None, false), Some("claude-haiku-5-5"), false).unwrap();
        assert_eq!(r.provider.unwrap().name, "ollama", "no Anthropic key: stays local");
    }

    #[test]
    fn ollama_host_points_only_the_ollama_provider_and_comes_last() {
        let host = |mut o: Options, h: &str| {
            o.ollama_host = Some(h.to_string());
            route(&o, None, false).unwrap().base_url
        };
        // Nothing else given: the default provider is ollama, at OLLAMA_HOST.
        assert_eq!(host(options(None, false, None, false), "gpu-box"), "http://gpu-box:11434/v1");
        assert_eq!(host(options(Some("ollama"), true, None, false), "gpu-box:11500"), "http://gpu-box:11500/v1");
        // RAK_BASE_URL (from the file or environment) and --base-url win.
        assert_eq!(host(options(Some("ollama"), false, Some("http://a:1/v1"), false), "gpu-box"), "http://a:1/v1");
        assert_eq!(host(options(None, false, Some("http://b:2/v1"), true), "gpu-box"), "http://b:2/v1");
        // Other providers ignore it, ollama-cloud included.
        assert_eq!(host(options(Some("ollama-cloud"), true, None, false), "gpu-box"), "https://ollama.com/v1");
        assert_eq!(host(options(Some("lmstudio"), true, None, false), "gpu-box"), "http://localhost:1234/v1");
        // An empty value is not set.
        assert_eq!(host(options(None, false, None, false), " "), "http://localhost:11434/v1");
    }

    #[test]
    fn defaults_from_the_file_never_mix_with_flags() {
        // The file says OpenRouter; --provider groq on the command line: Groq's own address.
        let o = options(Some("groq"), true, Some("https://openrouter.ai/api/v1"), false);
        let r = route(&o, None, false).unwrap();
        assert_eq!((r.base_url.as_str(), r.key), ("https://api.groq.com/openai/v1", required("GROQ_API_KEY")));
        // The file says OpenRouter; --base-url names another server: no OpenRouter key goes there.
        let o = options(Some("openrouter"), false, Some("https://example.com/v1"), true);
        let r = route(&o, None, false).unwrap();
        assert_eq!((r.provider, r.key), (None, KeySource::IfSet("RAK_API_KEY")));
        // Both from the file: they go together.
        let o = options(Some("ollama"), false, Some("http://gpu-box:11434/v1"), false);
        assert_eq!(route(&o, None, false).unwrap().base_url, "http://gpu-box:11434/v1");
        // --api-key-env always wins.
        let mut o = options(None, false, Some("https://example.com/v1"), true);
        o.api_key_env = Some("MY_KEY".into());
        assert_eq!(route(&o, None, false).unwrap().key, KeySource::Required("MY_KEY".into(), "named with --api-key-env".into()));
        // Anthropic's address alone means Anthropic.
        let o = options(None, false, Some("https://api.anthropic.com"), true);
        assert_eq!(route(&o, None, false).unwrap().key, required("ANTHROPIC_API_KEY"));
    }

    #[test]
    fn a_small_window_is_said_with_how_to_get_more_room() {
        let ollama = small_window_note(8_192, "running size reported by Ollama", "qwen3.6:35b").unwrap();
        assert_eq!(
            ollama,
            "The window for qwen3.6:35b is 8,192 tokens (running size reported by Ollama), so rak trims and summarizes early. \
             For more room, set OLLAMA_CONTEXT_LENGTH on the server."
        );
        assert!(!ollama.starts_with("qwen3.6:35b: "), "not taken for an MCP server's problem and dropped");
        let llama = small_window_note(4_096, "reported by llama.cpp", "m").unwrap();
        assert!(llama.contains("-c"), "{llama}");
        let set = small_window_note(16_384, "set with --context", "m").unwrap();
        assert!(!set.contains("OLLAMA") && set.contains("16,384"), "{set}");
        assert_eq!(small_window_note(16_385, "running size reported by Ollama", "m"), None);
        assert_eq!(small_window_note(128_000, "reported by the server", "m"), None);
    }

    #[test]
    fn a_window_learned_on_the_chat_s_own_model_is_kept() {
        use super::learned_window;
        let chat = (4_096, "the model's maximum; Ollama may run it smaller");
        let ollama = "running size reported by Ollama after rak's first request";
        assert_eq!(learned_window(false, (40_960, Some(ollama)), chat), Some((40_960, ollama)));
        assert_eq!(learned_window(false, (4_096, Some(ollama)), chat), None, "nothing learned");
        assert_eq!(learned_window(true, (8_000, None), chat), None, "a fallback's window is the fallback's");
        assert_eq!(learned_window(false, (2_000, None), chat), Some((2_000, chat.1)), "no source said: the chat's stays");
    }
}
