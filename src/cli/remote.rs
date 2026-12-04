//! `/remote`: a chat that your phone follows through your Telegram bot.
//!
//! One session at a time follows the phone. Attaching starts two threads:
//! a poller that asks Telegram for new messages (long polling: nothing
//! listens on the network) and a sender that does every call that sends, so
//! the chat never waits on the network. The chat takes requests from the
//! phone at its prompt (`next_text`, which the line editor checks while it
//! waits for keys), and an approval question goes to the phone with buttons
//! as well as to the terminal: the first answer counts (approval.rs).
//!
//! What the phone can't do: answer "everything", start with -y, run a chat
//! command other than its own few (/stop, /new, /status, /ask, /help), or
//! trust a folder. Attaching turns "allow everything" off.

use super::settings::config_dir;
use rak::interrupt::Stop;
use rak::remote::format::{escape, split, to_html, PART};
use rak::remote::hub::{self, Member, Route};
use rak::remote::telegram::{Telegram, POLL_SECONDS};
use rak::remote::{incoming, phone_command, Choice, Incoming, Pairing, PhoneCommand, HELP, PAIRING_FILE};
use serde_json::Value;
use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The bot token's name in the key file.
pub const TOKEN: &str = "RAK_TELEGRAM_TOKEN";
/// Minutes an approval question waits on the phone before it counts as no.
const WAIT_MINUTES: u64 = 60;
/// The progress message is edited at most this often (Telegram limits edits).
const EDIT_EVERY: Duration = Duration::from_secs(2);

/// The bot token: from the shell's environment or rak's own key file, never
/// from a project's `.env` (a cloned project could name its own bot and read
/// the session).
pub fn token() -> Option<String> {
    if let Some(value) = std::env::var(TOKEN).ok().filter(|v| !v.trim().is_empty()) {
        return Some(value.trim().to_string());
    }
    let file = super::settings::global_key_file()?;
    let text = std::fs::read_to_string(file).ok()?;
    super::settings::parse_env(&text).remove(TOKEN).filter(|v| !v.trim().is_empty())
}

/// Telegram's address: `RAK_TELEGRAM_API` from the shell only (a stand-in
/// for tests), else Telegram's own.
pub fn telegram(token: &str) -> Telegram {
    match std::env::var("RAK_TELEGRAM_API").ok().filter(|v| !v.trim().is_empty()) {
        Some(base) => Telegram::with_base(token, &base),
        None => Telegram::new(token),
    }
}

pub fn pairing_file() -> Option<PathBuf> {
    config_dir().map(|d| d.join(PAIRING_FILE))
}

fn lock_file() -> Option<PathBuf> {
    config_dir().map(|d| d.join("telegram.lock"))
}

/// One line per message sent or failed, never its text: a missing reply can
/// be traced without the log holding the conversation.
fn log_line(line: &str) {
    use std::io::Write;
    let Some(file) = config_dir().map(|d| d.join("telegram.log")) else { return };
    // Kept short: past about 1 MB it starts again.
    if std::fs::metadata(&file).map(|m| m.len() > 1_000_000).unwrap_or(false) {
        let _ = std::fs::remove_file(&file);
    }
    let mut options = std::fs::OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    if let Ok(mut out) = options.open(&file) {
        let _ = writeln!(out, "{} {line}", rak::sessions::now_seconds());
    }
}

/// A call the sender thread makes. A tag names a message to edit or delete later.
enum Out {
    Send {
        html: String,
        buttons: Vec<(String, String)>,
        tag: Option<String>,
    },
    Edit {
        tag: String,
        html: String,
        buttons: Vec<(String, String)>,
    },
    Delete {
        tag: String,
    },
    Button {
        callback_id: String,
        note: String,
    },
    /// Answered once everything before it is done.
    Flush(Sender<()>),
}

#[derive(Default)]
struct Progress {
    shown: bool,
    last_edit: Option<Instant>,
    text: String,
}

/// This session's link to the phone.
pub struct Link {
    pub bot: String,
    pub label: String,
    owner: i64,
    inbox: Mutex<Receiver<Incoming>>,
    /// Requests that arrived while a question waited, in order.
    queue: Mutex<VecDeque<String>>,
    outbox: Mutex<Sender<Out>>,
    busy: AtomicBool,
    quit: Arc<AtomicBool>,
    /// Another session took the phone.
    taken: AtomicBool,
    from_phone: AtomicBool,
    status: Mutex<String>,
    questions: AtomicU64,
    progress: Mutex<Progress>,
    nonce: String,
    stop: Stop,
    /// With the bot's Threaded Mode on: the hub folder and this chat's topic.
    topic: Option<(PathBuf, Member)>,
    telegram: Telegram,
    /// The chat's folder: files from the phone are saved in it, and /file
    /// sends only from it.
    folder: PathBuf,
}

