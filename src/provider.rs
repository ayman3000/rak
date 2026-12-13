//! The model side: one trait the agent loop talks to, and a client for any
//! server that speaks OpenAI's chat-completions API (OpenAI, OpenRouter,
//! Ollama, Hugging Face's router, vLLM, llama.cpp, LM Studio…).

use crate::interrupt::Stop;
use crate::text::one_line;
use serde_json::{json, Value};
use std::io::BufRead;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub struct Usage {
    /// The whole prompt, cached part included.
    pub input: u64,
    pub output: u64,
    /// The part of `input` read from the server's prompt cache.
    pub cached: u64,
    /// The part of `input` written to the cache this time (Anthropic reports it).
    pub cache_write: u64,
}

impl Usage {
    pub fn add(&mut self, other: Usage) {
        self.input += other.input;
        self.output += other.output;
        self.cached += other.cached;
        self.cache_write += other.cache_write;
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// The arguments as the model sent them: a JSON object in a string.
    pub arguments: String,
}

#[derive(Debug, Default, Clone)]
pub struct Reply {
    pub content: String,
    pub tool_calls: Vec<ToolCall>,
    pub usage: Usage,
    /// The reply in the provider's own form, when sending it back as text and
    /// tool calls would lose something (Anthropic's thinking blocks). The
    /// agent keeps it with the message; only that provider reads it.
    pub native: Option<Value>,
}

#[derive(Debug)]
pub enum ModelError {
    /// Worth trying again: rate limit, server error, dropped connection.
    Retryable(String),
    Fatal(String),
}

impl std::fmt::Display for ModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ModelError::Retryable(m) | ModelError::Fatal(m) => f.write_str(m),
        }
    }
}

/// What the agent loop needs from a model. `messages` and `tools` are in
/// OpenAI chat-completions shape.
pub trait Model {
    fn chat(&mut self, messages: &[Value], tools: &[Value]) -> Result<Reply, ModelError>;

    /// Like `chat`, handing over the answer's text as it arrives. A model that
    /// cannot stream hands it over in one piece.
    fn chat_stream(&mut self, messages: &[Value], tools: &[Value], on_text: &mut dyn FnMut(&str)) -> Result<Reply, ModelError> {
        let reply = self.chat(messages, tools)?;
        if !reply.content.is_empty() {
            on_text(&reply.content);
        }
        Ok(reply)
    }

    /// The ids of the models the server offers, sorted.
    fn list_models(&self) -> Result<Vec<String>, String> {
        Err("this server can't list its models".to_string())
    }

    /// `list_models` for a check nobody asked for (a chat's start): an
    /// error when the server is slow to answer, rather than a wait.
    fn list_models_quickly(&self) -> Result<Vec<String>, String> {
        self.list_models()
    }

    /// The model's context window in tokens, when the server says.
    fn context_window(&self) -> Option<usize> {
        None
    }

    /// The window and where the number came from, for /usage and the start
    /// note. By default what `context_window` says.
    fn window_and_source(&self) -> Option<(usize, &'static str)> {
        self.context_window().map(|n| (n, "reported by the server"))
    }

    /// The window the server runs now, asked again after a request: Ollama
    /// loads a model at its own default size on rak's first request. None
    /// where the server can't say.
    fn running_window(&self) -> Option<usize> {
        None
    }

    /// Whether the server may cut a prompt that is too long without saying
    /// (a local or self-hosted one): then rak watches for it. Cloud services
    /// refuse a prompt that is too long instead.
    fn may_cut_silently(&self) -> bool {
        false
    }

    /// Whether the model reads images: Some when the server says, None when it
    /// can't tell (then view_image is offered and the server decides).
    fn sees_images(&self) -> Option<bool> {
        None
    }
}

/// Pure — unit-tested. Whether a model reads images, from its name, for
/// servers that don't say: Some(true) for families known to (Gemini, GPT-4o
/// and later, the o-series, Claude, Gemma 3 and 4, Llama 4, and any VL or
/// vision model), Some(false) for DeepSeek's text models, None otherwise.
pub fn known_to_see(model: &str) -> Option<bool> {
    let lower = model.to_ascii_lowercase();
    // "models/gemini-…", "google/gemini-…", "openai/gpt-5": the name after the last "/".
    let name = lower.rsplit('/').next().unwrap_or(&lower);
    let has = |part: &str| name.contains(part);
    if has("embed") || has("tts") || has("whisper") || has("image-gen") {
        return None;
    }
    let vision_marked = has("-vl")
        || has("vl-")
        || has("vl:")
        || name.ends_with("vl")
        || has("vision")
        || has("llava")
        || has("pixtral")
        || has("minicpm-v")
        || has("moondream");
    let families = ["gemini", "gpt-4o", "gpt-4.1", "gpt-5", "claude", "gemma3", "gemma-3", "gemma4", "gemma-4", "llama4", "llama-4"];
    let o_series = ["o1", "o3", "o4"].iter().any(|o| name == *o || name.starts_with(&format!("{o}-")));
    if vision_marked || o_series || families.iter().any(|f| name.starts_with(f) || has(&format!("-{f}"))) {
        return Some(true);
    }
    if name.starts_with("deepseek") {
        return Some(false);
    }
    None
}

/// What the person sees when they stop a request mid-answer.
pub const STOPPED: &str = "stopped";

/// Models whose server refused the reasoning-effort field ("address|model"),
/// for this run: a chat's default effort is no longer sent to them.
static REFUSED_EFFORT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn effort_key(base_url: &str, model: &str) -> String {
    format!("{}|{model}", base_url.trim_end_matches('/'))
}

/// Whether this model's server refused the effort field earlier in this run.
pub fn refused_effort(base_url: &str, model: &str) -> bool {
    REFUSED_EFFORT.lock().map(|list| list.contains(&effort_key(base_url, model))).unwrap_or(false)
}

/// Notes that this model's server refused the effort field.
pub fn note_refused_effort(base_url: &str, model: &str) {
    if let Ok(mut list) = REFUSED_EFFORT.lock() {
        let key = effort_key(base_url, model);
        if !list.contains(&key) {
            list.push(key);
        }
    }
}

/// Pure — unit-tested. Whether an answer can mean "this request has a field
/// the model doesn't take": a bad request (400) or an unprocessable one (422).
pub fn may_refuse_a_field(code: u16) -> bool {
    code == 400 || code == 422
}

pub struct OpenAICompatible {
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
    /// Sent as `reasoning_effort` when set (low / medium / high).
    pub effort: Option<String>,
    /// The effort is a default, not the person's choice: when the server
    /// answers 400/422, the request is tried once more without it, and on
    /// success the model gets none from then on.
    pub effort_optional: bool,
    /// Sent as `max_tokens` when set; otherwise the server's default applies.
    pub max_tokens: Option<u64>,
    /// Checked between pieces of a streamed answer.
    pub stop: Stop,
    /// How long a streamed answer may send nothing (see stall.rs).
    pub stall_base: Duration,
    /// For short requests (model lists, Ollama's model details).
    http: ureq::Agent,
    clients: crate::stall::Clients,
    /// The window in use came from Ollama (running or maximum): it is asked
    /// again after the first request (`running_window`).
    window_from_ollama: AtomicBool,
}

impl OpenAICompatible {
    pub fn new(base_url: &str, api_key: Option<String>, model: &str) -> Self {
        let http = short_requests(SHORT_CONNECT);
        OpenAICompatible {
            stall_base: crate::stall::base_for(base_url, false),
            clients: Default::default(),
            window_from_ollama: AtomicBool::new(false),
            base_url: base_url.trim_end_matches('/').to_string(),
            api_key,
            model: model.to_string(),
            effort: None,
            effort_optional: false,
            max_tokens: None,
            stop: Stop::new(),
            http,
        }
    }

