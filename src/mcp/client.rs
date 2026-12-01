//! A connection to one server: started as a program (stdin/stdout) or
//! reached at a web address, then spoken to in JSON-RPC.

use super::config::{ServerConfig, Transport};
use super::oauth;
use crate::interrupt::Stop;
use crate::text::one_line;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub(crate) const PROTOCOL: &str = "2025-06-18";
const CONNECT_TIMEOUT: Duration = Duration::from_secs(30);
const CALL_TIMEOUT: Duration = Duration::from_secs(120);
/// How long a stopping server's group gets after SIGTERM before SIGKILL.
const STOP_GRACE: Duration = Duration::from_millis(300);
/// A tool result longer than this is cut: one web page must not fill the context.
pub(crate) const MAX_RESULT_CHARS: usize = 20_000;
/// A tool description longer than this is cut: it is sent with every request.
pub(crate) const MAX_DESCRIPTION_CHARS: usize = 1_000;

#[derive(Debug, Clone, PartialEq)]
pub struct ToolInfo {
    pub name: String,
    pub description: String,
    /// JSON Schema for the arguments.
    pub schema: Value,
    /// The server says this tool changes nothing.
    pub read_only: bool,
}

enum Conn {
    Stdio {
        child: Child,
        stdin: ChildStdin,
        lines: Receiver<String>,
        /// The last of what the program wrote to stderr, for error messages.
        errors: Arc<Mutex<String>>,
    },
    Http(Web),
}

/// A server at a web address.
struct Web {
    http: ureq::Agent,
    /// The server's name, for "run `rak mcp login NAME`".
    name: String,
    url: String,
    headers: BTreeMap<String, String>,
    session: Option<String>,
    /// After `initialize`: the protocol version goes on every request.
    ready: bool,
    /// Where a browser sign-in's tokens are kept; None when the person
    /// gives their own Authorization header (that one is sent as it is).
    auth_file: Option<PathBuf>,
    /// The token in use, read from `auth_file` when first needed.
    token: Option<oauth::Token>,
}

struct State {
    conn: Conn,
    next_id: u64,
}

/// A connection to one server. Dropping it stops the server's program.
pub struct Client {
    pub name: String,
    state: Mutex<State>,
    project: PathBuf,
    stop: Stop,
    call_timeout: Duration,
    /// What the server says about itself in the handshake (`instructions`).
    pub instructions: Option<String>,
}

impl Client {
    /// Starts (or reaches) the server and completes the protocol's handshake.
    pub fn connect(config: &ServerConfig, project: &Path, stop: &Stop) -> Result<Client, String> {
        Client::connect_with(config, project, stop, oauth::file())
    }

    /// `connect`, with the sign-ins kept in `auth_file` (tests use their own).
    pub fn connect_with(config: &ServerConfig, project: &Path, stop: &Stop, auth_file: Option<PathBuf>) -> Result<Client, String> {
        let conn = match &config.transport {
            Transport::Stdio { command, args, env } => start_program(command, args, env, project)?,
            Transport::Http { url, headers } => Conn::Http(Web {
                http: crate::http::builder().timeout_connect(Duration::from_secs(15)).build(),
                name: config.name.clone(),
                url: url.clone(),
                headers: headers.clone(),
                session: None,
                ready: false,
                auth_file: auth_file.filter(|_| !headers.keys().any(|k| k.eq_ignore_ascii_case("authorization"))),
                token: None,
            }),
        };
        let mut client = Client {
            name: config.name.clone(),
            state: Mutex::new(State { conn, next_id: 0 }),
            project: project.to_path_buf(),
            stop: stop.clone(),
            call_timeout: config.timeout.map(Duration::from_secs).unwrap_or(CALL_TIMEOUT),
            instructions: None,
        };
        let hello = json!({
            "protocolVersion": PROTOCOL,
            "capabilities": { "roots": { "listChanged": false } },
            "clientInfo": { "name": "rak", "version": env!("CARGO_PKG_VERSION") },
        });
        let welcome = client.request("initialize", hello, CONNECT_TIMEOUT)?;
        client.instructions = welcome["instructions"].as_str().map(str::trim).filter(|t| !t.is_empty()).map(str::to_string);
        if let Conn::Http(web) = &mut client.state.lock().unwrap().conn {
            web.ready = true;
        }
        client.notify("notifications/initialized", json!({}));
        Ok(client)
    }

