//! Well-known MCP servers rak can add by name alone (`rak mcp add canva`), so
//! nobody has to look up an address. Each one was checked when it was added:
//! the web addresses answer 401 with a sign-in rak can register with (the
//! browser opens on adding), and the programs are published npm packages.
//! A table, not a download: it costs nothing until it is asked.

use super::{ServerConfig, Transport};
use std::collections::BTreeMap;

/// (name, what it gives, web address or program).
const KNOWN: &[(&str, &str, Where)] = &[
    ("canva", "your Canva designs", Where::Url("https://mcp.canva.com/mcp")),
    ("chrome-devtools", "a real Chrome browser", Where::Npx("chrome-devtools-mcp@latest")),
    ("linear", "your Linear issues", Where::Url("https://mcp.linear.app/mcp")),
    ("notion", "your Notion pages", Where::Url("https://mcp.notion.com/mcp")),
    ("paypal", "your PayPal business account", Where::Url("https://mcp.paypal.com/mcp")),
    ("playwright", "a browser driven by Playwright", Where::Npx("@playwright/mcp@latest")),
    ("sentry", "your Sentry errors", Where::Url("https://mcp.sentry.dev/mcp")),
];

enum Where {
    Url(&'static str),
    Npx(&'static str),
}

/// Pure — unit-tested. The server rak knows by this name, if any. Case and a
/// trailing " mcp" don't matter: "Canva", "canva-mcp".
pub fn known(name: &str) -> Option<ServerConfig> {
    let wanted = name.trim().to_ascii_lowercase();
    let wanted = wanted.strip_suffix("-mcp").or_else(|| wanted.strip_suffix(" mcp")).unwrap_or(&wanted);
    let (name, _, place) = KNOWN.iter().find(|(n, _, _)| *n == wanted)?;
    let transport = match place {
        Where::Url(url) => Transport::Http { url: url.to_string(), headers: BTreeMap::new() },
        Where::Npx(package) => {
            Transport::Stdio { command: "npx".to_string(), args: vec!["-y".to_string(), package.to_string()], env: BTreeMap::new() }
        }
    };
    Some(ServerConfig { name: name.to_string(), transport, timeout: None })
}

/// The names, for help and for "rak doesn't know that one".
pub fn names() -> Vec<&'static str> {
    KNOWN.iter().map(|(n, _, _)| *n).collect()
}

/// One line per server: "canva  your Canva designs".
pub fn listing() -> String {
    KNOWN.iter().map(|(n, what, _)| format!("  {n:<17}{what}")).collect::<Vec<_>>().join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_known_name_gives_its_server_and_others_give_none() {
        let canva = known("canva").unwrap();
        assert_eq!(canva.name, "canva");
        assert!(matches!(canva.transport, Transport::Http { ref url, .. } if url == "https://mcp.canva.com/mcp"));
        assert_eq!(known("Canva").unwrap().name, "canva");
        assert_eq!(known("canva-mcp").unwrap().name, "canva");
        let chrome = known("chrome-devtools").unwrap();
        assert!(matches!(chrome.transport, Transport::Stdio { ref command, ref args, .. }
            if command == "npx" && args == &["-y", "chrome-devtools-mcp@latest"]));
        assert!(known("files").is_none());
        assert!(known("").is_none());
    }

    #[test]
    fn the_names_are_sorted_and_listed() {
        let names = names();
        let mut sorted = names.clone();
        sorted.sort();
        assert_eq!(names, sorted);
        assert!(listing().contains("canva"));
    }
}