    /// Pure — unit-tested.
    pub fn request_body(&self, messages: &[Value], tools: &[Value]) -> Value {
        // A message's `native` form is for the provider that made it, not for
        // this one; only the reasoning a chat-completions server sent comes
        // back, under its own field (see `reasoning_native`).
        let messages: Vec<Value> = messages
            .iter()
            .map(|m| match m.get("native") {
                Some(native) => {
                    let mut plain = m.clone();
                    plain.as_object_mut().map(|o| o.remove("native"));
                    if let Some(text) = native.get(REASONING_FIELD).and_then(Value::as_str) {
                        plain[REASONING_FIELD] = json!(text);
                    }
                    plain
                }
                None => m.clone(),
            })
            .collect();
        let mut body = json!({ "model": self.model, "messages": messages });
        if !tools.is_empty() {
            body["tools"] = json!(tools);
        }
        if let Some(effort) = &self.effort {
            body["reasoning_effort"] = json!(effort);
        }
        if let Some(max) = self.max_tokens {
            body["max_tokens"] = json!(max);
        }
        body
    }
}

impl OpenAICompatible {
    /// `post`, and when the server refuses a default effort, once more
    /// without it (see `effort_optional`).
    fn send(&mut self, body: Value, read: Duration) -> Result<ureq::Response, ModelError> {
        let optional = self.effort_optional && body.get("reasoning_effort").is_some();
        match self.post_status(body.clone(), read) {
            Err((Some(code), error)) if optional && may_refuse_a_field(code) => {
                let mut without = body;
                if let Some(fields) = without.as_object_mut() {
                    fields.remove("reasoning_effort");
                }
                // Refused again: the effort was not the reason; say the first answer.
                let response = self.post(without, read).map_err(|_| error)?;
                self.effort = None;
                note_refused_effort(&self.base_url, &self.model);
                Ok(response)
            }
            other => other.map_err(|(_, error)| error),
        }
    }

    /// `read`: how long the server may send nothing.
    fn post(&self, body: Value, read: Duration) -> Result<ureq::Response, ModelError> {
        self.post_status(body, read).map_err(|(_, error)| error)
    }

    /// Like `post`, with the HTTP status of a refusal.
    fn post_status(&self, body: Value, read: Duration) -> Result<ureq::Response, (Option<u16>, ModelError)> {
        let url = format!("{}/chat/completions", self.base_url);
        let mut request = self.clients.with_read_limit(read).post(&url);
        if let Some(key) = &self.api_key {
            request = request.set("Authorization", &format!("Bearer {key}"));
        }
        match request.send_json(body) {
            Ok(response) => {
                // Reachable now: the questions skipped at the start may be asked again.
                if let Ok(mut seen) = unreachable().lock() {
                    seen.remove(self.root());
                }
                Ok(response)
            }
            Err(ureq::Error::Status(code, response)) => {
                let text = response.into_string().unwrap_or_default();
                let message = match web_page_title(&text) {
                    Some(title) => not_a_model_server(&self.base_url, code, &title),
                    None => format!("the model server answered {code}: {}", one_line(&error_message(&text), 300)),
                };
                if code == 408 || code == 429 || code >= 500 {
                    Err((Some(code), ModelError::Retryable(message)))
                } else {
                    Err((Some(code), ModelError::Fatal(message)))
                }
            }
            Err(ureq::Error::Transport(t)) => {
                let message = if t.kind() == ureq::ErrorKind::ConnectionFailed && refused(&t) {
                    nothing_answers(&self.base_url)
                } else if t.kind() == ureq::ErrorKind::ConnectionFailed {
                    // A connect timeout, an unreachable network, a failed TLS handshake: say why.
                    let why = match (t.message().filter(|m| *m != "Connect error"), std::error::Error::source(&t)) {
                        (Some(m), Some(cause)) => format!("{m}: {cause}"),
                        (None, Some(cause)) => cause.to_string(),
                        (Some(m), None) => m.to_string(),
                        (None, None) => "no connection".to_string(),
                    };
                    cannot_connect(&self.base_url, &why)
                } else {
                    format!("could not reach {url}: {}", t.message().unwrap_or("no answer"))
                };
                Err((None, ModelError::Retryable(message)))
            }
        }
    }

    /// The model's context window in tokens, when the server is an Ollama
    /// one and says (`POST /api/show`). None for every other server.
    fn ollama_window(&self) -> Option<usize> {
        context_length(&self.ollama_show()?)
    }

    /// Ollama's description of the model (`POST /api/show`); None for other servers.
    fn ollama_show(&self) -> Option<Value> {
        let root = self.base_url.strip_suffix("/v1")?;
        let mut request = self.http.post(&format!("{root}/api/show")).timeout(Duration::from_secs(4));
        // Ollama's cloud (ollama.com) answers only with the key.
        if let Some(key) = &self.api_key {
            request = request.set("Authorization", &format!("Bearer {key}"));
        }
        self.ask(request, Some(json!({ "model": self.model })))
    }

    /// A short request nobody asked for (a window probe, the model's
    /// details): not sent when an earlier one could not connect to this
    /// server, and None on any failure.
    /// `body`: sent as JSON (a POST); None for a GET. Its answer, as JSON.
    fn ask(&self, request: ureq::Request, body: Option<Value>) -> Option<Value> {
        if unreachable().lock().is_ok_and(|seen| seen.contains(self.root())) {
            return None;
        }
        let result = match body {
            Some(body) => request.send_json(body),
            None => request.call(),
        };
        if let Err(error) = &result {
            self.note_if_unreachable(error);
        }
        result.ok()?.into_json().ok()
    }

    /// Remembers the server as unreachable when no connection was made.
    fn note_if_unreachable(&self, error: &ureq::Error) {
        if never_connected(error) {
            if let Ok(mut seen) = unreachable().lock() {
                seen.insert(self.root().to_string());
            }
        }
    }

    /// The server's address without `/v1`: where Ollama's, llama.cpp's and
    /// LM Studio's own endpoints are.
    fn root(&self) -> &str {
        self.base_url.strip_suffix("/v1").unwrap_or(&self.base_url)
    }

    /// GET `url` with a short timeout; None on any failure.
    fn probe(&self, url: &str) -> Option<Value> {
        let mut request = self.http.get(url).timeout(Duration::from_secs(2));
        if let Some(key) = &self.api_key {
            request = request.set("Authorization", &format!("Bearer {key}"));
        }
        self.ask(request, None)
    }

    /// The window a local or self-hosted server runs, and which kind of
    /// server said: recognised by how it answers, not by the provider name.
    fn running_window_and_source(&self) -> Option<(usize, &'static str)> {
        let root = self.root();
        if let Some(n) = self.probe(&format!("{root}/api/ps")).and_then(|ps| ollama_running_window(&ps, &self.model)) {
            self.window_from_ollama.store(true, Ordering::Relaxed);
            return Some((n, "running size reported by Ollama"));
        }
        if let Some(n) = self.probe(&format!("{root}/props")).and_then(|props| llamacpp_window(&props)) {
            return Some((n, "reported by llama.cpp"));
        }
        if let Some(n) = self.probe(&format!("{root}/api/v0/models/{}", self.model)).and_then(|m| lmstudio_window(&m)) {
            return Some((n, "reported by LM Studio"));
        }
        if let Some(n) = self.probe(&format!("{}/models", self.base_url)).and_then(|m| vllm_window(&m, &self.model)) {
            return Some((n, "reported by vLLM"));
        }
        None
    }

    /// OpenRouter's window for the model: the smallest of the endpoints it
    /// may send the request to (`GET /models/{id}/endpoints`).
    fn openrouter_window(&self) -> Option<usize> {
        let url = format!("{}/models/{}/endpoints", self.base_url, self.model);
        let mut request = self.http.get(&url).timeout(Duration::from_secs(4));
        if let Some(key) = &self.api_key {
            request = request.set("Authorization", &format!("Bearer {key}"));
        }
        smallest_window(&self.ask(request, None)?)
    }

    /// The ids of the models the server offers (`GET /models`), sorted;
    /// an error when no answer comes within `wait`.
    fn models(&self, wait: Duration) -> Result<Vec<String>, String> {
        let url = format!("{}/models", self.base_url);
        let mut request = self.http.get(&url).timeout(wait);
        if let Some(key) = &self.api_key {
            request = request.set("Authorization", &format!("Bearer {key}"));
        }
        // Asked even when a probe could not connect: someone may be waiting for the list.
        let result = request.call();
        if let Err(error) = &result {
            self.note_if_unreachable(error);
        }
        let body: Value = match result {
            Ok(response) => response.into_json().map_err(|e| format!("unreadable reply from {url}: {e}"))?,
            Err(ureq::Error::Status(code, _)) => return Err(format!("{url} answered {code}")),
            Err(ureq::Error::Transport(t)) => return Err(format!("could not reach {url}: {t}")),
        };
        let mut ids: Vec<String> =
            body["data"].as_array().into_iter().flatten().filter_map(|m| m["id"].as_str().map(str::to_string)).collect();
        ids.sort();
        Ok(ids)
    }
}

