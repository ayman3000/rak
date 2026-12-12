//! The model providers rak knows by name: where each one is, which key it
//! takes, and which API it speaks. The list is data (providers.json, compiled
//! in), so adding a provider is a line there, not code.

use serde_json::Value;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq)]
pub struct Provider {
    /// What `--provider` and RAK_PROVIDER take, e.g. "openrouter".
    pub name: String,
    /// For people, e.g. "OpenRouter".
    pub label: String,
    pub base_url: String,
    /// The variable that holds its key; None for servers that take none.
    pub key: Option<String>,
    /// Anthropic's Messages API rather than OpenAI's chat-completions API.
    pub anthropic: bool,
    /// A ChatGPT plan through Sign in with ChatGPT (`rak login chatgpt`): OpenAI's
    /// Responses API with the sign-in's token, no key.
    pub chatgpt: bool,
    /// An address a key must be good to read (GET, the key as a bearer
    /// token), for providers whose model list answers anyone: setup checks
    /// the key there, so a mistyped one is caught before the first message.
    pub key_check: Option<String>,
}

const DATA: &str = include_str!("providers.json");

/// What "is its key set?" is asked with for a provider that is signed in to
/// rather than given a key (the `chatgpt` one).
pub const CHATGPT_SIGN_IN: &str = "the ChatGPT sign-in";

/// Every provider, in the order of providers.json.
pub fn all() -> &'static [Provider] {
    static ALL: OnceLock<Vec<Provider>> = OnceLock::new();
    ALL.get_or_init(|| parse(DATA).expect("providers.json is valid (a unit test checks it)"))
}

/// The provider with this name, ignoring case.
pub fn find(name: &str) -> Option<&'static Provider> {
    all().iter().find(|p| p.name.eq_ignore_ascii_case(name))
}

/// The address `ollama` goes to for an OLLAMA_HOST value, as Ollama's own
/// client reads it: `host`, `host:port`, `http://host:port` or `https://…`,
/// a trailing slash allowed. No scheme: http; no port: 11434 (443 for https, as Ollama does); a server's bind
/// address 0.0.0.0 means this machine. None for an empty value.
pub fn ollama_host_url(value: &str) -> Option<String> {
    let value = value.trim();
    if value.is_empty() {
        return None;
    }
    let (scheme, rest) = match value.split_once("://") {
        Some((scheme, rest)) => (scheme.to_ascii_lowercase(), rest),
        None => ("http".to_string(), value),
    };
    let rest = rest.trim_end_matches('/');
    let (host, port) = match rest.rsplit_once(':') {
        Some((host, port)) if !host.ends_with(':') && port.chars().all(|c| c.is_ascii_digit()) && !port.is_empty() => (host, port),
        _ => (rest, if scheme == "https" { "443" } else { "11434" }),
    };
    let host = if host == "0.0.0.0" { "127.0.0.1" } else { host };
    if host.is_empty() {
        return None;
    }
    // A bare IPv6 address needs its brackets in a URL.
    let host = if host.contains(':') && !host.starts_with('[') { format!("[{host}]") } else { host.to_string() };
    Some(format!("{scheme}://{host}:{port}/v1"))
}

/// The names, for messages: "ollama, ollama-cloud, anthropic, …".
pub fn names() -> String {
    all().iter().map(|p| p.name.as_str()).collect::<Vec<_>>().join(", ")
}

/// Pure — unit-tested. Whether `base_url` is on the host of a provider in
/// providers.json that isn't on this machine: a cloud service, whose window
/// is never probed.
pub fn is_known_cloud(base_url: &str) -> bool {
    let Some(host) = host_of(base_url) else { return false };
    if matches!(host, "localhost" | "127.0.0.1") {
        return false;
    }
    all().iter().any(|p| host_of(&p.base_url) == Some(host))
}

/// The host part of a URL: "http://localhost:11434/v1" → "localhost".
fn host_of(url: &str) -> Option<&str> {
    let authority = url.split_once("://")?.1.split('/').next()?;
    Some(authority.rsplit_once(':').map_or(authority, |(host, _)| host))
}

