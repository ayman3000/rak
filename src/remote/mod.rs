//! Remote use: carrying on a chat from a phone through a Telegram bot.
//!
//! The library side: the Bot API calls (telegram.rs), Markdown to Telegram's
//! HTML and splitting long replies (format.rs), the pairing file, and the
//! pure rules for what an update from Telegram means. The chat side (attach,
//! questions on both sides, the queue) is in src/cli/remote.rs.
//!
//! The safety rules, kept here where they are tested:
//! - only the paired account counts, by its numeric user id, for messages and
//!   for button presses alike; a missing pairing refuses everyone;
//! - only a private chat with the bot counts, never a group;
//! - only a button pressed for the question that is waiting answers it, and
//!   typed text never approves anything.

pub mod format;
pub mod hub;
pub mod telegram;

use serde_json::{json, Value};
use std::path::Path;

/// The pairing file in rak's config folder: which Telegram account may use
/// rak, and through which bot.
pub const PAIRING_FILE: &str = "telegram.json";

/// Who rak answers, and the bot it answers through.
#[derive(Debug, Clone, PartialEq)]
pub struct Pairing {
    /// The person's numeric Telegram user id (a username can change hands).
    pub user_id: i64,
    pub name: String,
    /// The bot's own id, from its token: a token for another bot is refused.
    pub bot_id: i64,
    pub bot_username: String,
}

impl Pairing {
    /// None when the file is missing, unreadable or incomplete: then rak
    /// answers nobody.
    pub fn load(file: &Path) -> Option<Pairing> {
        let value: Value = serde_json::from_str(&std::fs::read_to_string(file).ok()?).ok()?;
        Some(Pairing {
            user_id: value["user_id"].as_i64().filter(|id| *id > 0)?,
            name: value["name"].as_str().unwrap_or("").to_string(),
            bot_id: value["bot_id"].as_i64().filter(|id| *id > 0)?,
            bot_username: value["bot_username"].as_str().unwrap_or("").to_string(),
        })
    }

    /// Readable by its owner only.
    pub fn save(&self, file: &Path) -> std::io::Result<()> {
        let text = json!({ "user_id": self.user_id, "name": self.name, "bot_id": self.bot_id, "bot_username": self.bot_username });
        crate::private_file::write(file, &format!("{text:#}\n"))
    }
}

/// What one update from Telegram means for rak.
#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    /// Text the paired person typed in the private chat.
    Text(String),
    /// A button the paired person pressed: its data, and the id Telegram
    /// wants answered (so the button stops spinning).
    Button { data: String, callback_id: String },
    /// Anyone else, or a group: ignored, and logged by id only.
    Stranger { user_id: i64, chat_id: i64 },
    /// Nothing rak uses (an edit, a sticker, a photo for now).
    Other,
}

/// Pure — unit-tested. What `update` means, given the paired user id.
pub fn incoming(update: &Value, owner: i64) -> Incoming {
    if let Some(message) = update.get("message") {
        let from = message["from"]["id"].as_i64().unwrap_or(0);
        let chat = &message["chat"];
        let private = chat["type"].as_str() == Some("private") && chat["id"].as_i64() == Some(from);
        if from != owner || !private || owner <= 0 {
            return Incoming::Stranger { user_id: from, chat_id: chat["id"].as_i64().unwrap_or(0) };
        }
        return match message["text"].as_str() {
            Some(text) if !text.trim().is_empty() => Incoming::Text(text.trim().to_string()),
            _ => Incoming::Other,
        };
    }
    if let Some(query) = update.get("callback_query") {
        let from = query["from"]["id"].as_i64().unwrap_or(0);
        let chat = &query["message"]["chat"];
        let private = chat["type"].as_str() == Some("private") && chat["id"].as_i64() == Some(from);
        if from != owner || !private || owner <= 0 {
            return Incoming::Stranger { user_id: from, chat_id: chat["id"].as_i64().unwrap_or(0) };
        }
        return Incoming::Button {
            data: query["data"].as_str().unwrap_or("").to_string(),
            callback_id: query["id"].as_str().unwrap_or("").to_string(),
        };
    }
    Incoming::Other
}

