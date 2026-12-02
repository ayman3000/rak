//! Several chats on the phone at once, each in its own topic (the bot's
//! Threaded Mode). Telegram hands a bot's messages to one reader only, so one
//! attached chat reads for all and passes each message to the chat whose
//! topic it was written in, through a folder (as talk mode's room does):
//!
//! ```text
//! ~/.config/rak/telegram/
//!   reader                 who reads now, and the next offset; touched while reading
//!   members/<id>.json      one per attached chat: its topic and label; touched while attached
//!   inbox/<id>/<n>.json    messages for that chat, written by the reader
//! ```
//!
//! A reader that stops touching its file (it quit, or was killed) is replaced
//! by the next attached chat within [`STALE`]; the offset it saved means
//! nothing is lost or run twice. Each chat sends its own replies.

use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// A reader or member not touched for this long has gone.
pub const STALE: Duration = Duration::from_secs(45);

/// An attached chat, as its member file says.
#[derive(Debug, Clone, PartialEq)]
pub struct Member {
    pub id: String,
    pub thread: i64,
    pub label: String,
}

/// Where a message from the phone goes.
#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    /// To this member's chat.
    To(String),
    /// Written in the main chat while several chats are attached: the reader
    /// answers with the list of topics.
    Main,
    /// In the topic of a chat that is no longer attached, or nobody attached.
    Gone,
}

/// Pure — unit-tested. The topic an update was written in (a message, or the
/// message a pressed button is under); None for the main chat.
pub fn thread_of(update: &Value) -> Option<i64> {
    let message = update.get("message").or_else(|| update.get("callback_query").map(|q| &q["message"]))?;
    (message["is_topic_message"] == true).then(|| message["message_thread_id"].as_i64()).flatten()
}

/// Pure — unit-tested. Where `update` goes among the attached chats: the
/// chat of its topic; from the main chat, the only chat when there is one.
pub fn route(update: &Value, members: &[Member]) -> Route {
    match thread_of(update) {
        Some(thread) => members.iter().find(|m| m.thread == thread).map_or(Route::Gone, |m| Route::To(m.id.clone())),
        None => match members {
            [] => Route::Gone,
            [only] => Route::To(only.id.clone()),
            _ => Route::Main,
        },
    }
}

/// Pure — unit-tested. What the main chat is told when a message there
/// can't go to one chat: the open topics, with links that open them.
pub fn topics_note(members: &[Member], bot: &str) -> String {
    if members.is_empty() {
        return "No rak chat is following your phone now. Type /remote in a chat at the computer.".to_string();
    }
    let list: Vec<String> = members.iter().map(|m| format!("• {} https://t.me/{bot}/{}", m.label, m.thread)).collect();
    format!("Several rak chats follow your phone. Write inside the topic of the one you mean:\n{}", list.join("\n"))
}

/// The hub's folder in rak's config folder.
pub fn folder(config_dir: &Path) -> PathBuf {
    config_dir.join("telegram")
}

fn fresh(file: &Path) -> bool {
    std::fs::metadata(file)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|at| SystemTime::now().duration_since(at).ok())
        .is_some_and(|age| age < STALE)
}

fn write_private(file: &Path, text: &str) {
    let _ = crate::private_file::write(file, text);
}

/// Says this chat is attached, in `thread`; called again now and then, so
/// it stays fresh.
pub fn join(hub: &Path, member: &Member) {
    let text = json!({ "id": member.id, "thread": member.thread, "label": member.label }).to_string();
    write_private(&hub.join("members").join(format!("{}.json", member.id)), &text);
}

/// This chat left: its member file and its inbox go.
pub fn leave(hub: &Path, id: &str) {
    let _ = std::fs::remove_file(hub.join("members").join(format!("{id}.json")));
    let _ = std::fs::remove_dir_all(hub.join("inbox").join(id));
}

/// The attached chats, stale ones left out (and removed).
pub fn members(hub: &Path) -> Vec<Member> {
    let Ok(entries) = std::fs::read_dir(hub.join("members")) else { return Vec::new() };
    let mut list: Vec<Member> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            if !fresh(&path) {
                let _ = std::fs::remove_file(&path);
                return None;
            }
            let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).ok()?).ok()?;
            Some(Member {
                id: value["id"].as_str()?.to_string(),
                thread: value["thread"].as_i64()?,
                label: value["label"].as_str()?.to_string(),
            })
        })
        .collect();
    list.sort_by(|a, b| a.label.cmp(&b.label));
    list
}

/// The reader now (its id) and the offset it saved; None when nobody reads
/// or the reader went stale.
pub fn reader(hub: &Path) -> Option<(String, i64)> {
    let file = hub.join("reader");
    if !fresh(&file) {
        return None;
    }
    parse_reader(&std::fs::read_to_string(file).ok()?)
}

/// The offset the last reader saved, fresh or not: where a new reader goes on.
pub fn saved_offset(hub: &Path) -> Option<i64> {
    parse_reader(&std::fs::read_to_string(hub.join("reader")).ok()?).map(|(_, offset)| offset)
}

/// Pure — unit-tested.
fn parse_reader(text: &str) -> Option<(String, i64)> {
    let mut lines = text.lines();
    let id = lines.next()?.trim().to_string();
    let offset = lines.next()?.trim().parse().ok()?;
    (!id.is_empty()).then_some((id, offset))
}

