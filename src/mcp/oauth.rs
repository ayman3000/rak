//! Signing in to an MCP server at a web address, the way the MCP
//! specification describes it (OAuth 2.1): a server that answers 401 names
//! where its sign-in is, rak registers itself there, and the person signs in
//! in their browser.
//!
//! - **Discovery.** The server's protected-resource metadata (RFC 9728): the
//!   address its 401 names, else the well-known addresses. It names the
//!   authorization server, whose own metadata (RFC 8414, or OpenID's) gives
//!   the addresses to use. A server with neither gets the defaults the
//!   2025-03-26 specification gave: /authorize, /token and /register.
//! - **Registration.** Dynamic client registration (RFC 7591), as "rak", a
//!   public client (no secret) with a callback on 127.0.0.1.
//! - **The sign-in.** PKCE (S256) and a random state; the `resource` is the
//!   server (RFC 8707), so a token is good for that server only.
//! - **One file**, ~/.config/rak/mcp-auth.json, owner-only, one entry per
//!   server address: the registration and the tokens. Tokens are renewed with
//!   the refresh token before they end, under a file lock (two raks never
//!   spend one refresh token).
//!
//! Nothing here runs for a server that has no entry: a program server, or a
//! web one with no sign-in, costs nothing. The terminal side (the browser,
//! the callback) is src/cli/mcp_login.rs.

use crate::chatgpt::auth::{challenge, now, percent_encode, read_token_error, read_tokens, Lock, TokenError, Tokens};
use serde_json::{json, Map, Value};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// In the text of every "this server wants a sign-in" error, to find them by.
pub const NEEDS_SIGN_IN: &str = "needs a sign-in";
/// A token this close to its end is renewed first.
const RENEW_BEFORE: u64 = 60;

/// Pure — unit-tested. What a server that needs a sign-in says, and how to
/// give it one.
pub fn sign_in_needed(name: &str, why: Option<&str>) -> String {
    let why = why.map(|w| format!(" ({w})")).unwrap_or_default();
    format!("{NEEDS_SIGN_IN}{why}: run `rak mcp login {name}` to sign in in your browser")
}

/// ~/.config/rak/mcp-auth.json (or under XDG_CONFIG_HOME).
pub fn file() -> Option<PathBuf> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    var("XDG_CONFIG_HOME").or_else(|| var("HOME").map(|home| home.join(".config"))).map(|base| base.join("rak").join("mcp-auth.json"))
}

// ---- what is kept ----

/// One server's sign-in: rak's registration there, and the tokens.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SignIn {
    pub client_id: String,
    pub client_secret: Option<String>,
    /// How the secret is sent, when there is one: "client_secret_basic" or
    /// "client_secret_post".
    pub auth_method: Option<String>,
    pub redirect_uri: String,
    pub issuer: String,
    pub token_endpoint: String,
    /// What the tokens are for (RFC 8707): the server.
    pub resource: String,
    pub scope: Option<String>,
    pub access_token: Option<String>,
    pub refresh_token: Option<String>,
    /// When the access token ends, in Unix seconds.
    pub expires_at: u64,
}

impl SignIn {
    /// Pure — unit-tested.
    pub fn to_json(&self) -> Value {
        json!({
            "client_id": self.client_id,
            "client_secret": self.client_secret,
            "token_endpoint_auth_method": self.auth_method,
            "redirect_uri": self.redirect_uri,
            "issuer": self.issuer,
            "token_endpoint": self.token_endpoint,
            "resource": self.resource,
            "scope": self.scope,
            "access_token": self.access_token,
            "refresh_token": self.refresh_token,
            "expires_at": self.expires_at,
        })
    }

    /// Pure — unit-tested.
    pub fn from_json(v: &Value) -> SignIn {
        let text = |name: &str| v[name].as_str().filter(|s| !s.is_empty()).map(str::to_string);
        SignIn {
            client_id: text("client_id").unwrap_or_default(),
            client_secret: text("client_secret"),
            auth_method: text("token_endpoint_auth_method"),
            redirect_uri: text("redirect_uri").unwrap_or_default(),
            issuer: text("issuer").unwrap_or_default(),
            token_endpoint: text("token_endpoint").unwrap_or_default(),
            resource: text("resource").unwrap_or_default(),
            scope: text("scope"),
            access_token: text("access_token"),
            refresh_token: text("refresh_token"),
            expires_at: v["expires_at"].as_u64().unwrap_or(0),
        }
    }

    pub fn signed_in(&self) -> bool {
        self.access_token.is_some()
    }

    /// Takes a token answer in. An answer without a refresh token keeps the old one.
    pub fn take(&mut self, tokens: Tokens, now: u64) {
        self.access_token = Some(tokens.access_token);
        if tokens.refresh_token.is_some() {
            self.refresh_token = tokens.refresh_token;
        }
        self.expires_at = now + tokens.expires_in;
    }