/// Pure — unit-tested.
pub fn parse(text: &str) -> Result<Vec<Provider>, String> {
    let list: Vec<Value> = serde_json::from_str(text).map_err(|e| e.to_string())?;
    list.iter()
        .map(|p| {
            let field = |name: &str| p[name].as_str().map(str::to_string).ok_or(format!("a provider has no {name}: {p}"));
            let api = field("api")?;
            if !["openai", "anthropic", "chatgpt"].contains(&api.as_str()) {
                return Err(format!("api is openai, anthropic or chatgpt, not {api}"));
            }
            Ok(Provider {
                name: field("name")?,
                label: field("label")?,
                base_url: field("base_url")?,
                key: p["key"].as_str().map(str::to_string),
                anthropic: api == "anthropic",
                chatgpt: api == "chatgpt",
                key_check: p["key_check"].as_str().map(str::to_string),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn ollama_host_values_become_addresses() {
        let url = super::ollama_host_url;
        assert_eq!(url("gpu-box").as_deref(), Some("http://gpu-box:11434/v1"));
        assert_eq!(url("gpu-box:11500").as_deref(), Some("http://gpu-box:11500/v1"));
        assert_eq!(url("http://10.0.0.5:11434/").as_deref(), Some("http://10.0.0.5:11434/v1"));
        assert_eq!(url("https://ollama.example.com").as_deref(), Some("https://ollama.example.com:443/v1"));
        assert_eq!(url("https://ollama.example.com:443/").as_deref(), Some("https://ollama.example.com:443/v1"));
        assert_eq!(url("0.0.0.0").as_deref(), Some("http://127.0.0.1:11434/v1"));
        assert_eq!(url("0.0.0.0:11434").as_deref(), Some("http://127.0.0.1:11434/v1"));
        assert_eq!(url("").as_deref(), None);
        assert_eq!(url("  ").as_deref(), None);
    }

    use super::*;

    #[test]
    fn cloud_hosts_are_known_and_local_ones_are_not() {
        for url in ["https://api.openai.com/v1", "https://ollama.com/v1", "https://api.anthropic.com", "https://api.groq.com/openai/v1"] {
            assert!(is_known_cloud(url), "{url}");
        }
        for url in [
            "http://localhost:11434/v1",
            "http://127.0.0.1:8080/v1",
            "http://gpu-box.tailnet.ts.net:11434/v1",
            "http://192.168.1.5:8000/v1",
            "nonsense",
        ] {
            assert!(!is_known_cloud(url), "{url}");
        }
    }

    #[test]
    fn the_list_parses_and_names_are_unique() {
        let all = parse(DATA).unwrap();
        assert!(all.len() >= 10);
        let mut names: Vec<&str> = all.iter().map(|p| p.name.as_str()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), all.len(), "a name is listed twice");
        assert!(all.iter().all(|p| p.base_url.starts_with("http") && !p.base_url.ends_with('/')));
        assert_eq!(find("OpenRouter").unwrap().key.as_deref(), Some("OPENROUTER_API_KEY"));
        assert!(find("anthropic").unwrap().anthropic);
        assert_eq!(find("ollama").unwrap().key, None);
        let chatgpt = find("chatgpt").unwrap();
        assert!(chatgpt.chatgpt && chatgpt.key.is_none() && !chatgpt.anthropic, "signed in to, not keyed");
        assert_eq!(all.iter().filter(|p| p.chatgpt).count(), 1);
        assert_eq!(find("ollama-cloud").unwrap().key.as_deref(), Some("OLLAMA_API_KEY"));
        assert!(find("nope").is_none());
        // Where the model list answers without a key, a key check is listed.
        // (ollama.com has none known: its /api/ps refuses a good key too.)
        for name in ["openrouter", "huggingface"] {
            assert!(find(name).unwrap().key_check.as_deref().is_some_and(|u| u.starts_with("https://")), "{name}");
        }
        assert!(all.iter().filter(|p| p.key_check.is_some()).all(|p| p.key.is_some()), "a check needs a key");
    }

    #[test]
    fn a_bad_entry_is_reported() {
        assert!(parse(r#"[{ "name": "x", "label": "X", "base_url": "http://x", "api": "grpc" }]"#).is_err());
        assert!(parse(r#"[{ "name": "x", "api": "openai" }]"#).unwrap_err().contains("no label"));
    }
}