/// How a chat attached: its link, how many old messages were skipped, and
/// whether it has a topic of its own (Threaded Mode on).
pub struct Attached {
    pub link: Arc<Link>,
    pub skipped: usize,
    pub topics: bool,
    /// Without a topic: why Telegram didn't make one.
    pub no_topic: String,
}

impl Link {
    /// Attaches: checks the token and the pairing, takes the phone from any
    /// other session, skips what was sent while nothing listened, and starts
    /// the two threads. The number of messages skipped, too.
    pub fn attach(label: &str, folder: &str, stop: Stop) -> Result<Attached, String> {
        let token = token().ok_or("No Telegram bot token yet. Make a bot with @BotFather in Telegram, then: rak keys set telegram")?;
        let pairing = pairing_file()
            .and_then(|file| Pairing::load(&file))
            .ok_or("No phone is paired yet: run rak telegram setup (once), then /remote again.")?;
        let telegram = telegram(&token);
        let (bot_id, bot, topics) = telegram.me_with_topics().map_err(|f| f.text)?;
        if bot_id != pairing.bot_id {
            return Err(format!(
                "The token in the key file is for @{bot}, but your phone was paired with @{}. Run rak telegram setup again.",
                pairing.bot_username
            ));
        }
        let nonce = format!("{}-{}", std::process::id(), rak::sessions::now_seconds());
        // getMe's has_topics_enabled has been seen false with Threaded Mode
        // on, so a topic is tried either way; only a failure means it's off.
        let mut no_topic = String::new();
        if let Some(hub) = config_dir().map(|d| hub::folder(&d)) {
            match Link::attach_topic(label, folder, stop.clone(), telegram.clone(), bot.clone(), pairing.user_id, nonce.clone(), hub) {
                Ok(attached) => return Ok(attached),
                Err(why) if topics => return Err(why),
                Err(why) => no_topic = why,
            }
        }
        // Take the phone: the session that had it sees the lock change and stops.
        if let Some(lock) = lock_file() {
            let _ = rak::private_file::write(&lock, &nonce);
        }
        let (offset, skipped) = skip_when_free(&telegram);
        let _ = telegram.set_commands();

        let (to_chat, inbox) = channel();
        let (to_sender, outbox) = channel();
        let quit = Arc::new(AtomicBool::new(false));
        let link = Arc::new(Link {
            bot,
            label: label.to_string(),
            owner: pairing.user_id,
            inbox: Mutex::new(inbox),
            queue: Mutex::new(VecDeque::new()),
            outbox: Mutex::new(to_sender),
            busy: AtomicBool::new(false),
            quit: quit.clone(),
            taken: AtomicBool::new(false),
            from_phone: AtomicBool::new(false),
            status: Mutex::new(String::new()),
            questions: AtomicU64::new(0),
            progress: Mutex::new(Progress::default()),
            nonce,
            stop,
            topic: None,
            telegram: telegram.clone(),
            folder: PathBuf::from(folder),
        });
        let sender = telegram.clone();
        let owner = pairing.user_id;
        std::thread::spawn(move || send_loop(sender, owner, None, outbox));
        let poller = link.clone();
        std::thread::spawn(move || poll_loop(poller, telegram, offset, to_chat));
        Ok(Attached { link, skipped, topics: false, no_topic })
    }