    pub fn clear_tokens(&mut self) {
        self.access_token = None;
        self.refresh_token = None;
        self.expires_at = 0;
    }
}

fn read_all(file: &Path) -> Result<Map<String, Value>, String> {
    match std::fs::read_to_string(file) {
        Ok(text) => match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(mut top)) => Ok(top.remove("servers").and_then(|s| s.as_object().cloned()).unwrap_or_default()),
            _ => Err(format!("{} is not readable; remove it and sign in again", file.display())),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Map::new()),
        Err(e) => Err(format!("could not read {}: {e}", file.display())),
    }
}

/// The sign-in kept for the server at `url`, if any.
pub fn load(file: &Path, url: &str) -> Result<Option<SignIn>, String> {
    Ok(read_all(file)?.get(&canonical(url)).map(SignIn::from_json))
}

/// Keeps `sign_in` for the server at `url`; None removes its entry. The
/// file is owner-only (src/private_file.rs).
pub fn save(file: &Path, url: &str, sign_in: Option<&SignIn>) -> Result<(), String> {
    let mut servers = read_all(file).unwrap_or_default();
    match sign_in {
        Some(sign_in) => {
            servers.insert(canonical(url), sign_in.to_json());
        }
        None => {
            servers.remove(&canonical(url));
        }
    }
    let text = serde_json::to_string_pretty(&json!({ "servers": servers })).unwrap_or_default() + "\n";
    crate::private_file::write(file, &text).map_err(|e| format!("could not write {}: {e}", file.display()))
}

/// A token to send, and when it ends.
#[derive(Debug, Clone, PartialEq)]
pub struct Token {
    pub value: String,
    pub expires_at: u64,
}

impl Token {
    pub fn usable(&self, refused: Option<&str>) -> bool {
        self.expires_at > now() + RENEW_BEFORE && refused != Some(self.value.as_str())
    }
}

/// The token to send to the server at `url`, renewed first when it is about
/// to end. None: there is no sign-in for it. `refused`: a token the server
/// just answered 401 to; a new one is fetched unless another rak already has.
pub fn access_token(file: &Path, url: &str, refused: Option<&str>) -> Result<Option<Token>, String> {
    let token = |s: &SignIn| s.access_token.clone().map(|value| Token { value, expires_at: s.expires_at });
    let Some(sign_in) = load(file, url)? else { return Ok(None) };
    match token(&sign_in) {
        None => return Ok(None),
        Some(t) if t.usable(refused) => return Ok(Some(t)),
        Some(_) => {}
    }
    let _lock = Lock::take(file);
    // Another rak may have renewed it while this one waited for the lock.
    let Some(mut sign_in) = load(file, url)? else { return Ok(None) };
    let old = token(&sign_in);
    if let Some(t) = old.clone().filter(|t| t.usable(refused)) {
        return Ok(Some(t));
    }
    let still_good = |t: Option<Token>| t.filter(|t| t.expires_at > now() && refused != Some(t.value.as_str()));
    let Some(refresh_token) = sign_in.refresh_token.clone() else {
        return still_good(old).map(Some).ok_or_else(|| "the sign-in has ended".to_string());
    };
    match refresh(&sign_in, &refresh_token) {
        Ok(tokens) => {
            sign_in.take(tokens, now());
            save(file, url, Some(&sign_in))?;
            Ok(token(&sign_in))
        }
        Err(error) if error.needs_sign_in() => {
            sign_in.clear_tokens();
            let _ = save(file, url, Some(&sign_in));
            Err("the sign-in has ended".to_string())
        }
        // A network failure is no reason to throw the sign-in away.
        Err(error) => still_good(old).map(Some).ok_or_else(|| format!("could not renew the sign-in: {}", error.message)),
    }
}

// ---- addresses ----

/// Pure — unit-tested. The address as a key and a `resource`: no fragment,
/// scheme and host in lower case, no trailing slash.
pub fn canonical(url: &str) -> String {
    let url = url.trim().split('#').next().unwrap_or("");
    let (origin, rest) = split_origin(url);
    format!("{}{}", origin.to_lowercase(), rest).trim_end_matches('/').to_string()
}

/// "https://host:port" and the rest (path and query).
fn split_origin(url: &str) -> (&str, &str) {
    let start = url.find("://").map(|i| i + 3).unwrap_or(0);
    let end = url[start..].find(['/', '?', '#']).map(|i| start + i).unwrap_or(url.len());
    (&url[..end], &url[end..])
}

/// The path, without query or trailing slash ("" for the root).
fn path_of(url: &str) -> &str {
    let rest = split_origin(url).1;
    rest.split(['?', '#']).next().unwrap_or("").trim_end_matches('/')
}