/// Becomes the reader, or says it still is, with the next offset.
pub fn read_as(hub: &Path, id: &str, offset: i64) {
    write_private(&hub.join("reader"), &format!("{id}\n{offset}\n"));
}

/// Stops reading, when this chat is the reader: the next chat takes over at once.
pub fn stop_reading(hub: &Path, id: &str) {
    let file = hub.join("reader");
    if parse_reader(&std::fs::read_to_string(&file).unwrap_or_default()).is_some_and(|(reader, _)| reader == id) {
        // Kept, but made stale, so the offset stays for the next reader.
        let _ = std::fs::File::options().write(true).open(&file).and_then(|f| f.set_modified(SystemTime::UNIX_EPOCH));
    }
}

/// Puts an update in a member's inbox.
pub fn deliver(hub: &Path, to: &str, update: &Value) {
    let n = update["update_id"].as_i64().unwrap_or(0);
    write_private(&hub.join("inbox").join(to).join(format!("{n:012}.json")), &update.to_string());
}

/// Takes the updates waiting in this chat's inbox, oldest first.
pub fn take(hub: &Path, id: &str) -> Vec<Value> {
    let Ok(entries) = std::fs::read_dir(hub.join("inbox").join(id)) else { return Vec::new() };
    let mut files: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
    files.sort();
    files
        .into_iter()
        .filter_map(|file| {
            let text = std::fs::read_to_string(&file).ok();
            let _ = std::fs::remove_file(&file);
            serde_json::from_str(&text?).ok()
        })
        .collect()
}

/// The topic each folder had, so `/remote` there again uses the same one.
pub fn remembered_topic(hub: &Path, folder: &str) -> Option<i64> {
    let value: Value = serde_json::from_str(&std::fs::read_to_string(hub.join("topics.json")).ok()?).ok()?;
    value[folder].as_i64()
}

pub fn remember_topic(hub: &Path, folder: &str, thread: i64) {
    let file = hub.join("topics.json");
    let mut value: Value = std::fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}));
    value[folder] = json!(thread);
    write_private(&file, &value.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(id: &str, thread: i64) -> Member {
        Member { id: id.into(), thread, label: format!("{id} (main)") }
    }

    fn text(thread: Option<i64>) -> Value {
        match thread {
            Some(t) => json!({ "update_id": 1, "message": { "text": "hi", "message_thread_id": t, "is_topic_message": true } }),
            None => json!({ "update_id": 1, "message": { "text": "hi" } }),
        }
    }

    #[test]
    fn a_message_goes_to_the_chat_of_its_topic() {
        let members = [member("api", 10), member("web", 20)];
        assert_eq!(route(&text(Some(20)), &members), Route::To("web".into()));
        assert_eq!(route(&text(Some(99)), &members), Route::Gone, "an ended chat's topic");
        let press = json!({ "callback_query": { "data": "q1:y", "message": { "message_thread_id": 10, "is_topic_message": true } } });
        assert_eq!(route(&press, &members), Route::To("api".into()), "a button goes where its question is");
        // A thread id that isn't a topic (a reply) counts as the main chat.
        let reply = json!({ "message": { "text": "hi", "message_thread_id": 10 } });
        assert_eq!(thread_of(&reply), None);
    }

    #[test]
    fn the_main_chat_reaches_the_only_chat_and_lists_topics_when_there_are_several() {
        assert_eq!(route(&text(None), &[member("api", 10)]), Route::To("api".into()));
        assert_eq!(route(&text(None), &[member("api", 10), member("web", 20)]), Route::Main);
        assert_eq!(route(&text(None), &[]), Route::Gone);
        let note = topics_note(&[member("api", 10), member("web", 20)], "my_bot");
        assert!(note.contains("• api (main) https://t.me/my_bot/10\n• web (main) https://t.me/my_bot/20"));
    }

    #[test]
    fn members_readers_and_inboxes_live_in_files_and_a_stale_reader_is_replaced() {
        let hub = std::env::temp_dir().join(format!("rak-hub-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&hub);
        join(&hub, &member("api", 10));
        join(&hub, &member("web", 20));
        assert_eq!(members(&hub).len(), 2);
        assert_eq!(reader(&hub), None);
        read_as(&hub, "api", 42);
        assert_eq!(reader(&hub), Some(("api".into(), 42)));
        stop_reading(&hub, "web");
        assert!(reader(&hub).is_some(), "only the reader itself stops reading");
        stop_reading(&hub, "api");
        assert_eq!(reader(&hub), None, "stale: the next chat takes over");
        assert_eq!(saved_offset(&hub), Some(42), "and goes on from where it stopped");
        deliver(&hub, "web", &json!({ "update_id": 7, "message": { "text": "b" } }));
        deliver(&hub, "web", &json!({ "update_id": 5, "message": { "text": "a" } }));
        let got: Vec<String> = take(&hub, "web").iter().map(|u| u["message"]["text"].as_str().unwrap().to_string()).collect();
        assert_eq!(got, ["a", "b"], "oldest first");
        assert!(take(&hub, "web").is_empty(), "taken once");
        leave(&hub, "web");
        assert_eq!(members(&hub), [member("api", 10)]);
        remember_topic(&hub, "/p/api", 10);
        assert_eq!(remembered_topic(&hub, "/p/api"), Some(10));
        assert_eq!(remembered_topic(&hub, "/p/web"), None);
        let _ = std::fs::remove_dir_all(&hub);
    }
}