    /// Attaches in a topic of its own: the folder's earlier topic when it
    /// is still there, else a new one. Several chats can be attached at once;
    /// one of them reads Telegram for all (hub.rs).
    #[allow(clippy::too_many_arguments)]
    fn attach_topic(
        label: &str,
        folder: &str,
        stop: Stop,
        telegram: Telegram,
        bot: String,
        owner: i64,
        nonce: String,
        hub: PathBuf,
    ) -> Result<Attached, String> {
        let thread = match hub::remembered_topic(&hub, folder) {
            Some(thread) if telegram.rename_topic(owner, thread, label).is_ok() => thread,
            _ => {
                let thread =
                    telegram.create_topic(owner, label).map_err(|f| format!("Could not make a topic for this chat: {}", f.text))?;
                hub::remember_topic(&hub, folder, thread);
                thread
            }
        };
        // Nobody reads and nobody else is attached: what waits was sent while
        // nothing listened, so it is skipped. Otherwise the reader goes on.
        let alone = hub::reader(&hub).is_none() && hub::members(&hub).is_empty();
        let first = alone.then(|| skip_when_free(&telegram));
        let _ = telegram.set_commands();
        let member = Member { id: nonce.clone(), thread, label: label.to_string() };
        hub::join(&hub, &member);

        let (to_chat, inbox) = channel();
        let (to_sender, outbox) = channel();
        let link = Arc::new(Link {
            bot,
            label: label.to_string(),
            owner,
            inbox: Mutex::new(inbox),
            queue: Mutex::new(VecDeque::new()),
            outbox: Mutex::new(to_sender),
            busy: AtomicBool::new(false),
            quit: Arc::new(AtomicBool::new(false)),
            taken: AtomicBool::new(false),
            from_phone: AtomicBool::new(false),
            status: Mutex::new(String::new()),
            questions: AtomicU64::new(0),
            progress: Mutex::new(Progress::default()),
            nonce,
            stop,
            topic: Some((hub, member)),
            telegram: telegram.clone(),
            folder: PathBuf::from(folder),
        });
        let sender = telegram.clone();
        std::thread::spawn(move || send_loop(sender, owner, Some(thread), outbox));
        // The first chat reads at once, from after what it skipped; later ones
        // leave reading to the reader, and take over if it goes.
        let mut skipped = 0;
        if let (Some((offset, count)), Some((hub, _))) = (first, &link.topic) {
            skipped = count;
            hub::read_as(hub, &link.nonce, offset);
            let reader = link.clone();
            let hub = hub.clone();
            std::thread::spawn(move || read_for_all(reader, hub, offset));
        }
        let member_link = link.clone();
        std::thread::spawn(move || member_loop(member_link, to_chat));
        Ok(Attached { link, skipped, topics: true, no_topic: String::new() })
    }

    /// Still following: not detached and not taken by another session.
    pub fn live(&self) -> bool {
        !self.quit.load(Ordering::SeqCst)
    }

    pub fn taken(&self) -> bool {
        self.taken.load(Ordering::SeqCst)
    }

    fn out(&self, out: Out) {
        let _ = self.outbox.lock().unwrap().send(out);
    }

    /// A plain note on the phone.
    pub fn say(&self, text: &str) {
        self.out(Out::Send { html: escape(text), buttons: Vec::new(), tag: None });
    }

    /// Stops following, with a last word on the phone, and waits (a few
    /// seconds at most) for what is still being sent.
    pub fn detach(&self, last: &str) {
        if !self.live() {
            return;
        }
        self.say(last);
        let (done, wait) = channel();
        self.out(Out::Flush(done));
        let _ = wait.recv_timeout(Duration::from_secs(5));
        self.quit.store(true, Ordering::SeqCst);
        if let Some((hub, member)) = &self.topic {
            // The topic stays, with its history, marked ended.
            let _ = self.telegram.rename_topic(self.owner, member.thread, &format!("{} (ended)", member.label));
            hub::leave(hub, &member.id);
            hub::stop_reading(hub, &member.id);
            return;
        }
        if let Some(lock) = lock_file() {
            if std::fs::read_to_string(&lock).ok().as_deref() == Some(self.nonce.as_str()) {
                let _ = std::fs::remove_file(lock);
            }
        }
    }

    pub fn set_status(&self, status: String) {
        *self.status.lock().unwrap() = status;
    }

    pub fn set_busy(&self, busy: bool) {
        self.busy.store(busy, Ordering::SeqCst);
    }

    /// The next request from the phone, if one is waiting: for the prompt.
    pub fn next_text(&self) -> Option<String> {
        if !self.live() {
            return None;
        }
        if let Some(text) = self.queue.lock().unwrap().pop_front() {
            self.from_phone.store(true, Ordering::SeqCst);
            return Some(text);
        }
        let inbox = self.inbox.lock().unwrap();
        while let Ok(update) = inbox.try_recv() {
            match update {
                Incoming::Text(text) => {
                    self.from_phone.store(true, Ordering::SeqCst);
                    return Some(text);
                }
                Incoming::Button { callback_id, .. } => {
                    self.out(Out::Button { callback_id, note: "That question is no longer waiting.".into() });
                }
                _ => {}
            }
        }
        None
    }