/// Pure — unit-tested. Only HTTPS, or plain HTTP to this computer, may carry
/// a sign-in.
pub fn secure(url: &str) -> bool {
    let lower = url.to_lowercase();
    if lower.starts_with("https://") {
        return true;
    }
    let host = split_origin(&lower).0.trim_start_matches("http://");
    let host = host.rsplit_once('@').map(|(_, h)| h).unwrap_or(host);
    let name = if host.starts_with('[') {
        host.split(']').next().unwrap_or("").trim_start_matches('[')
    } else {
        host.split(':').next().unwrap_or("")
    };
    lower.starts_with("http://") && matches!(name, "127.0.0.1" | "localhost" | "::1")
}

/// Pure — unit-tested. One parameter of a `WWW-Authenticate: Bearer …`
/// header: `resource_metadata`, `scope`, `error`.
pub fn challenge_param(header: &str, name: &str) -> Option<String> {
    let rest = header.trim().split_once(char::is_whitespace).map(|(_, r)| r).unwrap_or("");
    let mut chars = rest.chars().peekable();
    loop {
        while chars.peek().is_some_and(|c| *c == ',' || c.is_whitespace()) {
            chars.next();
        }
        let key: String = chars.by_ref().take_while(|c| *c != '=').collect();
        if key.trim().is_empty() {
            return None;
        }
        let value = if chars.peek() == Some(&'"') {
            chars.next();
            let mut value = String::new();
            while let Some(c) = chars.next() {
                match c {
                    '\\' => value.extend(chars.next()),
                    '"' => break,
                    _ => value.push(c),
                }
            }
            value
        } else {
            chars.by_ref().take_while(|c| *c != ',').collect::<String>().trim().to_string()
        };
        if key.trim().eq_ignore_ascii_case(name) {
            return Some(value);
        }
    }
}

/// Pure — unit-tested. Where the server's protected-resource metadata may
/// be, in the order to try: what its 401 named, then the well-known
/// addresses for its path and for its root.
pub fn resource_metadata_urls(server_url: &str, named: Option<&str>) -> Vec<String> {
    let (origin, path) = (split_origin(server_url).0, path_of(server_url));
    let mut urls: Vec<String> = named.map(str::to_string).into_iter().collect();
    if !path.is_empty() {
        urls.push(format!("{origin}/.well-known/oauth-protected-resource{path}"));
    }
    urls.push(format!("{origin}/.well-known/oauth-protected-resource"));
    urls.dedup();
    urls
}

/// Pure — unit-tested. Where an authorization server's metadata may be
/// (RFC 8414 first, then OpenID's two places).
pub fn auth_metadata_urls(issuer: &str) -> Vec<String> {
    let (origin, path) = (split_origin(issuer).0, path_of(issuer));
    if path.is_empty() {
        vec![format!("{origin}/.well-known/oauth-authorization-server"), format!("{origin}/.well-known/openid-configuration")]
    } else {
        vec![
            format!("{origin}/.well-known/oauth-authorization-server{path}"),
            format!("{origin}/.well-known/openid-configuration{path}"),
            format!("{origin}{path}/.well-known/openid-configuration"),
        ]
    }
}

// ---- discovery ----

/// Where and how to sign in to one server.
#[derive(Debug, Clone, PartialEq)]
pub struct AuthServer {
    pub issuer: String,
    pub authorization_endpoint: String,
    pub token_endpoint: String,
    pub registration_endpoint: Option<String>,
    /// What the tokens are for: the server.
    pub resource: String,
    pub scope: Option<String>,
}

fn http() -> ureq::Agent {
    crate::http::builder().timeout_connect(Duration::from_secs(15)).timeout_read(Duration::from_secs(30)).build()
}

fn get_json(url: &str) -> Option<Value> {
    if !secure(url) {
        return None;
    }
    http().get(url).set("Accept", "application/json").call().ok()?.into_json().ok()
}

/// Asks the server to start, with no token. Ok(None): it did not ask for a
/// sign-in. Ok(Some(header)): it answered 401, with its WWW-Authenticate
/// header (empty when it gave none).
pub fn probe(server_url: &str) -> Result<Option<String>, String> {
    let hello = json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {
        "protocolVersion": super::client::PROTOCOL, "capabilities": {},
        "clientInfo": { "name": "rak", "version": env!("CARGO_PKG_VERSION") } } });
    let request = http()
        .post(server_url)
        .set("Content-Type", "application/json")
        .set("Accept", "application/json, text/event-stream")
        .send_string(&hello.to_string());
    match request {
        Ok(_) => Ok(None),
        Err(ureq::Error::Status(401 | 403, response)) => Ok(Some(response.header("WWW-Authenticate").unwrap_or("").to_string())),
        // Some other refusal: discovery may still find a sign-in.
        Err(ureq::Error::Status(_, response)) => Ok(Some(response.header("WWW-Authenticate").unwrap_or("").to_string())),
        Err(ureq::Error::Transport(t)) => Err(format!("could not reach {server_url}: {t}")),
    }
}

