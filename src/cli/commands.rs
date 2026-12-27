//! The chat's slash commands: what they are called and what they say they do.
//! main.rs runs them.

/// (usage, what it does) — the /help list and the "/" menu, in this order.
/// Each fits a menu row at 80 columns; the rest is in [`MORE`].
pub const HELP: &[(&str, &str)] = &[
    ("/model [name]", "show or switch the model"),
    ("/models", "list the models the provider offers"),
    ("/provider [name]", "show or switch the provider"),
    ("/key [provider]", "give or replace an API key"),
    ("/effort [level]", "show or switch the reasoning effort"),
    ("/settings", "change rak's settings for every chat"),
    ("/add-dir [path]", "let the agent work in another folder too"),
    ("/tools", "the tools the agent can use"),
    ("/mcp", "the MCP servers and their tools"),
    ("/resume", "this folder's saved chats"),
    ("/skills", "pick a skill, then type your request"),
    ("/init", "set up this project's notes in rak/"),
    ("/notes", "the project's rules and notes"),
    ("/me", "your profile, so answers fit you"),
    ("/yes", "turn auto-approve on or off"),
    ("/usage", "tokens and tool calls so far"),
    ("/jobs", "servers started in the background"),
    ("/helpers", "helpers working in the background"),
    ("/undo", "take back the files the last request changed"),
    ("/mic", "speak a request: it lands in the prompt to check"),
    ("/engines", "video and other engines, kept once for every project"),
    ("/talk", "who is in this folder's room"),
    ("/remote", "your phone follows this chat"),
    ("/goal [what]", "work until rak's own checks say it is reached"),
    ("/brainstorm [on]", "another model weighs in on decisions"),
    ("/clear", "start a fresh conversation"),
    ("/help", "this list"),
    ("/exit", "quit (or Ctrl-D)"),
];

/// The rest of a command's help: how to use it, with an example. Shown under
/// the "/" menu for the selected command, and in /help. Plain constants, so
/// nothing is built while rak starts.
const MORE: &[(&str, &str)] = &[
    ("/model", "No name: pick from a list. /model NAME switches at once. Also /m."),
    ("/provider", "No name: list them. /provider ollama switches."),
    ("/key", "Pasted, not shown. No name: pick from a list. /key openai"),
    ("/effort", "No level: pick from a list. /effort high"),
    ("/settings", "Pick one from the list and change it; kept in ~/.config/rak/.env. Also rak settings."),
    ("/add-dir", "It may read and write there, for this chat only. /add-dir ../shared"),
    ("/tools", "/tools remove NAME deletes one of your own."),
    ("/mcp", "/mcp add canva (a name, its JSON or its page's address) · /mcp login NAME signs in in your browser"),
    ("/resume", "/resume N picks one up. Also /load."),
    ("/skills", "Each skill is a command too: /NAME. /skills list · add URL · remove NAME · off NAME · on NAME"),
    ("/init", "Run it again to bring the notes up to date."),
    ("/notes", "From rak/: project, roadmap, journal."),
    ("/me", "Kept in ~/.config/rak/user.md. /me edit asks 5 short questions · /me forget deletes it"),
    ("/yes", "On: edits and commands run without asking. Also turns asking back on after an A. Also /auto."),
    ("/usage", "Also /cost."),
    ("/jobs", "/jobs stop N (or all) stops them."),
    ("/helpers", "/helpers stop N (or all) stops them."),
    ("/mic", "Enter ends the recording, Esc drops it. Needs ffmpeg (or sox) and GROQ_API_KEY, OPENAI_API_KEY or RAK_STT_COMMAND."),
    ("/engines", "Pick one, then say what to make: a video (Remotion) or a PDF (Typst). Each is downloaded once, after asking. /engines install|update|remove NAME"),
    ("/undo", "Again for the request before. What commands changed stays; a file changed since is left alone."),
    ("/talk", "For a chat started with rak --talk."),
    ("/goal", "/goal build what PLAN.md describes: you agree to the checks once, then it works until they pass. /goal go on · /goal stop"),
    ("/brainstorm", "/brainstorm on kimi k2.6: at real decision points the chat's model asks it first, for this conversation. /brainstorm off stops it."),
    ("/remote", "Through your Telegram bot (rak telegram setup first). /remote off stops it."),
    ("/clear", "Also /reset and /new."),
    ("/help", "Also /?."),
    ("/exit", "Also /quit and /q."),
];

/// The rest of `name`'s help, if it has more than its one line.
pub fn more(name: &str) -> Option<&'static str> {
    MORE.iter().find(|(n, _)| *n == name).map(|(_, more)| *more)
}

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
    "/settings",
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
    "/me",
    "/yes",
    "/auto",
    "/usage",
    "/cost",
    "/jobs",
    "/helpers",
    "/undo",
    "/mic",
    "/engines",
    "/talk",
    "/remote",
    "/goal",
    "/brainstorm",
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

    #[test]
    fn every_hint_fits_a_menu_row_at_80_columns_and_more_is_for_listed_commands() {
        for (usage, about) in HELP {
            // "❯ " + the widest usage (16) + 2 spaces + the hint, one short of 80.
            assert!(2 + 16 + 2 + about.chars().count() < 80, "{usage}: the hint is too long for 80 columns");
        }
        for (name, _) in MORE {
            assert!(HELP.iter().any(|(usage, _)| usage.split(' ').next() == Some(name)), "{name} is not in HELP");
        }
        assert!(more("/mcp").unwrap().contains("/mcp add"));
        assert_eq!(more("/models"), None);
    }
}