    /// Whether the line the prompt just returned came from the phone.
    pub fn take_from_phone(&self) -> bool {
        self.from_phone.swap(false, Ordering::SeqCst)
    }

    /// A request begins: the phone sees what it is (when typed at the
    /// computer) and a progress message.
    pub fn begin(&self, request: &str, from_phone: bool) {
        if !from_phone {
            let shown: String = request.chars().take(500).collect();
            self.out(Out::Send { html: format!("💻 {}", escape(&shown)), buttons: Vec::new(), tag: None });
        }
        let mut progress = self.progress.lock().unwrap();
        *progress = Progress { shown: true, last_edit: Some(Instant::now()), text: "⏳ Working…".into() };
        self.out(Out::Send { html: progress.text.clone(), buttons: Vec::new(), tag: Some("progress".into()) });
    }

    /// The step the agent took, as the progress message's text.
    pub fn step(&self, line: &str) {
        let mut progress = self.progress.lock().unwrap();
        if !progress.shown {
            return;
        }
        progress.text = format!("⏳ {}", line.chars().take(300).collect::<String>());
        if progress.last_edit.is_none_or(|at| at.elapsed() >= EDIT_EVERY) {
            progress.last_edit = Some(Instant::now());
            self.out(Out::Edit { tag: "progress".into(), html: escape(&progress.text), buttons: Vec::new() });
        }
    }

    /// The request ended: the progress message goes, the answer comes.
    pub fn finish(&self, answer: &str, problem: Option<&str>) {
        self.progress.lock().unwrap().shown = false;
        self.out(Out::Delete { tag: "progress".into() });
        let mut text = answer.trim().to_string();
        if let Some(problem) = problem {
            text = format!("{text}\n\n⚠️ {problem}").trim().to_string();
        }
        if text.is_empty() {
            text = "Done.".into();
        }
        for part in split(&text, PART) {
            self.out(Out::Send { html: to_html(&part), buttons: Vec::new(), tag: None });
        }
    }

    /// Sends an approval question with its buttons; its id.
    pub fn ask(&self, title: &str, lines: &[String]) -> u64 {
        let id = self.questions.fetch_add(1, Ordering::SeqCst) + 1;
        let body = if lines.is_empty() { String::new() } else { format!("\n<pre>{}</pre>", escape(&lines.join("\n"))) };
        let html = format!("❓ <b>{}</b>{body}", escape(title));
        self.out(Out::Send { html, buttons: rak::remote::buttons(id), tag: Some(format!("q{id}")) });
        id
    }

    /// The answer to question `id` from the phone, if one came: a press on
    /// any other button is told it answers nothing; text is kept for later.
    pub fn answer(&self, id: u64) -> Option<Choice> {
        let inbox = self.inbox.lock().unwrap();
        while let Ok(update) = inbox.try_recv() {
            match update {
                Incoming::Button { data, callback_id } => match rak::remote::choice(&data, id) {
                    Some(choice) => {
                        self.out(Out::Button { callback_id, note: String::new() });
                        return Some(choice);
                    }
                    None => self.out(Out::Button { callback_id, note: "That question is no longer waiting.".into() }),
                },
                Incoming::Text(text) => self.queue.lock().unwrap().push_back(text),
                _ => {}
            }
        }
        None
    }

    /// Question `id` was answered (on the phone or at the computer): its
    /// buttons go, and the answer is written under it.
    pub fn answered(&self, id: u64, title: &str, said: &str) {
        let html = format!("❓ <b>{}</b>\n{}", escape(title), escape(said));
        self.out(Out::Edit { tag: format!("q{id}"), html, buttons: Vec::new() });
    }
}

/// Skips what waits on Telegram once it lets this session read: another
/// session may still be reading for up to one poll after the lock changed.
fn skip_when_free(telegram: &Telegram) -> (i64, usize) {
    let started = Instant::now();
    loop {
        match telegram.skip_waiting() {
            Ok(done) => return done,
            Err(failed) if failed.code == 409 && started.elapsed() < Duration::from_secs(POLL_SECONDS + 5) => {
                std::thread::sleep(Duration::from_secs(1))
            }
            Err(failed) => {
                log_line(&format!("skip failed: {}", failed.text));
                return (0, 0);
            }
        }
    }
}