/// Pure — unit-tested. The authorization server's metadata, read: both
/// addresses are needed, and over HTTPS. A server that lists its PKCE
/// methods must list S256.
pub fn read_auth_metadata(meta: &Value, issuer: &str) -> Result<(String, String, Option<String>), String> {
    let text = |name: &str| meta[name].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let (Some(authorize), Some(token)) = (text("authorization_endpoint"), text("token_endpoint")) else {
        return Err(format!("{issuer} does not say where to sign in (its metadata has no authorization or token address)"));
    };
    if let Some(methods) = meta["code_challenge_methods_supported"].as_array() {
        if !methods.iter().any(|m| m == "S256") {
            return Err(format!("{issuer} does not offer PKCE with S256, which rak needs for a safe sign-in"));
        }
    }
    let register = text("registration_endpoint");
    for url in [Some(&authorize), Some(&token), register.as_ref()].into_iter().flatten() {
        if !secure(url) {
            return Err(format!("{url} is not HTTPS; rak does not sign in over it"));
        }
    }
    Ok((authorize, token, register))
}

/// Finds where to sign in to the server at `server_url`. `header`: the
/// WWW-Authenticate header of its 401, if it gave one.
pub fn discover(server_url: &str, header: Option<&str>) -> Result<AuthServer, String> {
    let named = header.and_then(|h| challenge_param(h, "resource_metadata")).filter(|u| secure(u));
    let resource_meta = resource_metadata_urls(server_url, named.as_deref())
        .iter()
        .find_map(|url| get_json(url).filter(|m| m["authorization_servers"].as_array().is_some_and(|a| !a.is_empty())));
    let origin = split_origin(server_url).0.to_string();
    let issuer =
        resource_meta.as_ref().and_then(|m| m["authorization_servers"][0].as_str().map(str::to_string)).unwrap_or_else(|| origin.clone());
    let meta = auth_metadata_urls(&issuer).iter().find_map(|url| get_json(url));
    let (authorization_endpoint, token_endpoint, registration_endpoint) = match (&meta, &resource_meta) {
        (Some(meta), _) => read_auth_metadata(meta, &issuer)?,
        (None, None) if secure(&origin) => (format!("{origin}/authorize"), format!("{origin}/token"), Some(format!("{origin}/register"))),
        _ => return Err(format!("could not find how to sign in to {server_url}: {issuer} has no OAuth metadata")),
    };
    let resource = resource_meta.as_ref().and_then(|m| m["resource"].as_str().map(canonical)).unwrap_or_else(|| canonical(server_url));
    let scope = header.and_then(|h| challenge_param(h, "scope")).filter(|s| !s.is_empty()).or_else(|| {
        let listed: Vec<&str> =
            resource_meta.as_ref().and_then(|m| m["scopes_supported"].as_array()).into_iter().flatten().filter_map(Value::as_str).collect();
        (!listed.is_empty()).then(|| listed.join(" "))
    });
    Ok(AuthServer { issuer, authorization_endpoint, token_endpoint, registration_endpoint, resource, scope })
}

// ---- registration, the sign-in address, tokens ----

/// What a registration gives: the client id, and a secret if the server
/// insists on one, with how to send it.
#[derive(Debug, Clone, PartialEq)]
pub struct Registration {
    pub client_id: String,
    pub client_secret: Option<String>,
    pub auth_method: Option<String>,
}

/// Registers rak at the authorization server (RFC 7591), for this callback.
pub fn register(registration_endpoint: &str, redirect_uri: &str) -> Result<Registration, String> {
    let body = json!({
        "client_name": "rak",
        "redirect_uris": [redirect_uri],
        "grant_types": ["authorization_code", "refresh_token"],
        "response_types": ["code"],
        "token_endpoint_auth_method": "none",
    });
    let answer = match http().post(registration_endpoint).set("Accept", "application/json").send_json(body) {
        Ok(response) => response.into_json::<Value>().map_err(|e| format!("unreadable answer from {registration_endpoint}: {e}"))?,
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            let error = read_token_error(&serde_json::from_str(&text).unwrap_or(Value::Null), &crate::text::one_line(&text, 200));
            return Err(format!("{registration_endpoint} refused to register rak ({code}): {}", error.message));
        }
        Err(ureq::Error::Transport(t)) => return Err(format!("could not reach {registration_endpoint}: {t}")),
    };
    read_registration(&answer)
}

/// Pure — unit-tested.
pub fn read_registration(answer: &Value) -> Result<Registration, String> {
    let text = |name: &str| answer[name].as_str().filter(|s| !s.is_empty()).map(str::to_string);
    let client_id = text("client_id").ok_or("the registration answer has no client id")?;
    Ok(Registration { client_id, client_secret: text("client_secret"), auth_method: text("token_endpoint_auth_method") })
}