impl Model for OpenAICompatible {
    fn list_models(&self) -> Result<Vec<String>, String> {
        self.models(Duration::from_secs(20))
    }

    fn list_models_quickly(&self) -> Result<Vec<String>, String> {
        self.models(QUICK_LIST)
    }

    fn context_window(&self) -> Option<usize> {
        self.window_and_source().map(|(n, _)| n)
    }

    /// Ollama's /api/ps again, only when the window came from Ollama.
    fn running_window(&self) -> Option<usize> {
        if !self.window_from_ollama.load(Ordering::Relaxed) {
            return None;
        }
        let ps = self.probe(&format!("{}/api/ps", self.root()))?;
        ollama_running_window(&ps, &self.model)
    }

    /// A server on no known cloud host may: Ollama, llama.cpp and others
    /// keep the end of a prompt too long for their window. OpenRouter, cloud
    /// services and Ollama's cloud models refuse one instead.
    fn may_cut_silently(&self) -> bool {
        !crate::providers::is_known_cloud(&self.base_url) && !self.base_url.contains("openrouter.ai") && !is_ollama_cloud_model(&self.model)
    }

    /// OpenRouter as before; a server on no known cloud host is asked what it
    /// runs; then Ollama's maximum (`/api/show`), as before.
    fn window_and_source(&self) -> Option<(usize, &'static str)> {
        if self.base_url.contains("openrouter.ai") {
            return self.openrouter_window().map(|n| (n, "reported by OpenRouter"));
        }
        let cloud = crate::providers::is_known_cloud(&self.base_url);
        if !cloud {
            if let Some(found) = self.running_window_and_source() {
                return Some(found);
            }
        }
        let maximum = self.ollama_window()?;
        if cloud {
            return Some((maximum, "reported by the server"));
        }
        // Ollama's cloud models run on ollama.com at their full window and
        // never show in /api/ps.
        if is_ollama_cloud_model(&self.model) {
            return Some((maximum, "reported by Ollama"));
        }
        self.window_from_ollama.store(true, Ordering::Relaxed);
        Some((maximum, "the model's maximum; Ollama may run it smaller"))
    }

    /// Ollama lists a model's capabilities ("vision" means it reads images);
    /// other servers don't say, so the model's family decides when it is
    /// known (`known_to_see`).
    fn sees_images(&self) -> Option<bool> {
        let listed = self.ollama_show().and_then(|show| {
            let capabilities = show["capabilities"].as_array()?;
            Some(capabilities.iter().any(|c| c == "vision"))
        });
        listed.or_else(|| known_to_see(&self.model))
    }

    fn chat(&mut self, messages: &[Value], tools: &[Value]) -> Result<Reply, ModelError> {
        let body = self.request_body(messages, tools);
        let read = crate::stall::limit(crate::stall::WHOLE_ANSWER, body.to_string().len());
        let body: Value = self
            .send(body, read)?
            .into_json()
            .map_err(|e| ModelError::Retryable(format!("unreadable reply from the model server: {e}")))?;
        parse_reply(&body)
    }

    fn chat_stream(&mut self, messages: &[Value], tools: &[Value], on_text: &mut dyn FnMut(&str)) -> Result<Reply, ModelError> {
        let mut body = self.request_body(messages, tools);
        body["stream"] = json!(true);
        body["stream_options"] = json!({ "include_usage": true });
        let read = crate::stall::limit(self.stall_base, body.to_string().len());
        let mut lines = std::io::BufReader::new(self.send(body, read)?.into_reader());
        let mut streamed = StreamedReply::default();
        let mut line = String::new();
        loop {
            if self.stop.requested() {
                return Err(ModelError::Fatal(STOPPED.to_string()));
            }
            line.clear();
            match lines.read_line(&mut line) {
                Ok(0) => break,
                Ok(_) => {
                    if let Some(text) = streamed.push_line(&line)? {
                        on_text(&text);
                    }
                }
                // Text already on screen cannot be taken back, so a second try
                // would show the answer twice.
                Err(e) if streamed.content.is_empty() => {
                    return Err(ModelError::Retryable(format!("the answer stopped arriving: {}", crate::stall::stopped_arriving(&e, read))))
                }
                Err(e) => {
                    return Err(ModelError::Fatal(format!(
                        "the answer stopped arriving part way: {}",
                        crate::stall::stopped_arriving(&e, read)
                    )))
                }
            }
        }
        Ok(streamed.finish())
    }
}

/// Pure — unit-tested. The window in Ollama's description of a model: the
/// `<family>.context_length` entry of `model_info`.
pub fn context_length(show: &Value) -> Option<usize> {
    show["model_info"]
        .as_object()?
        .iter()
        .find(|(key, _)| key.ends_with(".context_length"))
        .and_then(|(_, value)| value.as_u64())
        .filter(|n| *n > 0)
        .map(|n| n as usize)
}

/// Pure — unit-tested. The smallest window in OpenRouter's list of a model's
/// endpoints: the request may go to any of them.
pub fn smallest_window(endpoints: &Value) -> Option<usize> {
    endpoints
        .pointer("/data/endpoints")?
        .as_array()?
        .iter()
        .filter_map(|e| e["context_length"].as_u64())
        .filter(|n| *n > 0)
        .min()
        .map(|n| n as usize)
}

/// Pure — unit-tested. Whether `model` is one of Ollama's cloud models,
/// served through the local Ollama: tagged `:cloud` or `:…-cloud`
/// ("deepseek-v4.1-flash:cloud", "gpt-oss:120b-cloud").
pub fn is_ollama_cloud_model(model: &str) -> bool {
    model.rsplit_once(':').is_some_and(|(_, tag)| tag == "cloud" || tag.ends_with("-cloud"))
}

/// Pure — unit-tested. The window Ollama runs a loaded model with
/// (`GET /api/ps`): the `context_length` of `model`'s entry. A name without
/// a tag matches its `:latest`. None when the model isn't loaded.
pub fn ollama_running_window(ps: &Value, model: &str) -> Option<usize> {
    let latest = format!("{model}:latest");
    ps["models"]
        .as_array()?
        .iter()
        .find(|m| [m["name"].as_str(), m["model"].as_str()].into_iter().flatten().any(|n| n == model || n == latest))
        .and_then(|m| m["context_length"].as_u64())
        .filter(|n| *n > 0)
        .map(|n| n as usize)
}

/// Pure — unit-tested. llama.cpp's window for one request slot (`GET /props`).
pub fn llamacpp_window(props: &Value) -> Option<usize> {
    props
        .pointer("/default_generation_settings/n_ctx")
        .or_else(|| props.get("n_ctx"))
        .and_then(Value::as_u64)
        .filter(|n| *n > 0)
        .map(|n| n as usize)
}

/// Pure — unit-tested. LM Studio's window for a model (`GET /api/v0/models/{id}`):
/// the loaded size, or the maximum when it isn't loaded.
pub fn lmstudio_window(model: &Value) -> Option<usize> {
    let size = |key: &str| model[key].as_u64().filter(|n| *n > 0);
    size("loaded_context_length").or_else(|| size("max_context_length")).map(|n| n as usize)
}

/// Pure — unit-tested. vLLM's window: `max_model_len` of the model in `GET /v1/models`.
pub fn vllm_window(models: &Value, model: &str) -> Option<usize> {
    models["data"]
        .as_array()?
        .iter()
        .find(|m| m["id"] == model)
        .and_then(|m| m["max_model_len"].as_u64())
        .filter(|n| *n > 0)
        .map(|n| n as usize)
}