/// The sender thread: every call that sends, in order.
fn send_loop(telegram: Telegram, chat: i64, thread: Option<i64>, outbox: Receiver<Out>) {
    let mut tagged: HashMap<String, i64> = HashMap::new();
    for out in outbox {
        let (what, result) = match out {
            Out::Send { html, buttons, tag } => {
                let result = telegram.send_in(chat, thread, &html, &buttons);
                if let (Some(tag), Ok(id)) = (tag, &result) {
                    tagged.insert(tag, *id);
                }
                ("send", result.map(|_| ()))
            }
            Out::Edit { tag, html, buttons } => match tagged.get(&tag) {
                Some(&id) => ("edit", telegram.edit(chat, id, &html, &buttons)),
                None => continue,
            },
            Out::Delete { tag } => match tagged.remove(&tag) {
                Some(id) => ("delete", telegram.delete(chat, id)),
                None => continue,
            },
            Out::Button { callback_id, note } => ("button", telegram.answer_button(&callback_id, &note)),
            Out::Flush(done) => {
                let _ = done.send(());
                continue;
            }
        };
        match result {
            Ok(()) => log_line(&format!("{what} ok")),
            Err(failed) => log_line(&format!("{what} failed {}: {}", failed.code, failed.text)),
        }
    }
}

/// The poller thread: new messages from Telegram, each checked against the
/// pairing. /stop, /status and /help are answered here at once, even while
/// the chat is busy; the rest goes to the chat.
fn poll_loop(link: Arc<Link>, telegram: Telegram, mut offset: i64, to_chat: Sender<Incoming>) {
    let mut conflict_since: Option<Instant> = None;
    while link.live() {
        // Another session took the phone: stop reading at once.
        let lock = lock_file().and_then(|f| std::fs::read_to_string(f).ok());
        if lock.as_deref() != Some(link.nonce.as_str()) {
            link.taken.store(true, Ordering::SeqCst);
            link.quit.store(true, Ordering::SeqCst);
            return;
        }
        let updates = match telegram.updates(offset, POLL_SECONDS) {
            Ok(updates) => {
                conflict_since = None;
                updates
            }
            Err(failed) => {
                if failed.code == 409 {
                    conflict_since.get_or_insert_with(Instant::now);
                }
                log_line(&format!("poll failed {}: {}", failed.code, failed.text));
                std::thread::sleep(Duration::from_secs(if failed.code == 409 { 2 } else { 5 }));
                continue;
            }
        };
        for update in updates {
            offset = offset.max(update["update_id"].as_i64().unwrap_or(0) + 1);
            if !link.live() {
                return;
            }
            handle(&link, &update, &to_chat);
        }
    }
}

/// With topics: this chat's own thread. It takes the messages the reader
/// left in its inbox, says now and then that it is still attached, and
/// becomes the reader when nobody reads (the reader left or was killed).
fn member_loop(link: Arc<Link>, to_chat: Sender<Incoming>) {
    let Some((hub, member)) = link.topic.clone() else { return };
    let mut joined = Instant::now();
    while link.live() {
        for update in hub::take(&hub, &member.id) {
            handle(&link, &update, &to_chat);
        }
        if joined.elapsed() > Duration::from_secs(10) {
            hub::join(&hub, &member);
            joined = Instant::now();
        }
        if hub::reader(&hub).is_none() {
            let offset = hub::saved_offset(&hub).unwrap_or(0);
            hub::read_as(&hub, &member.id, offset);
            let reader = link.clone();
            let hub = hub.clone();
            std::thread::spawn(move || read_for_all(reader, hub, offset));
        }
        std::thread::sleep(Duration::from_millis(400));
    }
}