/// Pure — unit-tested. The address to open in the browser.
pub fn authorize_url(server: &AuthServer, client_id: &str, redirect_uri: &str, state: &str, verifier: &str) -> String {
    let code_challenge = challenge(verifier);
    let mut query: Vec<(&str, &str)> = vec![
        ("response_type", "code"),
        ("client_id", client_id),
        ("redirect_uri", redirect_uri),
        ("state", state),
        ("code_challenge", &code_challenge),
        ("code_challenge_method", "S256"),
        ("resource", &server.resource),
    ];
    if let Some(scope) = &server.scope {
        query.push(("scope", scope));
    }
    let query: Vec<String> = query.iter().map(|(k, v)| format!("{k}={}", percent_encode(v))).collect();
    let joiner = if server.authorization_endpoint.contains('?') { '&' } else { '?' };
    format!("{}{joiner}{}", server.authorization_endpoint, query.join("&"))
}

fn token_request(sign_in: &SignIn, form: &[(&str, &str)]) -> Result<Tokens, TokenError> {
    let url = &sign_in.token_endpoint;
    let mut form: Vec<(&str, &str)> = form.to_vec();
    form.push(("client_id", &sign_in.client_id));
    form.push(("resource", &sign_in.resource));
    let mut request = http().post(url).set("Accept", "application/json");
    if let Some(secret) = &sign_in.client_secret {
        if sign_in.auth_method.as_deref() == Some("client_secret_basic") {
            let pair = format!("{}:{}", percent_encode(&sign_in.client_id), percent_encode(secret));
            request = request.set("Authorization", &format!("Basic {}", crate::text::base64(pair.as_bytes())));
        } else {
            form.push(("client_secret", secret));
        }
    }
    match request.send_form(&form) {
        Ok(response) => {
            let body: Value =
                response.into_json().map_err(|e| TokenError { code: None, message: format!("unreadable answer from {url}: {e}") })?;
            read_tokens(&body)
        }
        Err(ureq::Error::Status(code, response)) => {
            let text = response.into_string().unwrap_or_default();
            let body = serde_json::from_str::<Value>(&text).unwrap_or(Value::Null);
            let mut error = read_token_error(&body, &crate::text::one_line(&text, 300));
            error.message = format!("{url} answered {code}: {}", error.message);
            Err(error)
        }
        Err(ureq::Error::Transport(t)) => Err(TokenError { code: None, message: format!("could not reach {url}: {t}") }),
    }
}

/// The sign-in's code for tokens.
pub fn exchange(sign_in: &SignIn, code: &str, verifier: &str) -> Result<Tokens, TokenError> {
    token_request(
        sign_in,
        &[("grant_type", "authorization_code"), ("code", code), ("code_verifier", verifier), ("redirect_uri", &sign_in.redirect_uri)],
    )
}

fn refresh(sign_in: &SignIn, refresh_token: &str) -> Result<Tokens, TokenError> {
    let mut form = vec![("grant_type", "refresh_token"), ("refresh_token", refresh_token)];
    if let Some(scope) = &sign_in.scope {
        form.push(("scope", scope));
    }
    token_request(sign_in, &form)
}

#[cfg(test)]
pub(crate) mod testing {
    //! A stand-in web server for the sign-in's tests: `answer` gets each
    //! request (method, path with query, headers, body) and gives (status,
    //! content type, extra header lines, body). It runs until the test ends.
    use std::io::{Read, Write};

    pub type Answer = (u16, &'static str, String, String);

    pub fn serve<F>(answer: F) -> String
    where
        F: Fn(&str, &str, &str, &str) -> Answer + Send + 'static,
    {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut seen = Vec::new();
                let mut buffer = [0u8; 4096];
                let (head, body) = loop {
                    let n = stream.read(&mut buffer).unwrap_or(0);
                    seen.extend_from_slice(&buffer[..n]);
                    let text = String::from_utf8_lossy(&seen).to_string();
                    if let Some((head, sent)) = text.split_once("\r\n\r\n") {
                        let length: usize = head
                            .lines()
                            .find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap_or(0)))
                            .unwrap_or(0);
                        if sent.len() >= length || n == 0 {
                            break (head.to_string(), sent.to_string());
                        }
                    } else if n == 0 {
                        break (text, String::new());
                    }
                };
                let mut words = head.lines().next().unwrap_or("").split(' ');
                let (method, path) = (words.next().unwrap_or("").to_string(), words.next().unwrap_or("").to_string());
                let (status, kind, extra, reply) = answer(&method, &path, &head, &body);
                let text = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: {kind}\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                    reply.len()
                );
                let _ = stream.write_all(text.as_bytes());
            }
        });
        base
    }
}

