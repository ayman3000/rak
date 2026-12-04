//! The Telegram Bot API calls rak makes: a few JSON requests over HTTPS
//! (https://core.telegram.org/bots/api). rak only asks; nothing listens: new
//! messages come by long polling, with no webhook and no open port.
//!
//! The token is part of every address, so every error this returns has it
//! replaced with `<token>` (see `super::redact`).

use serde_json::{json, Value};
use std::time::Duration;

const API: &str = "https://api.telegram.org";

/// Seconds a long poll waits for new messages. The read timeout is longer.
pub const POLL_SECONDS: u64 = 10;

/// A failed call: Telegram's own error code (409 when another program reads
/// this bot's updates), or 0 when Telegram was not reached.
#[derive(Debug, Clone, PartialEq)]
pub struct Failed {
    pub code: u16,
    pub text: String,
}

impl std::fmt::Display for Failed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.text)
    }
}

#[derive(Clone)]
pub struct Telegram {
    token: String,
    agent: ureq::Agent,
    base: String,
}

impl Telegram {
    pub fn new(token: &str) -> Telegram {
        Telegram::with_base(token, API)
    }

    /// For tests: another address than Telegram's.
    pub fn with_base(token: &str, base: &str) -> Telegram {
        let agent = crate::http::builder()
            .timeout_connect(Duration::from_secs(10))
            .timeout_read(Duration::from_secs(POLL_SECONDS + 20))
            .timeout_write(Duration::from_secs(20))
            .build();
        Telegram { token: token.trim().to_string(), agent, base: base.trim_end_matches('/').to_string() }
    }

    pub fn redact(&self, text: &str) -> String {
        super::redact(text, &self.token)
    }

    /// One API call; Telegram's `result` on success.
    pub fn call(&self, method: &str, body: Value) -> Result<Value, Failed> {
        let url = format!("{}/bot{}/{method}", self.base, self.token);
        self.answer(self.agent.post(&url).send_json(body))
    }

    /// A file the person sent, by Telegram's id for it: its bytes, at most
    /// `limit` of them.
    pub fn download(&self, file_id: &str, limit: u64) -> Result<Vec<u8>, Failed> {
        let file = self.call("getFile", json!({ "file_id": file_id }))?;
        let Some(path) = file["file_path"].as_str() else {
            return Err(Failed { code: 0, text: "Telegram gave no file to download (bots get files up to 20 MB)".into() });
        };
        let url = format!("{}/file/bot{}/{path}", self.base, self.token);
        let failed = |why: String| Failed { code: 0, text: self.redact(&format!("The file could not be downloaded: {why}")) };
        let response = self.agent.get(&url).timeout(Duration::from_secs(120)).call().map_err(|e| failed(e.to_string()))?;
        let mut bytes = Vec::new();
        use std::io::Read;
        response.into_reader().take(limit + 1).read_to_end(&mut bytes).map_err(|e| failed(e.to_string()))?;
        if bytes.len() as u64 > limit {
            return Err(failed(format!("it is bigger than {} MB", limit / 1024 / 1024)));
        }
        Ok(bytes)
    }

    /// Sends a file to `chat` (inside topic `thread`), with a caption.
    pub fn send_file(&self, chat: i64, thread: Option<i64>, name: &str, bytes: &[u8], caption: &str) -> Result<(), Failed> {
        let boundary = format!("rak{:x}", crate::sessions::now_seconds() ^ bytes.len() as u64);
        let mut fields = vec![("chat_id", chat.to_string()), ("caption", caption.to_string())];
        if let Some(thread) = thread {
            fields.push(("message_thread_id", thread.to_string()));
        }
        let body = multipart(&boundary, &fields, "document", name, bytes);
        let url = format!("{}/bot{}/sendDocument", self.base, self.token);
        let request = self
            .agent
            .post(&url)
            .timeout(Duration::from_secs(300))
            .set("Content-Type", &format!("multipart/form-data; boundary={boundary}"));
        self.answer(request.send_bytes(&body)).map(|_| ())
    }