/// With topics, in the one chat that reads: asks Telegram for new messages
/// and puts each in the inbox of the chat whose topic it was written in.
/// Stops when another chat became the reader, or this one left.
fn read_for_all(link: Arc<Link>, hub: PathBuf, mut offset: i64) {
    let Some((_, me)) = link.topic.clone() else { return };
    let telegram = link.telegram.clone();
    while link.live() && hub::reader(&hub).is_some_and(|(id, _)| id == me.id) {
        let updates = match telegram.updates(offset, POLL_SECONDS) {
            Ok(updates) => updates,
            Err(failed) => {
                log_line(&format!("poll failed {}: {}", failed.code, failed.text));
                std::thread::sleep(Duration::from_secs(if failed.code == 409 { 2 } else { 5 }));
                hub::read_as(&hub, &me.id, offset);
                continue;
            }
        };
        // Stopped reading while this poll waited: the batch is left for the
        // reader now, which goes on from the offset saved before it.
        if !link.live() || hub::reader(&hub).is_none_or(|(id, _)| id != me.id) {
            return;
        }
        let members = hub::members(&hub);
        for update in &updates {
            offset = offset.max(update["update_id"].as_i64().unwrap_or(0) + 1);
            if let Incoming::Stranger { user_id, chat_id } = incoming(update, link.owner) {
                log_line(&format!("ignored a message from user {user_id} in chat {chat_id}"));
                continue;
            }
            match hub::route(update, &members) {
                Route::To(id) => hub::deliver(&hub, &id, update),
                Route::Main => {
                    let _ = telegram.send(link.owner, &escape(&hub::topics_note(&members, &link.bot)), &[]);
                }
                Route::Gone => match update.get("callback_query") {
                    Some(query) => {
                        let _ = telegram.answer_button(query["id"].as_str().unwrap_or(""), "That question is no longer waiting.");
                    }
                    None => {
                        let note = "This rak chat has ended. Type /remote in a chat at the computer to follow it again.";
                        let _ = telegram.send_in(link.owner, hub::thread_of(update), &escape(note), &[]);
                    }
                },
            }
        }
        // Saved after each batch: a reader that takes over goes on from here.
        if hub::reader(&hub).is_some_and(|(id, _)| id == me.id) {
            hub::read_as(&hub, &me.id, offset);
        }
    }
}

/// A request from the phone, for the chat (queued while one runs).
fn to_chat_text(link: &Link, text: String, to_chat: &Sender<Incoming>) {
    if link.busy.load(Ordering::SeqCst) {
        link.say("Queued: it starts when this one ends.");
    }
    let _ = to_chat.send(Incoming::Text(text));
}

/// Saves a photo or file from the phone in the folder's .rak/from-phone:
/// where it is, and how it is shown (relative to the folder).
fn receive(link: &Link, file_id: &str, name: &str, size: u64) -> Result<(PathBuf, String), String> {
    if size > rak::remote::RECEIVE_LIMIT {
        return Err("That file is too big: Telegram lets a bot download files up to 20 MB.".to_string());
    }
    let bytes = link.telegram.download(file_id, rak::remote::RECEIVE_LIMIT).map_err(|f| f.text)?;
    let dir = link.folder.join(".rak").join("from-phone");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Could not save it: {e}"))?;
    // Not part of the project's history.
    let ignore = dir.join(".gitignore");
    if !ignore.exists() {
        let _ = std::fs::write(&ignore, "*\n");
    }
    let name = rak::remote::safe_name(name);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem.to_string(), format!(".{ext}")),
        _ => (name.clone(), String::new()),
    };
    let mut path = dir.join(&name);
    let mut n = 1;
    while path.exists() {
        path = dir.join(format!("{stem}-{n}{ext}"));
        n += 1;
    }
    std::fs::write(&path, bytes).map_err(|e| format!("Could not save it: {e}"))?;
    let shown = path.strip_prefix(&link.folder).unwrap_or(&path).display().to_string();
    log_line(&format!("received a file from the phone: {shown}"));
    Ok((path, shown))
}

/// /file PATH from the phone: sends that file from the folder, in the
/// background so messages keep coming.
fn send_to_phone(link: &Link, asked: &str) {
    if asked.is_empty() {
        return link.say("Which file? /file PATH, as in /file report.pdf (a path inside the folder).");
    }
    let folder = std::fs::canonicalize(&link.folder).unwrap_or_else(|_| link.folder.clone());
    let path = match std::fs::canonicalize(folder.join(asked)) {
        Ok(path) => path,
        Err(_) => return link.say(&format!("No file {asked} in {}.", link.label)),
    };
    let Ok(relative) = path.strip_prefix(&folder).map(PathBuf::from) else {
        return link.say("Only files inside the chat's folder can be sent.");
    };
    if let Some(why) = rak::remote::not_sendable(&relative) {
        return link.say(&format!("Not sent: {why}."));
    }
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    if !path.is_file() {
        return link.say(&format!("{asked} is a folder, not a file."));
    }
    if size > rak::remote::SEND_LIMIT {
        return link.say("That file is too big: Telegram takes files up to 50 MB from a bot.");
    }
    let telegram = link.telegram.clone();
    let (owner, thread) = (link.owner, link.topic.as_ref().map(|(_, m)| m.thread));
    let shown = relative.display().to_string();
    let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "file".into());
    std::thread::spawn(move || {
        let sent = std::fs::read(&path)
            .map_err(|e| e.to_string())
            .and_then(|bytes| telegram.send_file(owner, thread, &name, &bytes, &shown).map_err(|f| f.text));
        match sent {
            Ok(()) => log_line(&format!("sent a file to the phone: {shown}")),
            Err(why) => {
                log_line(&format!("could not send {shown}: {why}"));
                let _ = telegram.send_in(owner, thread, &escape(&format!("Could not send {shown}: {why}")), &[]);
            }
        }
    });
}