#[cfg(test)]
mod tests {
    use super::testing::serve;
    use super::*;
    use crate::tools::testing::temp_dir;

    #[test]
    fn the_401_header_is_read_for_its_parameters() {
        let header = r#"Bearer realm="OAuth", resource_metadata="https://mcp.canva.com/.well-known/oauth-protected-resource/mcp", error="invalid_token", error_description="Missing or invalid access token""#;
        assert_eq!(
            challenge_param(header, "resource_metadata").as_deref(),
            Some("https://mcp.canva.com/.well-known/oauth-protected-resource/mcp")
        );
        assert_eq!(challenge_param(header, "error_description").as_deref(), Some("Missing or invalid access token"));
        assert_eq!(challenge_param(header, "scope"), None);
        assert_eq!(challenge_param(r#"Bearer scope="a b", x=plain , y="q\"t""#, "x").as_deref(), Some("plain"));
        assert_eq!(challenge_param(r#"Bearer scope="a b", x=plain , y="q\"t""#, "y").as_deref(), Some("q\"t"));
        assert_eq!(challenge_param(r#"Bearer scope="a b""#, "SCOPE").as_deref(), Some("a b"));
        assert_eq!(challenge_param("Bearer", "scope"), None);
        assert_eq!(challenge_param("", "scope"), None);
    }

    #[test]
    fn metadata_is_looked_for_where_the_specifications_say() {
        assert_eq!(
            resource_metadata_urls("https://mcp.canva.com/mcp", None),
            [
                "https://mcp.canva.com/.well-known/oauth-protected-resource/mcp",
                "https://mcp.canva.com/.well-known/oauth-protected-resource"
            ]
        );
        assert_eq!(resource_metadata_urls("https://x.dev/", Some("https://x.dev/.well-known/oauth-protected-resource")).len(), 1);
        assert_eq!(resource_metadata_urls("https://x.dev/a?b=1", Some("https://m"))[0], "https://m");
        assert_eq!(
            auth_metadata_urls("https://mcp.canva.com"),
            ["https://mcp.canva.com/.well-known/oauth-authorization-server", "https://mcp.canva.com/.well-known/openid-configuration"]
        );
        assert_eq!(
            auth_metadata_urls("https://id.example.com/tenant1/"),
            [
                "https://id.example.com/.well-known/oauth-authorization-server/tenant1",
                "https://id.example.com/.well-known/openid-configuration/tenant1",
                "https://id.example.com/tenant1/.well-known/openid-configuration"
            ]
        );
    }

    #[test]
    fn addresses_are_compared_canonically_and_only_safe_ones_carry_a_sign_in() {
        assert_eq!(canonical("HTTPS://MCP.Canva.com/mcp/#x"), "https://mcp.canva.com/mcp");
        assert_eq!(canonical("https://x.dev/"), "https://x.dev");
        assert_eq!(canonical("https://x.dev/A/b"), "https://x.dev/A/b", "the path keeps its case");
        assert!(secure("https://mcp.canva.com/token"));
        assert!(secure("http://127.0.0.1:8080/token") && secure("http://localhost/x") && secure("http://[::1]:9/x"));
        assert!(!secure("http://mcp.canva.com/token"));
        assert!(!secure("http://127.0.0.1.evil.com/x") && !secure("http://localhost@evil.com/x") && !secure("ftp://x"));
    }

    #[test]
    fn auth_metadata_needs_both_addresses_https_and_s256() {
        let canva = json!({ "issuer": "https://mcp.canva.com", "authorization_endpoint": "https://mcp.canva.com/authorize",
            "token_endpoint": "https://mcp.canva.com/token", "registration_endpoint": "https://mcp.canva.com/register",
            "code_challenge_methods_supported": ["plain", "S256"] });
        let (authorize, token, register) = read_auth_metadata(&canva, "https://mcp.canva.com").unwrap();
        assert_eq!((authorize.as_str(), token.as_str()), ("https://mcp.canva.com/authorize", "https://mcp.canva.com/token"));
        assert_eq!(register.as_deref(), Some("https://mcp.canva.com/register"));
        let mut plain_only = canva.clone();
        plain_only["code_challenge_methods_supported"] = json!(["plain"]);
        assert!(read_auth_metadata(&plain_only, "i").unwrap_err().contains("S256"));
        let mut insecure = canva.clone();
        insecure["token_endpoint"] = json!("http://evil.example/token");
        assert!(read_auth_metadata(&insecure, "i").unwrap_err().contains("not HTTPS"));
        assert!(read_auth_metadata(&json!({}), "i").unwrap_err().contains("does not say where to sign in"));
    }

    #[test]
    fn the_sign_in_address_carries_pkce_state_resource_and_scope() {
        let server = AuthServer {
            issuer: "https://a".into(),
            authorization_endpoint: "https://a/authorize".into(),
            token_endpoint: "https://a/token".into(),
            registration_endpoint: None,
            resource: "https://a/mcp".into(),
            scope: Some("design:meta:read profile:read".into()),
        };
        let url = authorize_url(&server, "cid", "http://127.0.0.1:5/auth/callback", "st", "verifier");
        assert!(url.starts_with("https://a/authorize?response_type=code&client_id=cid&"));
        assert!(url.contains("redirect_uri=http%3A%2F%2F127.0.0.1%3A5%2Fauth%2Fcallback"));
        assert!(url.contains("&state=st&") && url.contains("code_challenge_method=S256"));
        assert!(url.contains(&format!("code_challenge={}", challenge("verifier"))));
        assert!(url.contains("resource=https%3A%2F%2Fa%2Fmcp") && url.ends_with("scope=design%3Ameta%3Aread%20profile%3Aread"));
        let with_query = AuthServer { authorization_endpoint: "https://a/auth?tenant=1".into(), scope: None, ..server };
        let url = authorize_url(&with_query, "c", "r", "s", "v");
        assert!(url.starts_with("https://a/auth?tenant=1&response_type=code") && !url.contains("scope="));
    }

    #[test]
    fn a_sign_in_survives_the_file_which_is_owner_only() {
        let dir = temp_dir("mcp-auth");
        let file = dir.join("mcp-auth.json");
        let sign_in = SignIn {
            client_id: "c".into(),
            client_secret: Some("s".into()),
            auth_method: Some("client_secret_post".into()),
            redirect_uri: "http://127.0.0.1:1/auth/callback".into(),
            issuer: "https://a".into(),
            token_endpoint: "https://a/token".into(),
            resource: "https://a/mcp".into(),
            scope: Some("x y".into()),
            access_token: Some("at".into()),
            refresh_token: Some("rt".into()),
            expires_at: 99,
        };
        assert_eq!(SignIn::from_json(&sign_in.to_json()), sign_in);
        assert_eq!(load(&file, "https://a/mcp").unwrap(), None, "no file yet");
        save(&file, "https://A/mcp/", Some(&sign_in)).unwrap();
        save(&file, "https://b/mcp", Some(&SignIn { client_id: "other".into(), ..Default::default() })).unwrap();
        assert_eq!(load(&file, "https://a/mcp").unwrap(), Some(sign_in));
        save(&file, "https://a/mcp", None).unwrap();
        assert_eq!(load(&file, "https://a/mcp").unwrap(), None);
        assert_eq!(load(&file, "https://b/mcp").unwrap().unwrap().client_id, "other", "the others stay");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::write(&file, "not json").unwrap();
        assert!(load(&file, "https://a/mcp").unwrap_err().contains("not readable"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn discovery_follows_the_401_to_the_resource_then_the_auth_server() {
        // One stand-in plays the MCP server, its metadata and its sign-in
        // server; it learns its own address once it is listening.
        let base2 = std::sync::Arc::new(std::sync::OnceLock::<String>::new());
        let seen = base2.clone();
        let server = serve(move |method, path, _, _| {
            let me = seen.get().cloned().unwrap_or_default();
            match (method, path) {
                ("POST", "/mcp") => (
                    401,
                    "application/json",
                    format!("WWW-Authenticate: Bearer resource_metadata=\"{me}/custom-prm\", scope=\"read write\"\r\n"),
                    "{}".into(),
                ),
                ("GET", "/custom-prm") => (
                    200,
                    "application/json",
                    String::new(),
                    json!({ "resource": format!("{me}/mcp"), "authorization_servers": [format!("{me}/tenant")], "scopes_supported": ["a"] })
                        .to_string(),
                ),
                ("GET", "/.well-known/oauth-authorization-server/tenant") => (
                    200,
                    "application/json",
                    String::new(),
                    json!({ "issuer": format!("{me}/tenant"), "authorization_endpoint": format!("{me}/authorize"),
                        "token_endpoint": format!("{me}/token"), "registration_endpoint": format!("{me}/register"),
                        "code_challenge_methods_supported": ["S256"] })
                    .to_string(),
                ),
                _ => (404, "text/plain", String::new(), "no".into()),
            }
        });
        base2.set(server.clone()).unwrap();
        let header = probe(&format!("{server}/mcp")).unwrap().expect("a 401");
        assert!(header.contains("custom-prm"));
        let found = discover(&format!("{server}/mcp"), Some(&header)).unwrap();
        assert_eq!(found.issuer, format!("{server}/tenant"));
        assert_eq!(found.authorization_endpoint, format!("{server}/authorize"));
        assert_eq!(found.registration_endpoint, Some(format!("{server}/register")));
        assert_eq!(found.resource, format!("{server}/mcp"));
        assert_eq!(found.scope.as_deref(), Some("read write"), "the 401's scope wins over the listed ones");

        // No 401 header and no metadata at all: the old defaults, on the server's own address.
        let bare = serve(|_, _, _, _| (404, "text/plain", String::new(), "no".into()));
        let found = discover(&format!("{bare}/mcp"), None).unwrap();
        assert_eq!(
            (found.authorization_endpoint, found.token_endpoint, found.registration_endpoint),
            (format!("{bare}/authorize"), format!("{bare}/token"), Some(format!("{bare}/register")))
        );
        assert_eq!(found.scope, None);
    }

    #[test]
    fn registration_exchange_and_renewal_talk_to_the_auth_server() {
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log = seen.clone();
        let base = serve(move |method, path, head, body| {
            log.lock().unwrap().push(format!("{method} {path}\n{head}\n\n{body}"));
            match path {
                "/register" => (201, "application/json", String::new(), json!({ "client_id": "rak-1" }).to_string()),
                "/token" if body.contains("grant_type=authorization_code") => (
                    200,
                    "application/json",
                    String::new(),
                    json!({ "access_token": "at-1", "refresh_token": "rt-1", "expires_in": 3600 }).to_string(),
                ),
                "/token" if body.contains("refresh_token=rt-1") => {
                    (200, "application/json", String::new(), json!({ "access_token": "at-2", "expires_in": 3600 }).to_string())
                }
                "/token" => (400, "application/json", String::new(), json!({ "error": "invalid_grant" }).to_string()),
                _ => (404, "text/plain", String::new(), String::new()),
            }
        });
        let registration = register(&format!("{base}/register"), "http://127.0.0.1:7/auth/callback").unwrap();
        assert_eq!(registration, Registration { client_id: "rak-1".into(), client_secret: None, auth_method: None });
        let sent = seen.lock().unwrap()[0].clone();
        assert!(sent.contains("\"client_name\":\"rak\"") && sent.contains("http://127.0.0.1:7/auth/callback"));
        assert!(sent.contains("\"token_endpoint_auth_method\":\"none\""));

        let mut sign_in = SignIn {
            client_id: registration.client_id,
            redirect_uri: "http://127.0.0.1:7/auth/callback".into(),
            token_endpoint: format!("{base}/token"),
            resource: "https://a/mcp".into(),
            ..Default::default()
        };
        let tokens = exchange(&sign_in, "the-code", "the-verifier").unwrap();
        let sent = seen.lock().unwrap()[1].clone();
        assert!(sent.contains("code=the-code") && sent.contains("code_verifier=the-verifier") && sent.contains("client_id=rak-1"));
        assert!(sent.contains("resource=https%3A%2F%2Fa%2Fmcp") && !sent.contains("client_secret"));
        sign_in.take(tokens, now());

        // Saved, then nearly ended: the next token is a renewed one, the refresh token kept.
        let dir = temp_dir("mcp-auth-renew");
        let file = dir.join("mcp-auth.json");
        sign_in.expires_at = now() + 10;
        save(&file, "https://a/mcp", Some(&sign_in)).unwrap();
        let token = access_token(&file, "https://a/mcp", None).unwrap().unwrap();
        assert_eq!(token.value, "at-2");
        let kept = load(&file, "https://a/mcp").unwrap().unwrap();
        assert_eq!((kept.access_token.as_deref(), kept.refresh_token.as_deref()), (Some("at-2"), Some("rt-1")));
        // Good for a while: no request is made.
        let before = seen.lock().unwrap().len();
        assert_eq!(access_token(&file, "https://a/mcp", None).unwrap().unwrap().value, "at-2");
        assert_eq!(seen.lock().unwrap().len(), before);
        // A refused token with a refresh token that was revoked: the sign-in has ended, and is cleared.
        let mut revoked = kept.clone();
        revoked.refresh_token = Some("revoked".into());
        save(&file, "https://a/mcp", Some(&revoked)).unwrap();
        assert!(access_token(&file, "https://a/mcp", Some("at-2")).unwrap_err().contains("ended"));
        assert!(!load(&file, "https://a/mcp").unwrap().unwrap().signed_in());
        assert_eq!(access_token(&file, "https://a/mcp", None).unwrap(), None);
        // No entry for an address: no token, and no request.
        assert_eq!(access_token(&file, "https://elsewhere/mcp", None).unwrap(), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_registration_answer_needs_a_client_id() {
        let r = read_registration(&json!({ "client_id": "c", "client_secret": "s", "token_endpoint_auth_method": "client_secret_basic" }))
            .unwrap();
        assert_eq!((r.client_secret.as_deref(), r.auth_method.as_deref()), (Some("s"), Some("client_secret_basic")));
        assert!(read_registration(&json!({})).is_err());
        assert!(sign_in_needed("canva", None).contains("rak mcp login canva"));
        assert!(sign_in_needed("canva", Some("the sign-in has ended")).starts_with("needs a sign-in (the sign-in has ended)"));
    }
}