/// The field DeepSeek, vLLM and many providers put a reasoning model's
/// thinking in. Within one request (the tool calls of one task) it goes back
/// with each assistant message, as DeepSeek asks; a new request drops it
/// (`Agent::run`). Only this name is echoed: it is sent back only to a server
/// that sent it, and other names (`reasoning`) are not accepted everywhere.
pub const REASONING_FIELD: &str = "reasoning_content";

/// A reply's reasoning, kept as its native form so it can go back.
fn reasoning_native(text: &str) -> Option<Value> {
    (!text.is_empty()).then(|| json!({ REASONING_FIELD: text }))
}

/// The tags some models write their thinking in, inside the answer itself
/// (Amazon Nova through OpenRouter: `<thinking>`; Qwen and DeepSeek builds
/// on some servers: `<think>`).
const THINK_TAGS: [(&str, &str); 2] = [("<thinking>", "</thinking>"), ("<think>", "</think>")];

/// Pure — unit-tested. An answer without the thinking it opens with:
/// `<thinking>…</thinking>` (or `<think>`) at the start is left out. Only at
/// the start: the same words later in an answer are the answer's own.
pub fn without_thinking(text: &str) -> &str {
    let start = text.trim_start();
    for (open, close) in THINK_TAGS {
        if let Some(inside) = start.strip_prefix(open) {
            return match inside.find(close) {
                Some(end) => inside[end + close.len()..].trim_start(),
                // Never closed: shown as it is rather than lost.
                None => text,
            };
        }
    }
    text
}

/// Where a streamed answer is with a thinking block at its start.
#[derive(Default, PartialEq)]
enum Opening {
    /// Too little has arrived to tell: whitespace, or part of an opening tag.
    #[default]
    Undecided,
    /// Inside a thinking block: held back until its closing tag.
    Thinking,
    /// The answer proper: shown as it arrives.
    Answer,
}

/// A streamed reply being put together from its events.
#[derive(Default)]
pub struct StreamedReply {
    pub content: String,
    /// Answer text held back while a thinking block may be open.
    held: String,
    opening: Opening,
    reasoning: String,
    /// (id, name, arguments so far)
    calls: Vec<(String, String, String)>,
    usage: Usage,
}

impl StreamedReply {
    /// Pure — unit-tested. Takes one line of the event stream and returns the
    /// answer text it carried, if any.
    pub fn push_line(&mut self, line: &str) -> Result<Option<String>, ModelError> {
        let Some(payload) = line.trim().strip_prefix("data:").map(str::trim) else { return Ok(None) };
        let Ok(event) = serde_json::from_str::<Value>(payload) else { return Ok(None) }; // "[DONE]", keep-alives
        if let Some(err) = event.get("error").filter(|e| !e.is_null()) {
            let message = err.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| err.to_string());
            return Err(ModelError::Fatal(format!("the model server reported an error: {message}")));
        }
        if let Some(usage) = event.get("usage").filter(|u| u.is_object()) {
            self.usage = openai_usage(usage);
        }
        let Some(delta) = event.pointer("/choices/0/delta") else { return Ok(None) };
        for (position, call) in delta.get("tool_calls").and_then(Value::as_array).into_iter().flatten().enumerate() {
            let id = call["id"].as_str().unwrap_or("");
            let name = call["function"]["name"].as_str().unwrap_or("");
            let arguments = match &call["function"]["arguments"] {
                Value::String(s) => s.clone(),
                Value::Null => String::new(),
                other => other.to_string(),
            };
            let mut index = call["index"].as_u64().map(|i| i as usize).unwrap_or(position);
            // Some servers give every call index 0. A new id on a call that
            // already has a name is a new call.
            if let Some(existing) = self.calls.get(index) {
                if !id.is_empty() && !existing.0.is_empty() && existing.0 != id && !existing.1.is_empty() {
                    index = self.calls.len();
                }
            }
            while self.calls.len() <= index {
                self.calls.push(Default::default());
            }
            let slot = &mut self.calls[index];
            if !id.is_empty() {
                slot.0 = id.to_string();
            }
            slot.1.push_str(name);
            slot.2.push_str(&arguments);
        }
        if let Some(text) = delta.get(REASONING_FIELD).and_then(Value::as_str) {
            self.reasoning.push_str(text);
        }
        match delta.get("content").and_then(Value::as_str) {
            Some(text) if !text.is_empty() => Ok(self.take_text(text)),
            _ => Ok(None),
        }
    }

    /// Answer text as it arrives; what may be shown now. A thinking block at
    /// the start is held back and left out.
    fn take_text(&mut self, text: &str) -> Option<String> {
        if self.opening == Opening::Answer {
            self.content.push_str(text);
            return Some(text.to_string());
        }
        self.held.push_str(text);
        let start = self.held.trim_start();
        if self.opening == Opening::Undecided {
            if THINK_TAGS.iter().any(|(open, _)| start.starts_with(open)) {
                self.opening = Opening::Thinking;
            } else if !start.is_empty() && !THINK_TAGS.iter().any(|(open, _)| open.starts_with(start)) {
                self.opening = Opening::Answer;
                let shown = std::mem::take(&mut self.held);
                self.content.push_str(&shown);
                return Some(shown);
            } else {
                return None;
            }
        }
        // Thinking: wait for the closing tag, then show what follows it.
        let closed = THINK_TAGS.iter().any(|(open, close)| start.starts_with(open) && start.contains(close));
        if !closed {
            return None;
        }
        self.opening = Opening::Answer;
        let rest = without_thinking(&self.held).to_string();
        self.held.clear();
        self.content.push_str(&rest);
        (!rest.is_empty()).then_some(rest)
    }

    pub fn finish(mut self) -> Reply {
        // Held back and never resolved (a block never closed, or a few
        // characters): kept as answer text rather than lost.
        if !self.held.is_empty() {
            let held = std::mem::take(&mut self.held);
            self.content.push_str(&held);
        }
        let tool_calls = self
            .calls
            .into_iter()
            .enumerate()
            .filter(|(_, (_, name, _))| !name.is_empty())
            .map(|(i, (id, name, arguments))| ToolCall {
                id: if id.is_empty() { format!("call_{i}") } else { id },
                name,
                arguments: if arguments.trim().is_empty() { "{}".to_string() } else { arguments },
            })
            .collect();
        Reply { content: self.content, tool_calls, usage: self.usage, native: reasoning_native(&self.reasoning) }
    }
}

/// Pure — unit-tested. Some(its title, maybe empty) when a reply is a web
/// page rather than a model server's JSON: another program answers at the
/// address (a web app on llama-server's port 8080, a sign-in page, a proxy).
pub fn web_page_title(body: &str) -> Option<String> {
    let start = body.trim_start().get(..200).unwrap_or(body.trim_start()).to_lowercase();
    if !(start.starts_with("<!doctype html") || start.starts_with("<html")) {
        return None;
    }
    let lower = body.to_lowercase();
    let title = lower
        .find("<title>")
        .map(|i| i + "<title>".len())
        .and_then(|from| lower[from..].find("</title>").map(|len| body[from..from + len].trim().to_string()))
        .unwrap_or_default();
    Some(one_line(&title, 80))
}

