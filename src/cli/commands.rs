//! The chat's slash commands: what they are called and what they say they do.
//! main.rs runs them.

/// (usage, what it does) — the /help list and the "/" menu, in this order.
pub const HELP: &[(&str, &str)] = &[
    ("/model [name]", "show or switch the model (no name: pick from a list)"),
    ("/models", "list the models the provider offers"),
    ("/provider [name]", "show or switch the provider (no name: list them)"),
    ("/key [provider]", "give or replace an API key (pasted, not shown); no name: pick from a list"),
    ("/effort [level]", "show or switch the reasoning effort (no level: pick from a list)"),
    ("/add-dir [path]", "let the agent read and write in another folder, for this chat"),
    ("/tools", "list the tools the agent can use; /tools remove NAME deletes one of your own"),
    ("/mcp", "the MCP servers and their tools; /mcp add adds one (a name such as canva, its JSON or its page's address); /mcp login NAME signs in to one in your browser"),
    ("/resume", "this folder's saved chats; /resume N picks one up"),
    ("/skills", "pick a skill and type your request (each is a command too: /NAME); /skills list, add URL, remove NAME, off NAME, on NAME"),
    ("/init", "set up this project's notes in rak/ (or bring them up to date)"),
    ("/notes", "the project's rules and its notes in rak/ (project, roadmap, journal)"),
    ("/yes", "toggle auto-approve for edits and shell commands (also turns asking back on after an A)"),
    ("/usage", "tokens and tool calls so far"),
    ("/jobs", "servers started in the background; /jobs stop N (or all) stops them"),
    ("/talk", "who is in this folder's room (a chat started with --talk)"),
    ("/remote", "(experimental) your phone follows this chat through your Telegram bot; /remote off stops it"),
    ("/clear", "start a fresh conversation"),
    ("/help", "this list"),
    ("/exit", "quit (or Ctrl-D)"),
];

/// Every name the chat accepts, aliases included — what the "/" menu must
/// leave alone when Enter is pressed.
pub const KNOWN: &[&str] = &[
    "/help",
    "/?",
    "/model",
    "/m",
    "/models",
    "/provider",
    "/effort",
    "/key",
    "/keys",
    "/add-dir",
    "/tools",
    "/mcp",
    "/skills",
    "/resume",
    "/load",
    "/init",
    "/notes",
    "/yes",
    "/auto",
    "/usage",
    "/cost",
    "/jobs",
    "/talk",
    "/remote",
    "/clear",
    "/reset",
    "/new",
    "/exit",
    "/quit",
    "/q",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_listed_command_is_known() {
        for (usage, _) in HELP {
            let name = usage.split(' ').next().unwrap();
            assert!(KNOWN.contains(&name), "{name} is in /help but the chat would not take it");
        }
    }
}
