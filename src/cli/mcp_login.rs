//! `rak mcp login NAME`, `/mcp login NAME` and `rak mcp logout NAME`: a
//! browser sign-in for an MCP server at a web address that asks for one
//! (Canva, say). The rules are in src/mcp/oauth.rs; this file is the
//! terminal: the browser, the callback on 127.0.0.1, what is said.

use super::login::{open_browser, wait_for_callback, PATH};
use super::style::{paint, Style};
use rak::chatgpt::auth::random_token;
use rak::mcp::{oauth, ServerConfig, Transport};
use std::net::TcpListener;

/// The server's address, or why it has no browser sign-in.
fn address(server: &ServerConfig) -> Result<&str, String> {
    match &server.transport {
        Transport::Http { url, headers } => {
            if headers.keys().any(|k| k.eq_ignore_ascii_case("authorization")) {
                return Err(format!(
                    "{} sends its own Authorization header (in mcp.json); remove that header to sign in in the browser instead",
                    server.name
                ));
            }
            Ok(url)
        }
        Transport::Stdio { .. } => {
            Err(format!("{} is a program on this computer, not a web address: it has no sign-in (keys go in --env)", server.name))
        }
    }
}

fn auth_file() -> Result<std::path::PathBuf, String> {
    oauth::file().ok_or_else(|| "no home folder to keep a sign-in in".to_string())
}

/// Signs in to `server` in the browser and keeps the tokens. Ok(false): the
/// server did not ask for a sign-in, so nothing was done. `stopped`: the
/// person gave up (Ctrl-C in a chat).
pub fn sign_in(server: &ServerConfig, color: bool, stopped: &dyn Fn() -> bool) -> Result<bool, String> {
    if cfg!(windows) {
        return Err("signing in to an MCP server is for Linux and macOS for now".to_string());
    }
    let url = address(server)?;
    let file = auth_file()?;
    let name = &server.name;
    let Some(header) = oauth::probe(url)? else {
        // It may still want a sign-in once a token is gone; but it answered.
        return Ok(false);
    };
    let found = oauth::discover(url, Some(&header).filter(|h| !h.is_empty()).map(String::as_str))?;

    // The registration from an earlier sign-in is used again when it is for
    // the same sign-in server and its callback port is free; else rak registers anew.
    let saved = oauth::load(&file, url).unwrap_or(None);
    let reuse = saved.filter(|s| s.issuer == found.issuer && !s.client_id.is_empty()).and_then(|s| {
        let port = port_of(&s.redirect_uri)?;
        Some((TcpListener::bind(("127.0.0.1", port)).ok()?, s))
    });
    let (listener, mut kept) = match reuse {
        Some((listener, s)) => (listener, s),
        None => {
            let Some(register_at) = found.registration_endpoint.as_deref() else {
                return Err(format!(
                    "{name}'s sign-in server ({}) does not let rak register itself. If the server's page gives you a key, \
                     add it with: rak mcp add {name} --url {url} -H 'Authorization: Bearer KEY'",
                    found.issuer
                ));
            };
            let listener =
                TcpListener::bind(("127.0.0.1", 0)).map_err(|e| format!("could not listen on 127.0.0.1 for the browser's answer: {e}"))?;
            let port = listener.local_addr().map_err(|e| e.to_string())?.port();
            let redirect_uri = format!("http://127.0.0.1:{port}{PATH}");
            let registration = oauth::register(register_at, &redirect_uri)?;
            let kept = oauth::SignIn {
                client_id: registration.client_id,
                client_secret: registration.client_secret,
                auth_method: registration.auth_method,
                redirect_uri,
                ..Default::default()
            };
            (listener, kept)
        }
    };
    kept.issuer = found.issuer.clone();
    kept.token_endpoint = found.token_endpoint.clone();
    kept.resource = found.resource.clone();
    kept.scope = found.scope.clone();

    let (state, verifier) = (random_token(), random_token());
    let address = oauth::authorize_url(&found, &kept.client_id, &kept.redirect_uri, &state, &verifier);
    println!("{}", paint(color, Style::Bold, &format!("Sign in to {name}")));
    println!("Your browser opens at {}. Sign in there and allow rak.", host_of(&found.authorization_endpoint));
    println!("{}", paint(color, Style::Dim, &format!("If it does not open, go to:\n{address}")));
    open_browser(&address);
    println!("{}", paint(color, Style::Dim, "Waiting for the browser… (Ctrl-C to stop)"));
    let callback = wait_for_callback(&listener, &state, &format!("rak mcp login {name}"), stopped)?;
    let tokens = oauth::exchange(&kept, &callback.code, &verifier)
        .map_err(|e| format!("{name} did not complete the sign-in: {}. Run `rak mcp login {name}` again", e.message))?;
    kept.take(tokens, rak::chatgpt::auth::now());
    oauth::save(&file, url, Some(&kept))?;
    Ok(true)
}

/// Pure — unit-tested. The port of a callback address.
pub fn port_of(redirect_uri: &str) -> Option<u16> {
    let rest = redirect_uri.strip_prefix("http://127.0.0.1:")?;
    rest.split('/').next()?.parse().ok()
}

/// Pure — unit-tested. "mcp.canva.com" from "https://mcp.canva.com/authorize".
pub fn host_of(url: &str) -> &str {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    rest.split(['/', '?', '#']).next().unwrap_or(rest)
}

/// Forgets the sign-in to `server` here. The server may keep its side until
/// the token ends; its own settings page can end it sooner.
pub fn sign_out(server: &ServerConfig) -> Result<String, String> {
    let url = address(server)?;
    let file = auth_file()?;
    if oauth::load(&file, url)?.is_none() {
        return Ok(format!("Not signed in to {}; nothing to do.", server.name));
    }
    oauth::save(&file, url, None)?;
    Ok(format!("Signed out of {}: rak removed its tokens for it.", server.name))
}

/// Forgets any sign-in for the server at `url` (it was removed from the list).
pub fn forget(url: &str) {
    if let Ok(file) = auth_file() {
        if oauth::load(&file, url).ok().flatten().is_some() {
            let _ = oauth::save(&file, url, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    #[test]
    fn the_callback_port_and_the_sign_in_host_are_read() {
        assert_eq!(port_of("http://127.0.0.1:53682/auth/callback"), Some(53682));
        assert_eq!(port_of("http://localhost:5/auth/callback"), None);
        assert_eq!(port_of(""), None);
        assert_eq!(host_of("https://mcp.canva.com/authorize?x=1"), "mcp.canva.com");
        assert_eq!(host_of("mcp.canva.com"), "mcp.canva.com");
    }

    #[test]
    fn only_a_web_server_without_its_own_key_has_a_browser_sign_in() {
        let web = |headers: BTreeMap<String, String>| ServerConfig {
            name: "canva".into(),
            transport: Transport::Http { url: "https://mcp.canva.com/mcp".into(), headers },
            timeout: None,
        };
        assert_eq!(address(&web(BTreeMap::new())).unwrap(), "https://mcp.canva.com/mcp");
        let keyed = web(BTreeMap::from([("authorization".to_string(), "Bearer k".to_string())]));
        assert!(address(&keyed).unwrap_err().contains("remove that header"));
        let program = ServerConfig {
            name: "files".into(),
            transport: Transport::Stdio { command: "npx".into(), args: vec![], env: BTreeMap::new() },
            timeout: None,
        };
        assert!(address(&program).unwrap_err().contains("no sign-in"));
    }
}