/// Whether the connection was refused: nothing listens at the address. Read
/// from the error's kind, anywhere in its chain of causes.
pub fn refused(error: &(dyn std::error::Error + 'static)) -> bool {
    let mut cause = Some(error);
    while let Some(e) = cause {
        cause = match e.downcast_ref::<std::io::Error>() {
            Some(io) if io.kind() == std::io::ErrorKind::ConnectionRefused => return true,
            // An io::Error's `source` skips the error it wraps.
            Some(io) => io.get_ref().map(|inner| inner as &(dyn std::error::Error + 'static)),
            None => e.source(),
        };
    }
    false
}

/// What to say when the connection is refused: nothing listens at the
/// address. Only a refusal says this (`nothing_answers_at` finds it).
pub fn nothing_answers(base_url: &str) -> String {
    format!("{NOTHING_ANSWERS}{base_url}: is the model server running there? Start it, or give its address with --base-url.")
}

const NOTHING_ANSWERS: &str = "nothing answers at ";

/// What to say when no connection is made and it wasn't refused: a timeout,
/// an unreachable network, a failed TLS handshake. `why` is the system's
/// reason. `cannot_connect_at` finds it.
pub fn cannot_connect(base_url: &str, why: &str) -> String {
    format!("{CANNOT_CONNECT}{base_url}: {why}. {CANNOT_CONNECT_NEXT}")
}

const CANNOT_CONNECT: &str = "could not reach ";
pub const CANNOT_CONNECT_NEXT: &str =
    "Is the model server running there, and reachable from here? Start it, or give its address with --base-url.";

/// Pure — unit-tested. The address and the reason in a `cannot_connect`
/// message; None for any other error.
pub fn cannot_connect_at(error: &str) -> Option<(&str, &str)> {
    let rest = error.strip_prefix(CANNOT_CONNECT)?.strip_suffix(CANNOT_CONNECT_NEXT)?.strip_suffix(". ")?;
    rest.split_once(": ")
}

/// How long a short request (a model list, a window probe) waits for its
/// connection. A reachable server connects in well under a second; an
/// address that drops packets would otherwise hold up the start for 30 s
/// per request.
pub const SHORT_CONNECT: Duration = Duration::from_secs(3);

/// The client for short requests.
fn short_requests(connect: Duration) -> ureq::Agent {
    crate::http::builder().timeout_connect(connect).timeout_read(Duration::from_secs(60)).build()
}

/// Servers (by root address) a short request could not connect to, for a
/// reason other than a refusal: the other start-up questions to them are not
/// asked, so the start waits for one connection at most.
fn unreachable() -> &'static std::sync::Mutex<std::collections::HashSet<String>> {
    static SEEN: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<String>>> = std::sync::OnceLock::new();
    SEEN.get_or_init(Default::default)
}

/// Whether a short request's error means no connection could be made, slowly.
fn never_connected(error: &ureq::Error) -> bool {
    match error {
        ureq::Error::Transport(t) => (t.kind() == ureq::ErrorKind::ConnectionFailed && !refused(t)) || t.kind() == ureq::ErrorKind::Dns,
        ureq::Error::Status(..) => false,
    }
}

/// How long a check nobody asked for waits for the server's list of models.
pub const QUICK_LIST: Duration = Duration::from_secs(3);

/// Pure — unit-tested. The address in a `nothing_answers` message (a refused
/// connection); None for any other error.
pub fn nothing_answers_at(error: &str) -> Option<&str> {
    let rest = error.strip_prefix(NOTHING_ANSWERS)?;
    Some(rest.split_once(": ").map_or(rest, |(url, _)| url))
}

/// What to say when a web page answers instead of a model server.
pub fn not_a_model_server(base_url: &str, code: u16, title: &str) -> String {
    let title = if title.is_empty() { String::new() } else { format!(" (\"{title}\")") };
    format!(
        "something other than a model server answers at {base_url}: it answered {code} with a web page{title}. \
         Is the model server running, and on this address? Start it, or give its address with --base-url."
    )
}

/// Pure — unit-tested. The message in an error body (`{"error": {"message": …}}`,
/// `{"error": "…"}` or `{"message": …}`), or the body itself.
pub fn error_message(body: &str) -> String {
    let Ok(value) = serde_json::from_str::<Value>(body) else { return body.to_string() };
    ["/error/message", "/error", "/message"]
        .iter()
        .find_map(|path| value.pointer(path).and_then(Value::as_str))
        .map(str::to_string)
        .unwrap_or_else(|| body.to_string())
}

/// Pure — unit-tested. Reads one chat-completions response.
pub fn parse_reply(body: &Value) -> Result<Reply, ModelError> {
    if let Some(err) = body.get("error") {
        let message = err.get("message").and_then(Value::as_str).map(str::to_string).unwrap_or_else(|| err.to_string());
        return Err(ModelError::Fatal(format!("the model server reported an error: {message}")));
    }
    let message = body
        .pointer("/choices/0/message")
        .ok_or_else(|| ModelError::Retryable(format!("reply had no message: {}", one_line(&body.to_string(), 200))))?;

    let content = without_thinking(message.get("content").and_then(Value::as_str).unwrap_or("")).to_string();
    let mut tool_calls = Vec::new();
    for (i, call) in message.get("tool_calls").and_then(Value::as_array).into_iter().flatten().enumerate() {
        let function = &call["function"];
        let name = function["name"].as_str().unwrap_or("").to_string();
        if name.is_empty() {
            continue;
        }
        // Most servers send the arguments as a string; a few send the object.
        let arguments = match &function["arguments"] {
            Value::String(s) => s.clone(),
            Value::Null => "{}".to_string(),
            other => other.to_string(),
        };
        let id = call["id"].as_str().filter(|s| !s.is_empty()).map(str::to_string).unwrap_or_else(|| format!("call_{i}"));
        tool_calls.push(ToolCall { id, name, arguments });
    }
    let usage = openai_usage(&body["usage"]);
    let reasoning = message.get(REASONING_FIELD).and_then(Value::as_str).unwrap_or("");
    Ok(Reply { content, tool_calls, usage, native: reasoning_native(reasoning) })
}

/// Pure — unit-tested. A chat-completions `usage` object. Servers that cache
/// say how much of the prompt came from it in `prompt_tokens_details`.
pub fn openai_usage(usage: &Value) -> Usage {
    Usage {
        input: usage["prompt_tokens"].as_u64().unwrap_or(0),
        output: usage["completion_tokens"].as_u64().unwrap_or(0),
        cached: usage.pointer("/prompt_tokens_details/cached_tokens").and_then(Value::as_u64).unwrap_or(0),
        cache_write: 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A stand-in server: each path in `routes` answers its JSON (whatever
    /// the method), any other path 404. Runs until the tests end. Returns
    /// its address with /v1, as rak's base URLs have it.
    fn json_server(routes: Vec<(&'static str, String)>) -> String {
        use std::io::{BufRead, BufReader, Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut first = String::new();
                let _ = reader.read_line(&mut first);
                let mut line = String::new();
                let mut length = 0usize;
                while reader.read_line(&mut line).is_ok_and(|n| n > 2) {
                    if let Some((name, value)) = line.split_once(':') {
                        if name.trim().eq_ignore_ascii_case("content-length") {
                            length = value.trim().parse().unwrap_or(0);
                        }
                    }
                    line.clear();
                }
                // Read the request body too: closing a socket with unread data resets the connection.
                let _ = reader.read_exact(&mut vec![0u8; length]);
                let path = first.split_whitespace().nth(1).unwrap_or("").to_string();
                let (status, body) = match routes.iter().find(|(p, _)| *p == path) {
                    Some((_, body)) => ("200 OK", body.clone()),
                    None => ("404 Not Found", "{}".to_string()),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        url
    }

    #[test]
    fn the_window_comes_from_the_kind_of_server_that_answers() {
        let ps = json!({ "models": [{ "name": "qwen3:8b", "model": "qwen3:8b", "context_length": 8192 }] }).to_string();
        let ollama = OpenAICompatible::new(&json_server(vec![("/api/ps", ps)]), None, "qwen3:8b");
        assert_eq!(ollama.window_and_source(), Some((8192, "running size reported by Ollama")));
        assert_eq!(ollama.context_window(), Some(8192));

        let props = json!({ "default_generation_settings": { "n_ctx": 4096 } }).to_string();
        let llama = OpenAICompatible::new(&json_server(vec![("/props", props)]), None, "any");
        assert_eq!(llama.window_and_source(), Some((4096, "reported by llama.cpp")));

        let lm = json!({ "id": "m", "loaded_context_length": 16384, "max_context_length": 131072 }).to_string();
        let lmstudio = OpenAICompatible::new(&json_server(vec![("/api/v0/models/m", lm)]), None, "m");
        assert_eq!(lmstudio.window_and_source(), Some((16384, "reported by LM Studio")));

        let models = json!({ "data": [{ "id": "m", "max_model_len": 32768 }] }).to_string();
        let vllm = OpenAICompatible::new(&json_server(vec![("/v1/models", models)]), None, "m");
        assert_eq!(vllm.window_and_source(), Some((32768, "reported by vLLM")));

        // Ollama with the model not loaded yet: its maximum, said to be one.
        let show = json!({ "model_info": { "qwen3.context_length": 40960 } }).to_string();
        let routes = vec![("/api/ps", json!({ "models": [] }).to_string()), ("/api/show", show)];
        let unloaded = OpenAICompatible::new(&json_server(routes), None, "qwen3:8b");
        assert_eq!(unloaded.window_and_source(), Some((40960, "the model's maximum; Ollama may run it smaller")));

        assert!(unloaded.running_window().is_none(), "nothing loaded yet: /api/ps has no entry");
        assert!(unloaded.may_cut_silently(), "a local server");

        // An Ollama cloud model through the local Ollama: never in /api/ps, run at its full window.
        let show = json!({ "model_info": { "x.context_length": 1048576 } }).to_string();
        let routes = vec![("/api/ps", json!({ "models": [] }).to_string()), ("/api/show", show)];
        let cloud_model = OpenAICompatible::new(&json_server(routes), None, "x:cloud");
        assert_eq!(cloud_model.window_and_source(), Some((1048576, "reported by Ollama")));
        assert_eq!(cloud_model.running_window(), None, "not asked again: it never shows in /api/ps");
        assert!(!cloud_model.may_cut_silently());

        let silent = OpenAICompatible::new(&json_server(vec![]), None, "m");
        assert_eq!(silent.window_and_source(), None);
    }

    #[test]
    fn ollama_cloud_models_are_known_by_their_tag() {
        for model in ["deepseek-v4.1-flash:cloud", "gpt-oss:120b-cloud", "qwen3-coder:480b-cloud"] {
            assert!(is_ollama_cloud_model(model), "{model}");
        }
        for model in ["qwen3:0.6b", "cloud", "cloudy:latest", "my-cloud-model:8b", "x:cloudless"] {
            assert!(!is_ollama_cloud_model(model), "{model}");
        }
    }

    #[test]
    fn only_local_servers_may_cut_a_prompt_silently() {
        assert!(OpenAICompatible::new("http://localhost:11434/v1", None, "qwen3:8b").may_cut_silently());
        assert!(OpenAICompatible::new("http://gpu-box:8080/v1", None, "m").may_cut_silently());
        assert!(!OpenAICompatible::new("https://api.openai.com/v1", None, "gpt-5").may_cut_silently());
        assert!(!OpenAICompatible::new("https://openrouter.ai/api/v1", None, "a/b").may_cut_silently());
        assert!(!OpenAICompatible::new("http://localhost:11434/v1", None, "gpt-oss:120b-cloud").may_cut_silently());
    }

    #[test]
    fn each_server_kind_gives_its_running_window() {
        let ps = json!({ "models": [
            { "name": "other:1b", "model": "other:1b", "context_length": 2048 },
            { "name": "qwen3:8b", "model": "qwen3:8b", "context_length": 8192 },
            { "name": "llama3:latest", "model": "llama3:latest", "context_length": 4096 }
        ] });
        assert_eq!(ollama_running_window(&ps, "qwen3:8b"), Some(8192));
        assert_eq!(ollama_running_window(&ps, "llama3"), Some(4096), "a name without a tag is its :latest");
        assert_eq!(ollama_running_window(&ps, "absent"), None, "not loaded");
        assert_eq!(ollama_running_window(&json!({ "models": [] }), "qwen3:8b"), None);
        assert_eq!(ollama_running_window(&json!({ "error": "x" }), "qwen3:8b"), None);

        assert_eq!(llamacpp_window(&json!({ "default_generation_settings": { "n_ctx": 8192 } })), Some(8192));
        assert_eq!(llamacpp_window(&json!({ "n_ctx": 4096 })), Some(4096), "older servers put it at the top");
        assert_eq!(llamacpp_window(&json!({ "default_generation_settings": { "n_ctx": 0 } })), None);
        assert_eq!(llamacpp_window(&json!({ "models": [] })), None);

        assert_eq!(lmstudio_window(&json!({ "loaded_context_length": 16384, "max_context_length": 131072 })), Some(16384));
        assert_eq!(lmstudio_window(&json!({ "state": "not-loaded", "max_context_length": 131072 })), Some(131072));
        assert_eq!(lmstudio_window(&json!({ "id": "m" })), None);

        let models = json!({ "data": [{ "id": "a", "max_model_len": 4096 }, { "id": "m", "max_model_len": 32768 }] });
        assert_eq!(vllm_window(&models, "m"), Some(32768));
        assert_eq!(vllm_window(&models, "absent"), None);
        assert_eq!(vllm_window(&json!({ "data": [{ "id": "m" }] }), "m"), None, "Ollama's list has no max_model_len");
    }

    #[test]
    fn model_families_known_to_read_images_are_recognised() {
        for sees in [
            "models/gemini-4-hydrogen",
            "gemini-2.5-flash",
            "google/gemini-3-pro",
            "gpt-4o-mini",
            "gpt-5",
            "openai/gpt-4.1",
            "o3",
            "o4-mini",
            "claude-sonnet-5-5",
            "gemma3:27b",
            "gemma4:31b",
            "qwen2.5vl:7b",
            "qwen3-vl-235b",
            "llama3.2-vision",
            "meta-llama/llama-4-maverick",
            "llava:13b",
            "pixtral-large",
            "deepseek-vl2",
        ] {
            assert_eq!(known_to_see(sees), Some(true), "{sees}");
        }
        for blind in ["deepseek-v4.1-flash", "deepseek-chat", "deepseek-reasoner"] {
            assert_eq!(known_to_see(blind), Some(false), "{blind}");
        }
        // Unknown, or not a chat model: the server decides.
        for unknown in ["kimi-k3", "glm-5.2", "qwen3-coder", "mistral-large", "gpt-oss:120b", "text-embedding-3-large", "olmo-3"] {
            assert_eq!(known_to_see(unknown), None, "{unknown}");
        }
    }

    #[test]
    fn reads_text_tool_calls_and_usage() {
        let body = json!({
            "choices": [{ "message": {
                "content": "Looking.",
                "tool_calls": [
                    { "id": "a1", "type": "function", "function": { "name": "read_file", "arguments": "{\"path\":\"x\"}" } },
                    { "type": "function", "function": { "name": "list_dir", "arguments": { "path": "." } } }
                ]
            }}],
            "usage": { "prompt_tokens": 120, "completion_tokens": 9 }
        });
        let reply = parse_reply(&body).unwrap();
        assert_eq!(reply.content, "Looking.");
        assert_eq!(reply.tool_calls[0], ToolCall { id: "a1".into(), name: "read_file".into(), arguments: "{\"path\":\"x\"}".into() });
        assert_eq!(reply.tool_calls[1].id, "call_1");
        assert_eq!(reply.tool_calls[1].arguments, "{\"path\":\".\"}");
        assert_eq!(reply.usage, Usage { input: 120, output: 9, ..Default::default() });
    }

    #[test]
    fn null_content_is_empty_text() {
        let reply = parse_reply(&json!({ "choices": [{ "message": { "content": null } }] })).unwrap();
        assert_eq!(reply.content, "");
        assert!(reply.tool_calls.is_empty());
    }

    #[test]
    fn an_error_body_is_reduced_to_its_message() {
        assert_eq!(error_message(r#"{"error": {"message": "model not found", "type": "x"}}"#), "model not found");
        assert_eq!(error_message(r#"{"error": "unauthorized"}"#), "unauthorized");
        assert_eq!(error_message("Bad Gateway"), "Bad Gateway");
    }

    #[test]
    fn openrouter_s_window_is_its_smallest_endpoint() {
        let body = json!({ "data": { "id": "x/y", "endpoints": [
            { "provider_name": "A", "context_length": 300000 },
            { "provider_name": "B", "context_length": 131072 },
            { "provider_name": "C", "context_length": null }
        ] } });
        assert_eq!(smallest_window(&body), Some(131_072));
        assert_eq!(smallest_window(&json!({ "error": { "message": "not found" } })), None);
        assert_eq!(smallest_window(&json!({ "data": { "endpoints": [] } })), None);
    }

    #[test]
    fn a_thinking_block_at_the_start_of_an_answer_is_left_out() {
        // Seen 2026-12-07: amazon/nova-lite-v1 through OpenRouter.
        let nova = "<thinking>I need to greet Ayman.</thinking>\nHi Ayman! How can I help?";
        assert_eq!(without_thinking(nova), "Hi Ayman! How can I help?");
        assert_eq!(without_thinking("  <think>hm</think>Done."), "Done.");
        assert_eq!(without_thinking("Use <thinking> tags like this."), "Use <thinking> tags like this.");
        assert_eq!(without_thinking("<think>never closed"), "<think>never closed");
        let whole = parse_reply(&json!({ "choices": [{ "message": { "content": nova } }] })).unwrap();
        assert_eq!(whole.content, "Hi Ayman! How can I help?");

        // Streamed in pieces that cut the tags apart.
        let mut r = StreamedReply::default();
        let mut shown = String::new();
        for piece in ["<thin", "king>I need to", " greet.</thi", "nking>\nHi ", "Ayman!"] {
            let line = format!("data: {}", json!({ "choices": [{ "delta": { "content": piece } }] }));
            if let Some(text) = r.push_line(&line).unwrap() {
                shown.push_str(&text);
            }
        }
        assert_eq!(shown, "Hi Ayman!");
        assert_eq!(r.finish().content, "Hi Ayman!");

        // An ordinary answer is shown as it comes, even one starting with "<".
        let mut r = StreamedReply::default();
        let first = r.push_line(&format!("data: {}", json!({ "choices": [{ "delta": { "content": "<b>" } }] }))).unwrap();
        assert_eq!(first.as_deref(), Some("<b>"));
        let mut r = StreamedReply::default();
        assert_eq!(r.push_line(&format!("data: {}", json!({ "choices": [{ "delta": { "content": "<t" } }] }))).unwrap(), None);
        assert_eq!(r.finish().content, "<t", "a held start is not lost");
    }

    #[test]
    fn a_web_page_instead_of_a_model_server_is_named() {
        // Seen 2026-12-07: a web app on port 8080, where llama-server usually is.
        let page =
            "<!DOCTYPE html>\n<html>\n<head>\n<title>The change you requested was rejected (422)</title>\n</head><body>…</body></html>";
        assert_eq!(web_page_title(page).as_deref(), Some("The change you requested was rejected (422)"));
        assert_eq!(web_page_title("<html><body>You are being redirected.</body></html>").as_deref(), Some(""));
        assert_eq!(web_page_title(r#"{"error": "unauthorized"}"#), None);
        assert_eq!(web_page_title("Bad Gateway"), None);
        let text = not_a_model_server("http://localhost:8080/v1", 422, "The change you requested was rejected (422)");
        assert!(text.starts_with("something other than a model server answers at http://localhost:8080/v1"), "{text}");
        assert!(text.contains("--base-url"));
        // The fallback reads the status from "answered 404" and the like.
        assert!(text.contains("answered 422 with a web page"), "{text}");
        assert!(nothing_answers("http://localhost:1234/v1").starts_with("nothing answers at http://localhost:1234/v1: is the"));
        assert_eq!(nothing_answers_at(&nothing_answers("http://localhost:1234/v1")), Some("http://localhost:1234/v1"));
        assert_eq!(nothing_answers_at("could not reach http://x/v1: timed out"), None);
    }

    #[test]
    fn only_a_refused_connection_says_nothing_answers() {
        use std::io::Write;
        let hi = [json!({ "role": "user", "content": "hi" })];
        // Refused: nothing listens on the port.
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let url = format!("http://{closed}/v1");
        let err = OpenAICompatible::new(&url, None, "m").chat(&hi, &[]).unwrap_err();
        assert!(matches!(&err, ModelError::Retryable(m) if *m == nothing_answers(&url)), "{err}");
        // Connected, then the TLS handshake fails: another connect failure, not a refusal.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("https://{}/v1", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut stream in listener.incoming().map_while(Result::ok) {
                let _ = stream.write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n");
            }
        });
        let err = OpenAICompatible::new(&url, None, "m").chat(&hi, &[]).unwrap_err();
        let text = err.to_string();
        assert!(matches!(err, ModelError::Retryable(_)), "{text}");
        assert_eq!(nothing_answers_at(&text), None, "{text}");
        assert_eq!(cannot_connect_at(&text).map(|(at, _)| at), Some(url.as_str()), "{text}");
        assert!(text.ends_with(CANNOT_CONNECT_NEXT), "says what to do: {text}");
        // Read from the error's kind, not its text.
        assert!(refused(&std::io::Error::from(std::io::ErrorKind::ConnectionRefused)));
        assert!(refused(&std::io::Error::other(std::io::Error::from(std::io::ErrorKind::ConnectionRefused))), "a cause's kind counts");
        assert!(!refused(&std::io::Error::from(std::io::ErrorKind::TimedOut)));
        assert!(!refused(&std::io::Error::other("connection refused")));
    }

    #[test]
    fn a_connection_that_never_succeeds_says_why_and_what_to_do() {
        let text = cannot_connect("http://10.255.255.1:11434/v1", "connection timed out");
        assert_eq!(
            text,
            "could not reach http://10.255.255.1:11434/v1: connection timed out. \
             Is the model server running there, and reachable from here? Start it, or give its address with --base-url."
        );
        assert_eq!(cannot_connect_at(&text), Some(("http://10.255.255.1:11434/v1", "connection timed out")));
        assert_eq!(nothing_answers_at(&text), None, "not a refusal");
        assert_eq!(cannot_connect_at("could not reach http://x/v1: timed out"), None, "other errors are not this");
        assert_eq!(cannot_connect_at(&nothing_answers("http://x/v1")), None);
    }

    /// A listening socket whose queue of connections is full, so a new
    /// connection waits and times out, as with an address that drops packets.
    /// None where the system takes every connection anyway.
    fn black_hole() -> Option<(std::net::TcpListener, Vec<std::net::TcpStream>)> {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
        let at = listener.local_addr().ok()?;
        let mut held = Vec::new();
        for _ in 0..2000 {
            match std::net::TcpStream::connect_timeout(&at, Duration::from_millis(200)) {
                Ok(stream) => held.push(stream),
                Err(_) => return Some((listener, held)),
            }
        }
        None
    }

    #[test]
    fn an_address_that_never_connects_holds_up_the_start_for_one_short_wait_only() {
        let Some((listener, _held)) = black_hole() else { return };
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let mut p = OpenAICompatible::new(&url, None, "qwen3");
        p.http = short_requests(Duration::from_millis(500));
        let started = std::time::Instant::now();
        assert_eq!(p.context_window(), None);
        assert_eq!(p.sees_images(), None);
        // Six requests at half a second each without the memory of the first failure.
        assert!(started.elapsed() < Duration::from_millis(1500), "took {:?}", started.elapsed());
        assert!(SHORT_CONNECT <= Duration::from_secs(3), "a few seconds at most");
    }

    #[test]
    fn a_server_error_body_is_reported() {
        let err = parse_reply(&json!({ "error": { "message": "model not found" } })).unwrap_err();
        assert!(matches!(err, ModelError::Fatal(m) if m.contains("model not found")));
    }

    #[test]
    fn effort_and_tools_are_sent_only_when_set() {
        let mut p = OpenAICompatible::new("http://localhost:1/v1/", None, "m");
        assert_eq!(p.base_url, "http://localhost:1/v1");
        let plain = p.request_body(&[json!({"role": "user", "content": "hi"})], &[]);
        assert!(plain.get("tools").is_none() && plain.get("reasoning_effort").is_none());
        p.effort = Some("low".into());
        let body = p.request_body(&[], &[json!({"type": "function"})]);
        assert_eq!(body["reasoning_effort"], "low");
        assert_eq!(body["tools"].as_array().unwrap().len(), 1);
    }

    /// A stand-in model server: refuses (400) any request that carries
    /// `reasoning_effort` when `refuses_effort`, answers the rest with "ok".
    /// Returns its address and, at the end, the bodies it was sent.
    fn effort_server(requests: usize, refuses_effort: bool, refuses_all: bool) -> (String, std::thread::JoinHandle<Vec<Value>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/v1", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut bodies = Vec::new();
            for _ in 0..requests {
                let (mut stream, _) = listener.accept().unwrap();
                let mut seen = Vec::new();
                let mut buffer = [0u8; 8192];
                let body = loop {
                    let n = stream.read(&mut buffer).unwrap();
                    seen.extend_from_slice(&buffer[..n]);
                    let text = String::from_utf8_lossy(&seen).to_string();
                    if let Some((head, sent)) = text.split_once("\r\n\r\n") {
                        let length: usize = head
                            .lines()
                            .find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
                            .unwrap_or(0);
                        if sent.len() >= length {
                            break serde_json::from_str::<Value>(sent).unwrap();
                        }
                    }
                };
                let refuse = refuses_all || (refuses_effort && body.get("reasoning_effort").is_some());
                let (status, reply) = if refuse {
                    ("400 Bad Request", json!({ "error": { "message": "unknown field" } }))
                } else {
                    ("200 OK", json!({ "choices": [{ "message": { "role": "assistant", "content": "ok" } }] }))
                };
                let reply = reply.to_string();
                let answer = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                stream.write_all(answer.as_bytes()).unwrap();
                bodies.push(body);
            }
            bodies
        });
        (url, handle)
    }

    fn effort_provider(url: &str, model: &str, optional: bool) -> OpenAICompatible {
        let mut p = OpenAICompatible::new(url, None, model);
        p.effort = Some("medium".into());
        p.effort_optional = optional;
        p
    }

    #[test]
    fn a_default_effort_the_server_refuses_is_dropped_and_remembered() {
        let (url, server) = effort_server(3, true, false);
        let mut p = effort_provider(&url, "no-effort-model", true);
        let hi = [json!({ "role": "user", "content": "hi" })];
        assert_eq!(p.chat(&hi, &[]).unwrap().content, "ok");
        assert!(p.effort.is_none() && refused_effort(&url, "no-effort-model"));
        assert_eq!(p.chat(&hi, &[]).unwrap().content, "ok", "the next request goes without it");
        let bodies = server.join().unwrap();
        assert_eq!(bodies[0]["reasoning_effort"], "medium");
        assert!(bodies[1].get("reasoning_effort").is_none() && bodies[2].get("reasoning_effort").is_none());
    }

    #[test]
    fn an_effort_the_person_chose_is_never_dropped() {
        let (url, server) = effort_server(1, true, false);
        let mut p = effort_provider(&url, "chosen-effort-model", false);
        let error = p.chat(&[json!({ "role": "user", "content": "hi" })], &[]).unwrap_err().to_string();
        assert!(error.contains("400") && error.contains("unknown field"), "{error}");
        assert_eq!(p.effort.as_deref(), Some("medium"));
        assert!(!refused_effort(&url, "chosen-effort-model"));
        assert_eq!(server.join().unwrap().len(), 1, "one request, no retry");
    }

    #[test]
    fn a_request_refused_with_or_without_the_effort_keeps_it_and_says_the_first_answer() {
        let (url, server) = effort_server(2, false, true);
        let mut p = effort_provider(&url, "broken-model", true);
        let error = p.chat(&[json!({ "role": "user", "content": "hi" })], &[]).unwrap_err().to_string();
        assert!(error.contains("400"), "{error}");
        assert_eq!(p.effort.as_deref(), Some("medium"), "not the effort's fault");
        assert!(!refused_effort(&url, "broken-model"));
        server.join().unwrap();
    }

    #[test]
    fn a_streamed_reply_is_put_together_from_its_pieces() {
        let mut r = StreamedReply::default();
        assert_eq!(r.push_line(": keep-alive").unwrap(), None);
        assert_eq!(r.push_line(r#"data: {"choices":[{"delta":{"role":"assistant","content":"Look"}}]}"#).unwrap().as_deref(), Some("Look"));
        assert_eq!(r.push_line(r#"data: {"choices":[{"delta":{"content":"ing."}}]}"#).unwrap().as_deref(), Some("ing."));
        r.push_line(
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a1","function":{"name":"read_file","arguments":"{\"pa"}}]}}]}"#,
        )
        .unwrap();
        r.push_line(r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"th\":\"x\"}"}}]}}]}"#).unwrap();
        r.push_line(
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":1,"id":"a2","function":{"name":"list_dir","arguments":""}}]}}]}"#,
        )
        .unwrap();
        r.push_line(r#"data: {"choices":[],"usage":{"prompt_tokens":120,"completion_tokens":9}}"#).unwrap();
        assert_eq!(r.push_line("data: [DONE]").unwrap(), None);
        let reply = r.finish();
        assert_eq!(reply.content, "Looking.");
        assert_eq!(reply.tool_calls[0], ToolCall { id: "a1".into(), name: "read_file".into(), arguments: "{\"path\":\"x\"}".into() });
        assert_eq!(reply.tool_calls[1], ToolCall { id: "a2".into(), name: "list_dir".into(), arguments: "{}".into() });
        assert_eq!(reply.usage, Usage { input: 120, output: 9, ..Default::default() });
    }

    #[test]
    fn streamed_calls_that_all_claim_index_zero_stay_apart() {
        let mut r = StreamedReply::default();
        r.push_line(r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"read_file","arguments":"{\"path\":\"x\"}"}}]}}]}"#).unwrap();
        r.push_line(r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"b","function":{"name":"read_file","arguments":"{\"path\":\"y\"}"}}]}}]}"#).unwrap();
        let reply = r.finish();
        assert_eq!(reply.tool_calls.len(), 2);
        assert_eq!(reply.tool_calls[1].arguments, "{\"path\":\"y\"}");
    }

    #[test]
    fn the_window_is_read_from_ollamas_model_description() {
        let show = json!({ "model_info": { "general.architecture": "kimi", "kimi.context_length": 262144, "kimi.block_count": 40 } });
        assert_eq!(context_length(&show), Some(262_144));
        assert_eq!(context_length(&json!({ "model_info": {} })), None);
        assert_eq!(context_length(&json!({ "error": "not found" })), None);
    }

    #[test]
    fn reasoning_content_is_kept_and_sent_back_under_its_own_name() {
        let mut r = StreamedReply::default();
        r.push_line(r#"data: {"choices":[{"delta":{"reasoning_content":"Think "}}]}"#).unwrap();
        r.push_line(r#"data: {"choices":[{"delta":{"reasoning_content":"more."}}]}"#).unwrap();
        r.push_line(
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"list_dir","arguments":"{}"}}]}}]}"#,
        )
        .unwrap();
        let reply = r.finish();
        assert_eq!(reply.native, Some(json!({ "reasoning_content": "Think more." })));
        let p = OpenAICompatible::new("http://x/v1", None, "m");
        let message = json!({ "role": "assistant", "content": "", "native": reply.native });
        let body = p.request_body(&[message], &[]);
        assert_eq!(body["messages"][0]["reasoning_content"], "Think more.");
        assert!(body["messages"][0].get("native").is_none());
        let whole = parse_reply(&json!({ "choices": [{ "message": { "content": "hi", "reasoning_content": "hm" } }] })).unwrap();
        assert_eq!(whole.native, Some(json!({ "reasoning_content": "hm" })));
        // A server that sends no reasoning gets none back.
        assert!(parse_reply(&json!({ "choices": [{ "message": { "content": "hi" } }] })).unwrap().native.is_none());
    }

    #[test]
    fn cached_tokens_and_native_forms_are_handled() {
        let usage =
            openai_usage(&json!({ "prompt_tokens": 2000, "completion_tokens": 5, "prompt_tokens_details": { "cached_tokens": 1536 } }));
        assert_eq!(usage, Usage { input: 2000, output: 5, cached: 1536, cache_write: 0 });
        let p = OpenAICompatible::new("http://x/v1", None, "m");
        let body = p.request_body(&[json!({ "role": "assistant", "content": "hi", "native": [{ "type": "thinking" }] })], &[]);
        assert_eq!(body["messages"][0], json!({ "role": "assistant", "content": "hi" }));
    }

    #[test]
    fn an_error_in_the_stream_is_reported() {
        let err = StreamedReply::default().push_line(r#"data: {"error":{"message":"overloaded"}}"#).unwrap_err();
        assert!(matches!(err, ModelError::Fatal(m) if m.contains("overloaded")));
    }
}