    /// Every tool the server offers.
    pub fn list_tools(&self) -> Result<Vec<ToolInfo>, String> {
        let mut tools = Vec::new();
        let mut cursor: Option<String> = None;
        for _ in 0..50 {
            let params = cursor.as_ref().map(|c| json!({ "cursor": c })).unwrap_or_else(|| json!({}));
            let page = self.request("tools/list", params, CONNECT_TIMEOUT)?;
            tools.extend(page["tools"].as_array().into_iter().flatten().filter_map(tool_info));
            cursor = page["nextCursor"].as_str().filter(|c| !c.is_empty()).map(str::to_string);
            if cursor.is_none() {
                break;
            }
        }
        Ok(tools)
    }

    /// Runs a tool: its `tools/call` result (see `render` for its content).
    /// Err is a failure to get any answer.
    pub fn call_tool(&self, tool: &str, arguments: &Value) -> Result<Value, String> {
        self.request("tools/call", json!({ "name": tool, "arguments": arguments }), self.call_timeout)
    }

    fn request(&self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let mut state = self.state.lock().unwrap();
        state.next_id += 1;
        let id = state.next_id;
        let message = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let reply = match &mut state.conn {
            Conn::Stdio { stdin, lines, errors, .. } => self.ask_program(stdin, lines, errors, &message, id, timeout)?,
            Conn::Http(web) => web.ask(&message, Some(id), timeout)?,
        };
        match reply.get("error").filter(|e| !e.is_null()) {
            Some(error) => Err(error["message"].as_str().map(str::to_string).unwrap_or_else(|| error.to_string())),
            None => Ok(reply["result"].clone()),
        }
    }

    fn notify(&self, method: &str, params: Value) {
        let mut state = self.state.lock().unwrap();
        let message = json!({ "jsonrpc": "2.0", "method": method, "params": params });
        match &mut state.conn {
            Conn::Stdio { stdin, .. } => {
                let _ = writeln!(stdin, "{message}").and_then(|_| stdin.flush());
            }
            Conn::Http(web) => {
                let _ = web.ask(&message, None, Duration::from_secs(15));
            }
        }
    }

    fn ask_program(
        &self,
        stdin: &mut ChildStdin,
        lines: &Receiver<String>,
        errors: &Arc<Mutex<String>>,
        message: &Value,
        id: u64,
        timeout: Duration,
    ) -> Result<Value, String> {
        let gone = || {
            let said = errors.lock().unwrap().trim().to_string();
            if said.is_empty() {
                "the server's program stopped".to_string()
            } else {
                format!("the server's program stopped: {}", one_line(&said, 300))
            }
        };
        if writeln!(stdin, "{message}").and_then(|_| stdin.flush()).is_err() {
            // Give its last words a moment to arrive.
            std::thread::sleep(Duration::from_millis(100));
            return Err(gone());
        }
        let give_up = |stdin: &mut ChildStdin, why: String| {
            let cancel = json!({ "jsonrpc": "2.0", "method": "notifications/cancelled", "params": { "requestId": id } });
            let _ = writeln!(stdin, "{cancel}").and_then(|_| stdin.flush());
            Err(why)
        };
        let deadline = Instant::now() + timeout;
        loop {
            if self.stop.requested() {
                return give_up(stdin, "stopped by the user".to_string());
            }
            if Instant::now() >= deadline {
                return give_up(stdin, format!("no answer within {} s", timeout.as_secs()));
            }
            let line = match lines.recv_timeout(Duration::from_millis(50)) {
                Ok(line) => line,
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => {
                    std::thread::sleep(Duration::from_millis(100));
                    return Err(gone());
                }
            };
            // Anything that isn't a protocol message (a log line) is skipped.
            let Ok(incoming) = serde_json::from_str::<Value>(&line) else { continue };
            if let Some(method) = incoming["method"].as_str() {
                // The server asking us something. Notifications need no answer.
                if let Some(their_id) = incoming.get("id").filter(|i| !i.is_null()) {
                    let answer = self.answer_server(method, their_id);
                    let _ = writeln!(stdin, "{answer}").and_then(|_| stdin.flush());
                }
            } else if incoming["id"] == json!(id) {
                return Ok(incoming);
            }
        }
    }