fn handle(link: &Link, update: &Value, to_chat: &Sender<Incoming>) {
    match incoming(update, link.owner) {
        Incoming::Stranger { user_id, chat_id } => log_line(&format!("ignored a message from user {user_id} in chat {chat_id}")),
        Incoming::Other => {}
        Incoming::Text(text) => match phone_command(&text) {
            Some(PhoneCommand::Stop) if link.busy.load(Ordering::SeqCst) => {
                link.stop.request();
                link.say("Stopping…");
            }
            Some(PhoneCommand::Stop) => link.say("Nothing is running."),
            Some(PhoneCommand::Status) => {
                let running = if link.busy.load(Ordering::SeqCst) { "running a request" } else { "idle" };
                link.say(&format!("{} · {running}\n{}", link.label, link.status.lock().unwrap()));
            }
            Some(PhoneCommand::Help | PhoneCommand::Start) => link.say(HELP),
            Some(PhoneCommand::Unknown) => {
                link.say("That's not a phone command. /help lists them; chat commands work at the computer only.")
            }
            Some(PhoneCommand::File) => {
                let asked = text.trim().split_once(char::is_whitespace).map(|(_, rest)| rest.trim().to_string()).unwrap_or_default();
                send_to_phone(link, &asked);
            }
            Some(PhoneCommand::New | PhoneCommand::Ask) | None => to_chat_text(link, text, to_chat),
        },
        Incoming::File { file_id, name, caption, size, photo } => match receive(link, &file_id, &name, size) {
            Ok((path, shown)) => {
                link.say(&format!("📥 Saved as {shown}."));
                let image = photo || rak::remote::is_image(&name);
                to_chat_text(link, rak::remote::file_request(&caption, &path.to_string_lossy(), &shown, image), to_chat);
            }
            Err(why) => link.say(&why),
        },
        button @ Incoming::Button { .. } => {
            let _ = to_chat.send(button);
        }
    }
}

// MARK: - In a chat

use super::session::Session;
use super::style::{paint, Style};

/// The phone link, while it still follows this chat.
pub fn live(s: &Session) -> Option<Arc<Link>> {
    s.remote.borrow().clone().filter(|link| link.live())
}

/// Says so once when another session took the phone, and lets go of it.
pub fn check_taken(s: &mut Session) {
    let taken = s.remote.borrow().as_ref().is_some_and(|link| link.taken());
    if taken {
        *s.remote.borrow_mut() = None;
        let color = s.ui.borrow().out_color;
        println!("{}", paint(color, Style::Yellow, "Your phone now follows another rak session; this one goes on here only."));
    }
}

/// The folder, branch, model and mode, for /status on the phone.
pub fn status_line(s: &Session) -> String {
    let effort = super::chat::effort_now(s).map(|e| format!(" · {e} effort")).unwrap_or_default();
    format!("{} · {}{effort} · {}", super::session::provider_label(&s.backend), s.model, super::chat::mode_label(s))
}

/// `/remote` and `/remote off` in a chat.
pub fn command(s: &mut Session, args: &str) {
    match args.trim().to_lowercase().as_str() {
        "" | "on" => attach(s),
        "off" | "stop" => {
            let color = s.ui.borrow().out_color;
            if live(s).is_some() {
                detach(s, "⏹ The computer stopped sharing this session.");
                println!("{}", paint(color, Style::Dim, "Your phone no longer follows this chat."));
            } else {
                println!("{}", paint(color, Style::Dim, "Your phone isn't following this chat. /remote starts it."));
            }
        }
        _ => println!("/remote starts sharing this chat with your phone; /remote off stops it."),
    }
}