/// An answer to an approval question, from a button.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Choice {
    Yes,
    AlwaysTool,
    No,
}

/// The buttons under question `id`: (label, data).
pub fn buttons(id: u64) -> Vec<(String, String)> {
    vec![
        ("Yes".to_string(), format!("q{id}:y")),
        ("Always for this tool".to_string(), format!("q{id}:a")),
        ("No".to_string(), format!("q{id}:n")),
    ]
}

/// Pure — unit-tested. The choice a button's data makes for question
/// `waiting`; None for any other question's button, or anything else.
pub fn choice(data: &str, waiting: u64) -> Option<Choice> {
    let (id, pick) = data.strip_prefix('q')?.split_once(':')?;
    if id.parse::<u64>().ok()? != waiting {
        return None;
    }
    match pick {
        "y" => Some(Choice::Yes),
        "a" => Some(Choice::AlwaysTool),
        "n" => Some(Choice::No),
        _ => None,
    }
}

/// A command typed on the phone.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PhoneCommand {
    Stop,
    New,
    Status,
    Ask,
    Help,
    /// `/start`, which Telegram sends when a chat with the bot opens.
    Start,
    Unknown,
}

/// The phone's commands, as Telegram's "/" menu lists them.
pub const COMMANDS: &[(&str, &str)] = &[
    ("stop", "Stop the running request"),
    ("new", "Start a fresh conversation"),
    ("status", "Folder, model, and what runs without asking"),
    ("ask", "Ask again before every edit and command"),
    ("help", "The commands and how approvals work"),
];

/// Pure — unit-tested. The command `text` is, if it starts with "/":
/// `/stop`, `/stop@my_bot` and `/STOP` alike.
pub fn phone_command(text: &str) -> Option<PhoneCommand> {
    let word = text.trim().strip_prefix('/')?.split_whitespace().next().unwrap_or("");
    let word = word.split('@').next().unwrap_or("").to_ascii_lowercase();
    Some(match word.as_str() {
        "stop" => PhoneCommand::Stop,
        "new" | "clear" => PhoneCommand::New,
        "status" => PhoneCommand::Status,
        "ask" => PhoneCommand::Ask,
        "help" => PhoneCommand::Help,
        "start" => PhoneCommand::Start,
        _ => PhoneCommand::Unknown,
    })
}

/// What `/help` says on the phone.
pub const HELP: &str = "This chat follows a rak session on your computer.\n\n\
    Type a request as you would in the chat. Before an edit or a command, rak asks here and at the computer; \
    the first answer counts. A No stops the request. Typed text never approves anything: use the buttons.\n\n\
    /stop stops the running request\n/new starts a fresh conversation\n/status shows the folder and model\n\
    /ask asks again before every edit and command\n\n\
    Type /remote off in the chat at the computer to stop following it.";