    /// What rak says when a server asks it something.
    fn answer_server(&self, method: &str, id: &Value) -> Value {
        match method {
            "ping" => json!({ "jsonrpc": "2.0", "id": id, "result": {} }),
            "roots/list" => {
                let name = self.project.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let root = json!({ "uri": format!("file://{}", self.project.display()), "name": name });
                json!({ "jsonrpc": "2.0", "id": id, "result": { "roots": [root] } })
            }
            _ => json!({ "jsonrpc": "2.0", "id": id, "error": { "code": -32601, "message": format!("rak does not support {method}") } }),
        }
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        let Ok(mut state) = self.state.lock() else { return };
        if let Conn::Stdio { child, .. } = &mut state.conn {
            stop_program(child);
        }
    }
}

fn start_program(command: &str, args: &[String], env: &BTreeMap<String, String>, project: &Path) -> Result<Conn, String> {
    let mut program = Command::new(command);
    program.args(args).envs(env).current_dir(project).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    // Its own process group: Ctrl-C at the terminal stops the request, not the server.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        program.process_group(0);
    }
    let mut child = program.spawn().map_err(|e| format!("couldn't start `{command}`: {e}"))?;
    running::add(child.id());
    let stdin = child.stdin.take().ok_or("couldn't open the program's input")?;
    let stdout = child.stdout.take().ok_or("couldn't open the program's output")?;
    let stderr = child.stderr.take().ok_or("couldn't open the program's error output")?;

    let (sender, lines) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    let errors = Arc::new(Mutex::new(String::new()));
    let kept = errors.clone();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            let mut tail = kept.lock().unwrap();
            tail.push_str(&line);
            tail.push('\n');
            if tail.len() > 4_000 {
                let cut = tail.len() - 2_000;
                let cut = (cut..tail.len()).find(|i| tail.is_char_boundary(*i)).unwrap_or(tail.len());
                tail.drain(..cut);
            }
        }
    });
    Ok(Conn::Stdio { child, stdin, lines, errors })
}