/// Starts sharing this chat with the phone.
pub fn attach(s: &mut Session) {
    let color = s.ui.borrow().out_color;
    if live(s).is_some() {
        return println!("{}", paint(color, Style::Dim, "Your phone already follows this chat. /remote off stops it."));
    }
    let folder = s.cwd.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| s.cwd.display().to_string());
    let label = match super::welcome::git_branch(&s.cwd) {
        Some(branch) => format!("{folder} ({branch})"),
        None => folder,
    };
    let Attached { link, skipped, topics, no_topic } = match Link::attach(&label, &s.cwd.to_string_lossy(), s.stop.clone()) {
        Ok(attached) => attached,
        Err(why) => return println!("{}", paint(color, Style::Yellow, &why)),
    };
    // The phone never runs anything unasked: "allow everything" ends here.
    if s.auto.get() || s.granted.borrow().everything {
        s.auto.set(false);
        s.granted.borrow_mut().everything = false;
        println!("{}", paint(color, Style::Yellow, "Asking is back on: a chat your phone follows asks before each edit and command."));
    }
    link.set_status(status_line(s));
    let skipped_note = match skipped {
        0 => String::new(),
        1 => " 1 message sent before was skipped, not run.".to_string(),
        n => format!(" {n} messages sent before were skipped, not run."),
    };
    link.say(&format!(
        "📎 Following rak: {label}.{skipped_note}
Type a request, or /help."
    ));
    println!(
        "{}",
        paint(
            color,
            Style::Dim,
            &format!("(experimental) Your phone now follows this chat through @{}.{skipped_note} Questions go to both; the first answer counts. /remote off stops it.", link.bot)
        )
    );
    let hint = if topics {
        format!("Its own topic in the bot's chat: \"{label}\". Other chats can follow your phone too.")
    } else {
        let why = match no_topic.strip_prefix("Could not make a topic for this chat: ") {
            // Seen with Threaded Mode on: Telegram's bot server kept the old
            // settings until the token was replaced.
            Some(reason) if reason.contains("not a forum") => "\nTelegram's answer: the chat is not a forum. Already on? Get a new token:\n@BotFather → Open → your bot → API Token → Revoke, then rak keys set telegram".to_string(),
            Some(reason) => format!("\nTelegram's answer: {}", rak::text::one_line(reason.trim_start_matches("Telegram: "), 60)),
            None => String::new(),
        };
        format!("One chat at a time. For several at once, each in its own topic, turn on\nThreaded Mode: @BotFather → Open → your bot → Bot Settings.{why}")
    };
    for line in hint.lines() {
        println!("{}", paint(color, Style::Dim, line));
    }
    s.log.write(serde_json::json!({ "event": "remote", "attached": true }));
    *s.remote.borrow_mut() = Some(link);
}

/// Stops sharing, with a last word on the phone.
pub fn detach(s: &mut Session, last: &str) {
    let link = s.remote.borrow_mut().take();
    if let Some(link) = link {
        link.detach(last);
        s.log.write(serde_json::json!({ "event": "remote", "attached": false }));
    }
}

/// A "/" command sent from the phone that the chat runs: /new and /ask.
/// Nothing else from the phone reaches the chat's own commands.
pub fn phone_command_in_chat(s: &mut Session, link: &Link, text: &str) {
    let color = s.ui.borrow().out_color;
    match phone_command(text) {
        Some(PhoneCommand::New) => {
            super::chat::run_command(s, "/clear");
            link.say("Started a fresh conversation.");
        }
        Some(PhoneCommand::Ask) => {
            s.auto.set(false);
            *s.granted.borrow_mut() = Default::default();
            println!("{}", paint(color, Style::Dim, "(from the phone) rak asks again before every edit and command."));
            link.say("rak asks again before every edit and command.");
        }
        _ => link.say("That's not a phone command. /help lists them; chat commands work at the computer only."),
    }
}

/// Pure — unit-tested. Minutes a question waits on the phone:
/// `RAK_REMOTE_WAIT_MINUTES`, or an hour; at least one.
pub fn wait_minutes(setting: Option<&str>) -> u64 {
    setting.and_then(|s| s.trim().parse::<u64>().ok()).filter(|m| *m > 0).unwrap_or(WAIT_MINUTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_waits_an_hour_unless_set_otherwise() {
        assert_eq!(wait_minutes(None), 60);
        assert_eq!(wait_minutes(Some("15")), 15);
        assert_eq!(wait_minutes(Some("0")), 60);
        assert_eq!(wait_minutes(Some("soon")), 60);
    }
}