/// Pure — unit-tested. `text` with the bot token replaced, so no error or
/// log line ever shows it (Telegram puts it in every address).
pub fn redact(text: &str, token: &str) -> String {
    let mut out = if token.len() >= 8 { text.replace(token, "<token>") } else { text.to_string() };
    // The part after the colon is the secret; a message may quote it alone.
    if let Some((_, secret)) = token.split_once(':').filter(|(_, s)| s.len() >= 8) {
        out = out.replace(secret, "<token>");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(from: i64, chat: i64, kind: &str, text: &str) -> Value {
        json!({ "update_id": 1, "message": { "from": { "id": from }, "chat": { "id": chat, "type": kind }, "text": text } })
    }

    fn press(from: i64, chat: i64, kind: &str, data: &str) -> Value {
        json!({ "update_id": 2, "callback_query": { "id": "cb1", "from": { "id": from }, "data": data,
            "message": { "chat": { "id": chat, "type": kind } } } })
    }

    #[test]
    fn only_the_paired_person_in_a_private_chat_counts_for_messages_and_buttons_alike() {
        assert_eq!(incoming(&message(42, 42, "private", " fix the tests "), 42), Incoming::Text("fix the tests".into()));
        assert_eq!(incoming(&message(7, 7, "private", "hi"), 42), Incoming::Stranger { user_id: 7, chat_id: 7 });
        // The paired person, but in a group: ignored.
        assert_eq!(incoming(&message(42, -100, "supergroup", "hi"), 42), Incoming::Stranger { user_id: 42, chat_id: -100 });
        assert_eq!(incoming(&press(42, 42, "private", "q3:y"), 42), Incoming::Button { data: "q3:y".into(), callback_id: "cb1".into() });
        // Someone else's press on a forwarded question, or a press in a group.
        assert!(matches!(incoming(&press(7, 7, "private", "q3:y"), 42), Incoming::Stranger { .. }));
        assert!(matches!(incoming(&press(42, -5, "group", "q3:y"), 42), Incoming::Stranger { .. }));
        // No pairing (owner 0): nobody counts.
        assert!(matches!(incoming(&message(0, 0, "private", "hi"), 0), Incoming::Stranger { .. }));
        assert_eq!(incoming(&json!({ "update_id": 3, "edited_message": {} }), 42), Incoming::Other);
    }

    #[test]
    fn only_a_button_of_the_waiting_question_answers_it() {
        assert_eq!(choice("q7:y", 7), Some(Choice::Yes));
        assert_eq!(choice("q7:a", 7), Some(Choice::AlwaysTool));
        assert_eq!(choice("q7:n", 7), Some(Choice::No));
        assert_eq!(choice("q6:y", 7), None, "an older question's button");
        for junk in ["yes", "q7", "q7:A", "7:y", "qx:y", ""] {
            assert_eq!(choice(junk, 7), None, "{junk}");
        }
        assert_eq!(buttons(7).iter().map(|(_, data)| data.as_str()).collect::<Vec<_>>(), ["q7:y", "q7:a", "q7:n"]);
        // No "everything" button.
        assert!(buttons(7).iter().all(|(label, _)| !label.to_lowercase().contains("everything")));
    }

    #[test]
    fn phone_commands_are_read_with_or_without_the_bot_name() {
        assert_eq!(phone_command("/stop"), Some(PhoneCommand::Stop));
        assert_eq!(phone_command("/STOP@rak_bot"), Some(PhoneCommand::Stop));
        assert_eq!(phone_command("/new"), Some(PhoneCommand::New));
        assert_eq!(phone_command("/exit"), Some(PhoneCommand::Unknown));
        assert_eq!(phone_command("stop"), None, "plain words are a request");
    }

    #[test]
    fn the_token_never_shows_in_an_error() {
        let token = "123456:AAH-secretpart_xyz";
        let error = "https://api.telegram.org/bot123456:AAH-secretpart_xyz/getUpdates: Connection refused";
        assert_eq!(redact(error, token), "https://api.telegram.org/bot<token>/getUpdates: Connection refused");
        assert_eq!(redact("bad AAH-secretpart_xyz", token), "bad <token>");
    }

    #[test]
    fn a_pairing_is_kept_owner_only_and_a_broken_one_refuses_everyone() {
        let folder = std::env::temp_dir().join(format!("rak-pairing-{}", std::process::id()));
        let file = folder.join(PAIRING_FILE);
        let paired = Pairing { user_id: 42, name: "Ayman".into(), bot_id: 99, bot_username: "rak_bot".into() };
        paired.save(&file).unwrap();
        assert_eq!(Pairing::load(&file), Some(paired));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
        }
        std::fs::write(&file, "{\"user_id\": \"42\"}").unwrap();
        assert_eq!(Pairing::load(&file), None);
        assert_eq!(Pairing::load(&folder.join("missing.json")), None);
        let _ = std::fs::remove_dir_all(folder);
    }
}