/// Asks the program's whole process group to end, then makes sure. The
/// leader exiting is not enough: workers it started may still be running in
/// the group, so this waits until the group is empty before it returns.
fn stop_program(child: &mut Child) {
    running::remove(child.id());
    #[cfg(unix)]
    {
        // The leader's pid is the group id. While the leader is unreaped
        // (even as a zombie) that id stays allocated, so no unrelated process
        // can take it and `killpg` only reaches this group. So the leader is
        // not reaped until after the group has been signalled.
        // A server that ends at once is not kept waiting for: the grace is a
        // limit, not a pause, so quitting with several servers stays quick.
        let group = child.id() as libc::pid_t;
        unsafe { libc::killpg(group, libc::SIGTERM) };
        let deadline = Instant::now() + STOP_GRACE;
        while !leader_exited(group) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        unsafe { libc::killpg(group, libc::SIGKILL) };
        let _ = child.wait();
        // Reaped now: only look, never signal again. Workers may still be
        // dying after SIGKILL, so give them a bounded moment to leave the group.
        let deadline = Instant::now() + Duration::from_secs(1);
        while group_has_members(group) && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[cfg(not(unix))]
    {
        let _ = child.kill();
        for _ in 0..30 {
            if matches!(child.try_wait(), Ok(Some(_)) | Err(_)) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// True once the leader has exited, without reaping it (WNOWAIT), so its pid
/// stays allocated as the group id. Also true when it can't be waited for.
#[cfg(unix)]
fn leader_exited(pid: libc::pid_t) -> bool {
    // Zeroed first: with WNOHANG and nothing to report, POSIX leaves si_signo
    // unset; a report sets it to SIGCHLD.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let waited = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT) };
    waited != 0 || info.si_signo == libc::SIGCHLD
}

/// True while any process is still in the group (EPERM also means one is).
#[cfg(unix)]
fn group_has_members(group: libc::pid_t) -> bool {
    if unsafe { libc::killpg(group, 0) } == 0 {
        return true;
    }
    std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
}

/// The process groups of the server programs running now, kept where a
/// signal handler can read them: quitting from Ctrl-C skips every `Drop`, so
/// the handler stops them itself with `stop_all_servers_now`.
mod running {
    use std::sync::atomic::{AtomicU32, Ordering};

    /// More servers than this at once are still stopped by `Drop`, just not
    /// from a signal handler.
    const SLOTS: usize = 64;
    pub static GROUPS: [AtomicU32; SLOTS] = [const { AtomicU32::new(0) }; SLOTS];

    pub fn add(group: u32) {
        let _ = GROUPS.iter().find(|slot| slot.compare_exchange(0, group, Ordering::SeqCst, Ordering::SeqCst).is_ok());
    }

    pub fn remove(group: u32) {
        let _ = GROUPS.iter().find(|slot| slot.compare_exchange(group, 0, Ordering::SeqCst, Ordering::SeqCst).is_ok());
    }
}

/// Stops every MCP server program this process started, at once: for a
/// signal handler about to `_exit`, where nothing gets dropped. Only does what
/// is safe there (atomic reads, `killpg`, `nanosleep`): asks each group to
/// end, gives them 300 ms as a normal stop does, then kills what is left.
#[cfg(unix)]
pub fn stop_all_servers_now() {
    let signal_all = |signal| {
        for slot in &running::GROUPS {
            let group = slot.load(std::sync::atomic::Ordering::SeqCst);
            if group != 0 {
                unsafe { libc::killpg(group as libc::pid_t, signal) };
            }
        }
    };
    if running::GROUPS.iter().all(|slot| slot.load(std::sync::atomic::Ordering::SeqCst) == 0) {
        return;
    }
    signal_all(libc::SIGTERM);
    let pause = libc::timespec { tv_sec: 0, tv_nsec: 300_000_000 };
    unsafe { libc::nanosleep(&pause, std::ptr::null_mut()) };
    signal_all(libc::SIGKILL);
}

/// Why a message to a web server got no reply.
enum Failure {
    /// 401 or 403: it wants a (new) sign-in.
    Refused,
    Other(String),
}

impl Web {
    /// One message to the server. With an `id`, waits for the reply to it.
    /// A token the server refuses is renewed once and the message sent again.
    fn ask(&mut self, message: &Value, id: Option<u64>, timeout: Duration) -> Result<Value, String> {
        let token = self.bearer(None)?;
        match self.send(message, id, timeout, token.as_deref()) {
            Ok(reply) => Ok(reply),
            Err(Failure::Other(why)) => Err(why),
            Err(Failure::Refused) if self.auth_file.is_none() => {
                Err(format!("{} refused the Authorization header given for it (401)", self.url))
            }
            Err(Failure::Refused) => {
                let Some(refused) = token else { return Err(oauth::sign_in_needed(&self.name, None)) };
                let renewed = self.bearer(Some(&refused))?;
                if renewed.as_deref().is_none_or(|t| t == refused) {
                    return Err(oauth::sign_in_needed(&self.name, Some("the sign-in has ended")));
                }
                match self.send(message, id, timeout, renewed.as_deref()) {
                    Ok(reply) => Ok(reply),
                    Err(Failure::Refused) => Err(oauth::sign_in_needed(&self.name, Some("the server refused the new token"))),
                    Err(Failure::Other(why)) => Err(why),
                }
            }
        }
    }

    /// The token to send, if there is a browser sign-in for this server:
    /// the one in hand while it is good, else from the file (renewed there).
    fn bearer(&mut self, refused: Option<&str>) -> Result<Option<String>, String> {
        let Some(file) = &self.auth_file else { return Ok(None) };
        if let Some(token) = self.token.as_ref().filter(|t| t.usable(refused)) {
            return Ok(Some(token.value.clone()));
        }
        // No file: never signed in here. Nothing is read or locked.
        if !file.exists() {
            return Ok(None);
        }
        self.token = oauth::access_token(file, &self.url, refused).map_err(|why| oauth::sign_in_needed(&self.name, Some(&why)))?;
        Ok(self.token.as_ref().map(|t| t.value.clone()))
    }

    fn send(&mut self, message: &Value, id: Option<u64>, timeout: Duration, token: Option<&str>) -> Result<Value, Failure> {
        let url = &self.url;
        let mut request = self
            .http
            .post(url)
            .timeout(timeout)
            .set("Content-Type", "application/json")
            .set("Accept", "application/json, text/event-stream");
        if self.ready {
            request = request.set("MCP-Protocol-Version", PROTOCOL);
        }
        if let Some(session) = self.session.as_deref() {
            request = request.set("Mcp-Session-Id", session);
        }
        for (name, value) in &self.headers {
            request = request.set(name, value);
        }
        if let Some(token) = token {
            request = request.set("Authorization", &format!("Bearer {token}"));
        }
        let response = match request.send_string(&message.to_string()) {
            Ok(response) => response,
            Err(ureq::Error::Status(401 | 403, _)) => return Err(Failure::Refused),
            Err(ureq::Error::Status(code, response)) => {
                return Err(Failure::Other(format!(
                    "{url} answered {code}: {}",
                    one_line(&response.into_string().unwrap_or_default(), 200)
                )));
            }
            Err(ureq::Error::Transport(t)) => return Err(Failure::Other(format!("could not reach {url}: {t}"))),
        };
        if let Some(given) = response.header("Mcp-Session-Id") {
            self.session = Some(given.to_string());
        }
        let Some(id) = id else { return Ok(Value::Null) };
        let is_ours = |v: &Value| v["id"] == json!(id) && v.get("method").is_none();
        if response.content_type() == "text/event-stream" {
            for line in BufReader::new(response.into_reader()).lines().map_while(Result::ok) {
                let Some(data) = line.strip_prefix("data:") else { continue };
                if let Some(reply) = serde_json::from_str::<Value>(data.trim()).ok().filter(is_ours) {
                    return Ok(reply);
                }
            }
            return Err(Failure::Other(format!("{url} ended its answer without the reply")));
        }
        let body: Value = response.into_json().map_err(|e| Failure::Other(format!("unreadable answer from {url}: {e}")))?;
        Some(body).filter(is_ours).ok_or_else(|| Failure::Other(format!("{url} answered something else than the reply")))
    }
}

/// Pure — unit-tested. One entry of `tools/list`.
pub fn tool_info(tool: &Value) -> Option<ToolInfo> {
    let name = tool["name"].as_str().filter(|n| !n.is_empty())?.to_string();
    let mut schema = match &tool["inputSchema"] {
        Value::Object(schema) => Value::Object(schema.clone()),
        _ => json!({}),
    };
    // Model servers want an object schema with its properties named.
    schema["type"] = json!("object");
    if !schema["properties"].is_object() {
        schema["properties"] = json!({});
    }
    let description = tool["description"].as_str().unwrap_or("").trim();
    let description = if description.chars().count() > MAX_DESCRIPTION_CHARS {
        description.chars().take(MAX_DESCRIPTION_CHARS).collect::<String>() + "…"
    } else {
        description.to_string()
    };
    Some(ToolInfo { name, description, schema, read_only: tool["annotations"]["readOnlyHint"] == true })
}

/// Pure — unit-tested. A `tools/call` result as text for the model, images
/// and audio as placeholders.
pub fn result_text(result: &Value) -> String {
    render(result, &mut |kind, mime, _data| format!("[{kind} not shown: {mime}]"))
}

/// A `tools/call` result as text for the model; `media` gives the text for
/// each image or audio item, from its kind ("image"), type and base64 data.
pub fn render(result: &Value, media: &mut dyn FnMut(&str, &str, &str) -> String) -> String {
    let mut parts: Vec<String> = Vec::new();
    for item in result["content"].as_array().into_iter().flatten() {
        let part = match item["type"].as_str().unwrap_or("") {
            "text" => item["text"].as_str().unwrap_or("").to_string(),
            kind @ ("image" | "audio") => {
                media(kind, item["mimeType"].as_str().unwrap_or("unknown type"), item["data"].as_str().unwrap_or(""))
            }
            "resource" => match item["resource"]["text"].as_str() {
                Some(text) => text.to_string(),
                None => format!("[resource {}]", item["resource"]["uri"].as_str().unwrap_or("")),
            },
            "resource_link" => format!("[link {}]", item["uri"].as_str().unwrap_or("")),
            _ => continue,
        };
        if !part.is_empty() {
            parts.push(part);
        }
    }
    let mut text = parts.join("\n");
    if text.is_empty() {
        if let Some(structured) = result.get("structuredContent").filter(|s| !s.is_null()) {
            text = structured.to_string();
        }
    }
    if text.is_empty() {
        return "(the tool returned nothing)".to_string();
    }
    let length = text.chars().count();
    if length > MAX_RESULT_CHARS {
        text = text.chars().take(MAX_RESULT_CHARS).collect::<String>()
            + &format!("\n[cut: {} more characters not shown]", length - MAX_RESULT_CHARS);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tool_entries_become_tools_with_an_object_schema() {
        let info = tool_info(&json!({ "name": "search", "description": " Find things. ", "annotations": { "readOnlyHint": true },
            "inputSchema": { "type": "object", "properties": { "q": { "type": "string" } }, "required": ["q"] } }))
        .unwrap();
        assert_eq!((info.name.as_str(), info.description.as_str(), info.read_only), ("search", "Find things.", true));
        assert_eq!(info.schema["required"][0], "q");
        let bare = tool_info(&json!({ "name": "now" })).unwrap();
        assert_eq!(bare.schema, json!({ "type": "object", "properties": {} }));
        assert!(!bare.read_only, "no hint: it asks");
        assert!(tool_info(&json!({ "description": "nameless" })).is_none());
        let long = tool_info(&json!({ "name": "x", "description": "d".repeat(5_000) })).unwrap();
        assert_eq!(long.description.chars().count(), MAX_DESCRIPTION_CHARS + 1);
    }

    #[cfg(unix)]
    #[test]
    fn shutdown_also_stops_a_worker_that_ignores_term() {
        use std::io::Read;
        use std::os::unix::process::CommandExt;
        // The program's worker ignores TERM and inherits the program's stdout,
        // so the pipe stays open for as long as the worker lives. The leader
        // exits at once and is left unreaped, as a zombie, before shutdown.
        let mut command = Command::new("/bin/sh");
        command
            .args(["-c", "trap '' TERM; sleep 30 & echo started; exit 0"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0);
        let mut child = command.spawn().expect("spawn sh");
        let mut stdout = BufReader::new(child.stdout.take().expect("stdout"));
        let mut first = String::new();
        stdout.read_line(&mut first).expect("read first line");
        assert_eq!(first.trim(), "started");

        // Wait for the leader to exit without reaping it (WNOWAIT): its pid
        // then stays allocated as the group id, as in production.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let waited = unsafe { libc::waitid(libc::P_PID, child.id() as _, &mut info, libc::WEXITED | libc::WNOWAIT) };
        assert_eq!(waited, 0, "waitid on the leader");

        // The read ends at EOF only when every process holding the pipe's
        // write end has gone, so EOF is the proof the worker is gone. No pid
        // is polled: a dead worker may linger as a zombie.
        let (done, eof) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut rest = Vec::new();
            let _ = stdout.read_to_end(&mut rest);
            let _ = done.send(());
        });

        stop_program(&mut child);

        eof.recv_timeout(Duration::from_secs(5)).expect("the worker still holds the program's output after shutdown (no EOF)");
    }

    #[cfg(unix)]
    fn spawn_in_group(script: &str) -> Child {
        use std::io::Read;
        use std::os::unix::process::CommandExt;
        let mut child = Command::new("/bin/sh")
            .args(["-c", script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .expect("spawn sh");
        // Wait until the script is running (its trap set) before stopping it.
        let mut byte = [0u8; 1];
        child.stdout.as_mut().expect("stdout").read_exact(&mut byte).expect("read ready byte");
        child
    }

    /// The grace is a limit, not a pause: a server that ends on TERM is not
    /// waited for, so quitting with several servers stays quick.
    #[cfg(unix)]
    #[test]
    fn a_server_that_ends_on_term_is_stopped_without_waiting_out_the_grace() {
        let mut child = spawn_in_group("echo r; exec sleep 30");
        let started = Instant::now();
        stop_program(&mut child);
        assert!(started.elapsed() < STOP_GRACE, "took {:?}", started.elapsed());
    }

    #[cfg(unix)]
    #[test]
    fn a_server_that_ignores_term_is_killed_when_the_grace_runs_out() {
        let mut child = spawn_in_group("trap '' TERM; echo r; while :; do sleep 1; done");
        let started = Instant::now();
        stop_program(&mut child);
        assert!(started.elapsed() >= STOP_GRACE, "killed before the grace: {:?}", started.elapsed());
        assert!(started.elapsed() < STOP_GRACE + Duration::from_secs(2), "took {:?}", started.elapsed());
        assert!(matches!(child.try_wait(), Ok(Some(_)) | Err(_)), "the server is still running");
    }

    #[test]
    fn results_become_text_and_long_ones_are_cut() {
        let result = json!({ "content": [
            { "type": "text", "text": "first" },
            { "type": "image", "data": "…", "mimeType": "image/png" },
            { "type": "resource", "resource": { "uri": "file:///a", "text": "inside" } },
            { "type": "resource_link", "uri": "file:///b" } ] });
        assert_eq!(result_text(&result), "first\n[image not shown: image/png]\ninside\n[link file:///b]");
        assert_eq!(result_text(&json!({ "content": [], "structuredContent": { "n": 1 } })), "{\"n\":1}");
        assert_eq!(result_text(&json!({ "content": [] })), "(the tool returned nothing)");
        let long = result_text(&json!({ "content": [{ "type": "text", "text": "x".repeat(MAX_RESULT_CHARS + 500) }] }));
        assert!(long.ends_with("[cut: 500 more characters not shown]"));
    }
}