    fn answer(&self, sent: Result<ureq::Response, ureq::Error>) -> Result<Value, Failed> {
        let answer = match sent {
            Ok(response) => response.into_json::<Value>().map_err(|e| e.to_string()),
            Err(ureq::Error::Status(_, response)) => response.into_json::<Value>().map_err(|e| e.to_string()),
            Err(e) => Err(e.to_string()),
        };
        match answer {
            Ok(value) if value["ok"] == true => Ok(value["result"].clone()),
            Ok(value) => Err(Failed {
                code: value["error_code"].as_u64().unwrap_or(0) as u16,
                text: self.redact(&format!("Telegram: {}", value["description"].as_str().unwrap_or("an unreadable answer"))),
            }),
            Err(why) => Err(Failed { code: 0, text: self.redact(&format!("Telegram could not be reached: {why}")) }),
        }
    }

    /// The bot itself: (id, username).
    pub fn me(&self) -> Result<(i64, String), Failed> {
        let (id, name, _) = self.me_with_topics()?;
        Ok((id, name))
    }

    /// The bot itself, and whether its Threaded Mode is on (topics in a
    /// private chat, set in @BotFather's Mini App): (id, username, topics).
    pub fn me_with_topics(&self) -> Result<(i64, String, bool), Failed> {
        let me = self.call("getMe", json!({}))?;
        Ok((me["id"].as_i64().unwrap_or(0), me["username"].as_str().unwrap_or("").to_string(), me["has_topics_enabled"] == true))
    }

    /// A new topic in the private chat with `chat`; its thread id.
    pub fn create_topic(&self, chat: i64, name: &str) -> Result<i64, Failed> {
        let topic = self.call("createForumTopic", json!({ "chat_id": chat, "name": topic_name(name) }))?;
        Ok(topic["message_thread_id"].as_i64().unwrap_or(0))
    }

    /// Renames a topic (fails when the person deleted it).
    pub fn rename_topic(&self, chat: i64, thread: i64, name: &str) -> Result<(), Failed> {
        match self.call("editForumTopic", json!({ "chat_id": chat, "message_thread_id": thread, "name": topic_name(name) })) {
            Err(failed) if failed.text.contains("not modified") => Ok(()),
            other => other.map(|_| ()),
        }
    }

    /// Updates from `offset` on, waiting up to `wait` seconds for one.
    pub fn updates(&self, offset: i64, wait: u64) -> Result<Vec<Value>, Failed> {
        let result =
            self.call("getUpdates", json!({ "offset": offset, "timeout": wait, "allowed_updates": ["message", "callback_query"] }))?;
        Ok(result.as_array().cloned().unwrap_or_default())
    }

    /// Skips every update waiting now: what was sent while nothing listened
    /// is not run. The next offset, and how many messages were skipped.
    pub fn skip_waiting(&self) -> Result<(i64, usize), Failed> {
        let mut offset = 0;
        let mut skipped = 0;
        loop {
            let waiting = self.updates(offset, 0)?;
            if waiting.is_empty() {
                return Ok((offset, skipped));
            }
            skipped += waiting.iter().filter(|u| u.get("message").is_some()).count();
            offset = waiting.iter().filter_map(|u| u["update_id"].as_i64()).max().unwrap_or(offset) + 1;
        }
    }

    /// Sends `html` (Telegram's HTML subset) to `chat`, with buttons under
    /// it; if Telegram can't read the HTML, the same as plain text. The new
    /// message's id.
    pub fn send(&self, chat: i64, html: &str, buttons: &[(String, String)]) -> Result<i64, Failed> {
        self.send_in(chat, None, html, buttons)
    }

    /// As [`Telegram::send`], inside topic `thread` when there is one.
    pub fn send_in(&self, chat: i64, thread: Option<i64>, html: &str, buttons: &[(String, String)]) -> Result<i64, Failed> {
        let mut body = json!({ "chat_id": chat, "text": html, "parse_mode": "HTML", "link_preview_options": { "is_disabled": true } });
        if let Some(thread) = thread {
            body["message_thread_id"] = json!(thread);
        }
        if !buttons.is_empty() {
            body["reply_markup"] = keyboard(buttons);
        }
        let sent = match self.call("sendMessage", body.clone()) {
            Err(failed) if failed.code == 400 => {
                body["text"] = json!(super::format::plain(html));
                body.as_object_mut().map(|b| b.remove("parse_mode"));
                self.call("sendMessage", body)?
            }
            other => other?,
        };
        Ok(sent["message_id"].as_i64().unwrap_or(0))
    }

    /// Replaces a message's text (and its buttons: none removes them).
    pub fn edit(&self, chat: i64, message: i64, html: &str, buttons: &[(String, String)]) -> Result<(), Failed> {
        let mut body = json!({ "chat_id": chat, "message_id": message, "text": html, "parse_mode": "HTML",
            "link_preview_options": { "is_disabled": true } });
        body["reply_markup"] = if buttons.is_empty() { json!({ "inline_keyboard": [] }) } else { keyboard(buttons) };
        match self.call("editMessageText", body) {
            // Telegram refuses an edit that changes nothing: not a failure.
            Err(failed) if failed.text.contains("message is not modified") => Ok(()),
            other => other.map(|_| ()),
        }
    }

    pub fn delete(&self, chat: i64, message: i64) -> Result<(), Failed> {
        self.call("deleteMessage", json!({ "chat_id": chat, "message_id": message })).map(|_| ())
    }

    /// Stops a pressed button spinning, with a short note shown on the phone.
    pub fn answer_button(&self, callback_id: &str, note: &str) -> Result<(), Failed> {
        self.call("answerCallbackQuery", json!({ "callback_query_id": callback_id, "text": note })).map(|_| ())
    }

    /// The "/" menu on the phone.
    pub fn set_commands(&self) -> Result<(), Failed> {
        let commands: Vec<Value> = super::COMMANDS.iter().map(|(name, about)| json!({ "command": name, "description": about })).collect();
        self.call("setMyCommands", json!({ "commands": commands })).map(|_| ())
    }
}

/// Pure — unit-tested. A topic name Telegram takes: 1 to 128 characters.
pub fn topic_name(name: &str) -> String {
    let name = name.trim();
    if name.is_empty() {
        return "rak".to_string();
    }
    let mut cut: String = name.chars().take(128).collect();
    if cut.chars().count() < name.chars().count() {
        cut = cut.chars().take(127).collect::<String>() + "…";
    }
    cut
}

/// Pure — unit-tested. A multipart/form-data body: the text fields, then
/// one file.
pub fn multipart(boundary: &str, fields: &[(&str, String)], file_field: &str, file_name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    for (name, value) in fields {
        body.extend(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    }
    let file_name = file_name.replace(['"', '\r', '\n'], "_");
    body.extend(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"{file_field}\"; filename=\"{file_name}\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend(bytes);
    body.extend(format!("\r\n--{boundary}--\r\n").as_bytes());
    body
}

/// Pure. Buttons in one row each, so long labels stay readable.
fn keyboard(buttons: &[(String, String)]) -> Value {
    let rows: Vec<Value> = buttons.iter().map(|(label, data)| json!([{ "text": label, "callback_data": data }])).collect();
    json!({ "inline_keyboard": rows })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;

    /// A stand-in for Telegram: answers each request with the next body and
    /// returns the paths it was asked for.
    fn serve(answers: Vec<(u16, &'static str)>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let handle = std::thread::spawn(move || {
            let mut paths = Vec::new();
            for (status, body) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                paths.push(line.split_whitespace().nth(1).unwrap_or("").to_string());
                let mut length = 0;
                loop {
                    let mut header = String::new();
                    reader.read_line(&mut header).unwrap();
                    if header.trim().is_empty() {
                        break;
                    }
                    if let Some(n) = header.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = n.trim().parse().unwrap_or(0);
                    }
                }
                let mut sent = vec![0; length];
                reader.read_exact(&mut sent).unwrap();
                let reply =
                    format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len());
                stream.write_all(reply.as_bytes()).unwrap();
            }
            paths
        });
        (base, handle)
    }

    #[test]
    fn a_file_is_downloaded_through_get_file_and_sent_as_multipart() {
        let (base, server) = serve(vec![
            (200, r#"{"ok":true,"result":{"file_id":"F1","file_path":"photos/file_7.jpg"}}"#),
            (200, "JPEGBYTES"),
            (200, r#"{"ok":true,"result":{"file_id":"F2","file_path":"documents/big.zip"}}"#),
            (200, "0123456789"),
            (200, r#"{"ok":true,"result":{"message_id":5}}"#),
        ]);
        let telegram = Telegram::with_base("123:SECRET", &base);
        assert_eq!(telegram.download("F1", 100).unwrap(), b"JPEGBYTES");
        // One byte over: the whole body is read, so the stand-in never writes to a closed socket.
        let too_big = telegram.download("F2", 9).unwrap_err();
        assert!(too_big.text.contains("bigger than") && !too_big.text.contains("SECRET"), "{}", too_big.text);
        telegram.send_file(7, Some(10), "out.txt", b"hello", "out.txt").unwrap();
        let paths = server.join().unwrap();
        assert_eq!(paths[1], "/file/bot123:SECRET/photos/file_7.jpg");
        assert!(paths[4].ends_with("/sendDocument"));

        let body = String::from_utf8(multipart("B", &[("chat_id", "7".into())], "document", "a\"b.txt", b"hi")).unwrap();
        assert_eq!(
            body,
            "--B\r\nContent-Disposition: form-data; name=\"chat_id\"\r\n\r\n7\r\n--B\r\nContent-Disposition: form-data; \
             name=\"document\"; filename=\"a_b.txt\"\r\nContent-Type: application/octet-stream\r\n\r\nhi\r\n--B--\r\n"
        );
    }

    #[test]
    fn a_topic_name_is_one_to_128_characters() {
        assert_eq!(topic_name("  api (main) "), "api (main)");
        assert_eq!(topic_name(""), "rak");
        let long = topic_name(&"x".repeat(300));
        assert_eq!(long.chars().count(), 128);
        assert!(long.ends_with('…'));
    }

    #[test]
    fn a_failed_call_names_telegrams_reason_and_never_the_token() {
        let (base, server) = serve(vec![
            (200, r#"{"ok":true,"result":{"id":99,"username":"rak_bot"}}"#),
            (409, r#"{"ok":false,"error_code":409,"description":"Conflict: terminated by other getUpdates request"}"#),
        ]);
        let telegram = Telegram::with_base("123456:SECRETSECRET", &base);
        assert_eq!(telegram.me().unwrap(), (99, "rak_bot".to_string()));
        let failed = telegram.updates(0, 0).unwrap_err();
        assert_eq!(failed.code, 409);
        assert!(failed.text.contains("Conflict") && !failed.text.contains("SECRET"), "{}", failed.text);
        let paths = server.join().unwrap();
        assert_eq!(paths, ["/bot123456:SECRETSECRET/getMe", "/bot123456:SECRETSECRET/getUpdates"]);
        // Not reached at all: the address in ureq's error is redacted too.
        let gone = Telegram::with_base("123456:SECRETSECRET", "http://127.0.0.1:9").me().unwrap_err();
        assert!(gone.code == 0 && !gone.text.contains("SECRET"), "{}", gone.text);
    }

    #[test]
    fn waiting_updates_are_skipped_and_counted() {
        let (base, server) = serve(vec![
            (
                200,
                r#"{"ok":true,"result":[{"update_id":5,"message":{}},{"update_id":6,"callback_query":{}},{"update_id":7,"message":{}}]}"#,
            ),
            (200, r#"{"ok":true,"result":[]}"#),
        ]);
        let telegram = Telegram::with_base("1:abcdefghij", &base);
        assert_eq!(telegram.skip_waiting().unwrap(), (8, 2));
        server.join().unwrap();
    }

    #[test]
    fn html_telegram_cannot_read_is_sent_again_as_plain_text() {
        let (base, server) = serve(vec![
            (400, r#"{"ok":false,"error_code":400,"description":"Bad Request: can't parse entities"}"#),
            (200, r#"{"ok":true,"result":{"message_id":31}}"#),
        ]);
        let telegram = Telegram::with_base("1:abcdefghij", &base);
        assert_eq!(telegram.send(42, "<b>broken", &[]).unwrap(), 31);
        server.join().unwrap();
    }
}
