//! The agent loop: ask the model, run the tools it calls, give it the results,
//! repeat until it answers without calling a tool.

use crate::compact;
use crate::fallback::{self, Failure, Next};
use crate::interrupt::Stop;
use crate::provider::{Model, ModelError, Reply, Usage};
use crate::text::grouped;
use crate::tools::{definition, Image, Tool};
use serde_json::{json, Value};
use std::path::Path;
use std::time::{Duration, Instant};

pub struct Config {
    pub system_prompt: String,
    /// Model calls allowed for one request.
    pub max_turns: usize,
    /// The model's context window in tokens. Old tool output is dropped as the
    /// conversation nears it.
    pub context_window: usize,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Approval {
    Yes,
    No,
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    Done,
    /// The turn limit was reached; the answer is the model's own summary.
    MaxTurns,
    /// The request's input-token budget (`Agent::input_budget`) ran out; the
    /// answer is what the model found by then.
    OverBudget,
    /// The person said no to this tool (or nobody was there to ask).
    Refused {
        tool: String,
    },
    /// The model kept making the same call with the same result.
    Loop,
    /// The person stopped the request (Ctrl-C).
    Stopped,
    Failed(String),
}

#[derive(Debug)]
pub struct RunResult {
    pub outcome: Outcome,
    pub answer: String,
    pub turns: usize,
}

pub enum Event<'a> {
    /// A request is on its way to the model; nothing has come back yet.
    Calling,
    /// That request ended, with a reply or an error.
    Replied,
    ModelCalled {
        turn: usize,
        usage: Usage,
        millis: u128,
    },
    Retrying {
        attempt: usize,
        error: &'a str,
    },
    /// A piece of the model's text as it arrives (only when `stream` is on).
    Delta(&'a str),
    /// Text the model wrote alongside tool calls, whole.
    Text(&'a str),
    ToolStarted {
        name: &'a str,
        args: &'a Value,
    },
    ToolFinished {
        name: &'a str,
        ok: bool,
        denied: bool,
        text: &'a str,
        millis: u128,
    },
    Note(&'a str),
    /// The model in use failed and the agent carried on with another.
    FellBack {
        /// The model now in use: "anthropic · claude-sonnet-5-5".
        to: &'a str,
        /// The error the last one gave.
        why: &'a str,
        failure: Failure,
    },
}

const STOP_NOTE: &str = "Not run: the user stopped the request.";

pub const REFUSAL_NOTE: &str = "Not run: the user said no to this. Do not retry it and do not do the same \
    thing another way. Wait for the user's next message.";

const MAX_RETRIES: usize = 5;
const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(8);
/// The same call with the same result this many times in a row draws a warning…
const LOOP_WARN: usize = 3;
/// …and this many ends the request.
const LOOP_STOP: usize = 6;
/// Fetches of one public URL in a request (fetch_url, curl, wget) from which
/// each draws a note to change approach: the calls differ, so the loop check
/// above misses them.
const REFETCH_WARN: usize = 5;

/// Pure — unit-tested. The public URL a call fetches: fetch_url's `url`, or
/// the first http(s) address in a run_shell command that uses curl or wget.
/// Normalized (no fragment, no trailing `/` or `index.html`) so variants
/// count as one. Local addresses are left out: testing a server you are
/// building means fetching it many times.
fn fetched_url(tool: &str, args: &Value) -> Option<String> {
    let raw = match tool {
        "fetch_url" => args["url"].as_str()?.trim().to_string(),
        "run_shell" => {
            let command = args["command"].as_str()?;
            let words: Vec<&str> = command.split(|c: char| c.is_whitespace() || c == '|' || c == ';' || c == '&').collect();
            if !words.iter().any(|w| matches!(*w, "curl" | "wget")) {
                return None;
            }
            let start = command.find("http://").or_else(|| command.find("https://"))?;
            command[start..].split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '|' | ';' | ')')).next()?.to_string()
        }
        _ => return None,
    };
    let url = raw.split('#').next()?.trim_end_matches("index.html").trim_end_matches('/').to_string();
    let host = url.split_once("://")?.1.split(['/', '?']).next()?.to_ascii_lowercase();
    let host = host.rsplit_once(':').filter(|(_, port)| port.chars().all(|c| c.is_ascii_digit())).map_or(host.as_str(), |(h, _)| h);
    let local = host == "localhost" || host.ends_with(".localhost") || host.starts_with("127.") || host == "0.0.0.0" || host == "[::1]";
    (!local && !host.is_empty()).then_some(url)
}
/// Tool results in the most recent messages are never dropped.
const KEEP_RECENT: usize = 8;
/// Characters counted as one token when sizing the conversation against the
/// window. Low on purpose (code runs nearer 3.5–4): better early than over.
const CHARS_PER_TOKEN: usize = 3;
const DROPPED: &str = "[earlier output removed to save context; run the tool again if you need it]";

/// Tools the model doesn't see until it loads them with `load_tools` — an
/// MCP server's, say. From SwiftAgentKit's DeferredToolGroup: the prompt
/// carries one line per group, and a group's definitions are sent only once
/// it is loaded. Its tools stay runnable all along.
#[derive(Debug, Clone, PartialEq)]
pub struct ToolGroup {
    /// What the model passes to `load_tools` (the MCP server's name).
    pub id: String,
    /// One line: what the group lets the agent do.
    pub description: String,
    /// The tools in the group, by the names the model sees.
    pub tools: Vec<String>,
}

const LOAD_TOOLS: &str = "load_tools";

fn load_tools_definition() -> Value {
    json!({
        "type": "function",
        "function": {
            "name": LOAD_TOOLS,
            "description": "Load the tools of one or more tool groups listed under \"Tool groups you can load\" in your \
                instructions. Their tools become available from your next step and stay available for the rest of \
                the conversation. Load a group before using its tools; load several at once when a task needs them.",
            "parameters": {
                "type": "object",
                "properties": { "groups": { "type": "array", "items": { "type": "string" }, "description": "Group ids to load, e.g. [\"github\"]." } },
                "required": ["groups"]
            }
        }
    })
}

/// Pure — unit-tested. The system prompt's list of groups, sorted, the same
/// whatever is loaded, so the prompt stays the same from call to call.
pub fn group_index(groups: &[ToolGroup]) -> String {
    if groups.is_empty() {
        return String::new();
    }
    let mut sorted: Vec<&ToolGroup> = groups.iter().collect();
    sorted.sort_by(|a, b| a.id.cmp(&b.id));
    let lines: Vec<String> = sorted.iter().map(|g| format!("- {}: {} ({} tools)", g.id, g.description, g.tools.len())).collect();
    format!("\n\nTool groups you can load (call load_tools with their ids before using them):\n{}", lines.join("\n"))
}

/// Small-window mode (a window of `SMALL_WINDOW` tokens or fewer): fewer
/// tool definitions, a shorter prompt and a cap on each tool result. Applied
/// while the window is small: from the start of a request, or from the next
/// model call when the window drops into it during one (the re-check, a
/// fallback); undone the same way when the window goes back above it.
pub struct SmallWindow {
    /// Hidden until loaded in this mode, beside the groups hidden always.
    pub groups: Vec<ToolGroup>,
    /// Prompt text left out in this mode (notes for tools now in groups).
    pub left_out: Vec<String>,
    /// Added to the prompt in this mode, before the groups' index.
    pub line: String,
    /// Sets (Some) or clears (None) the cap on one tool result's characters.
    pub set_cap: Box<dyn Fn(Option<usize>)>,
    applied: bool,
    /// The cap last passed to `set_cap`.
    cap: Option<usize>,
}

impl SmallWindow {
    pub fn new(groups: Vec<ToolGroup>, left_out: Vec<String>, line: String, set_cap: Box<dyn Fn(Option<usize>)>) -> Self {
        SmallWindow { groups, left_out, line, set_cap, applied: false, cap: None }
    }
}

/// Asked before a tool that changes something runs.
type ApproveFn = Box<dyn FnMut(&str, &Value) -> Approval>;

/// Asked when the model gives its final answer, with whether the request
/// changed a file or ran a command: a note sends it back to work.
pub type FinishCheck = Box<dyn FnMut(bool) -> Option<String>>;

/// Sees the text of every reply the model sends (never tool output): returns
/// what it ticked off, to show the person, and a note for the model, if any.
pub type ReplyTextHook = Box<dyn FnMut(&str) -> (Vec<String>, Option<String>)>;

/// The task list as it stands now, for a summary to keep (None: no list).
pub type TaskListNow = Box<dyn Fn() -> Option<String>>;

pub struct Agent {
    model: Box<dyn Model>,
    tools: Vec<Box<dyn Tool>>,
    config: Config,
    /// The conversation, in chat-completions shape. Kept between requests.
    pub messages: Vec<Value>,
    pub usage: Usage,
    pub tool_calls: usize,
    pub retry_base: Duration,
    /// Ask the model for its text piece by piece and pass each on as `Event::Delta`.
    pub stream: bool,
    /// Set from outside (Ctrl-C) to end the request at the next step.
    pub stop: Stop,
    /// Input tokens of the latest model call: how full the context is.
    pub last_prompt_tokens: u64,
    /// The server was asked, after this model's first call, what window it
    /// really runs (`Model::running_window`).
    window_checked: bool,
    /// The call the next one is compared with for a cut prompt: (tokens
    /// sent by rak's estimate, tokens the server counted).
    last_sent: Option<(usize, u64)>,
    /// How many messages there were at the latest call: what came after is new.
    sent_len: usize,
    /// Something was trimmed or summarized since the latest call: the next
    /// call's count can't be compared with it.
    trimmed_since_call: bool,
    /// A cut prompt was found and said for this model; it is said once.
    cut_warned: bool,
    /// Where the window in use came from when the agent changed it (the
    /// re-check after a model's first call, a cut prompt). None: as set from outside.
    pub window_source: Option<&'static str>,
    /// What the model is told when the user says no to a tool call.
    /// `REFUSAL_NOTE` unless changed (rak adds a hint to keep the lesson).
    pub refusal_note: String,
    /// Asked when the model gives its final answer: a note sends it back to
    /// work (rak: steps still open in the task list). Should say something
    /// only once per request, or the model never gets to finish.
    /// Given the files this request changed.
    pub finish_check: Option<FinishCheck>,
    /// Sees each reply's text (the task list reads `[done: n]` markers here).
    pub reply_text: Option<ReplyTextHook>,
    /// The live task list, kept by a summary in place of the stale tool result.
    pub task_list_now: Option<TaskListNow>,
    /// Asked for another model when the one in use fails (rak builds it from
    /// the key file). None: a failure ends the request, as before.
    pub fallback: Option<fallback::Hook>,
    /// Every model fallen back to, in order, since the agent was made.
    pub switches: Vec<String>,
    /// Input tokens one request may spend (delegate's helpers have one): past
    /// three quarters the model is told to wrap up; at the budget it must
    /// answer with what it has. None: no budget.
    pub input_budget: Option<u64>,
    /// The time this run has (`--time-limit`), from the moment given: the task
    /// says how long there is, and past 70% and 90% the model is told how
    /// much is left. None: no limit.
    pub time_limit: Option<(Instant, Duration)>,
    /// Review before the first final answer of a request that changed something:
    /// the model is sent back once to check each requirement, rule and symptom
    /// in the request and its docs against a check it ran. rak sets it for a
    /// one-off run with --review, not in a chat.
    pub review: bool,
    /// Whether the model sees images (None: unknown), and the vision model
    /// that looks for it when it can't: a tool's image (an MCP screenshot,
    /// say) is shown, described, or left out with a note (see `take_image`).
    pub sees_images: Option<bool>,
    pub vision: Option<std::sync::Arc<std::sync::Mutex<crate::vision::Vision>>>,
    /// Groups hidden until loaded, and the ids loaded so far in this conversation.
    groups: Vec<ToolGroup>,
    /// What changes in a small window (`SmallWindow`). None: nothing does.
    pub small_window: Option<SmallWindow>,
    loaded: Vec<String>,
    /// Tool outputs removed to save context, readable again by id.
    artifacts: crate::artifacts::Artifacts,
    /// Where saved routines are (the first wins a name); empty: no routines.
    routine_folders: Vec<std::path::PathBuf>,
    /// The project's hand-over check (`## Gate` in its rules), when it has one.
    pub gate: Option<crate::notes::Gate>,
    /// The latest request changed a file or ran a command.
    acted: bool,
    /// The files the latest request wrote or edited, in order, each once.
    changed: Vec<String>,
    approve: ApproveFn,
    on_event: Box<dyn for<'a> FnMut(&Event<'a>)>,
}

impl Agent {
    pub fn new(model: Box<dyn Model>, tools: Vec<Box<dyn Tool>>, config: Config) -> Self {
        let messages = vec![json!({ "role": "system", "content": config.system_prompt })];
        Agent {
            model,
            tools,
            config,
            messages,
            usage: Usage::default(),
            tool_calls: 0,
            retry_base: Duration::from_secs(1),
            stream: false,
            stop: Stop::new(),
            last_prompt_tokens: 0,
            window_checked: false,
            last_sent: None,
            sent_len: 0,
            trimmed_since_call: false,
            cut_warned: false,
            window_source: None,
            refusal_note: REFUSAL_NOTE.to_string(),
            finish_check: None,
            reply_text: None,
            task_list_now: None,
            fallback: None,
            input_budget: None,
            time_limit: None,
            review: false,
            sees_images: None,
            vision: None,
            switches: Vec::new(),
            groups: Vec::new(),
            small_window: None,
            loaded: Vec::new(),
            artifacts: Default::default(),
            routine_folders: Vec::new(),
            gate: None,
            acted: false,
            changed: Vec::new(),
            approve: Box::new(|_, _| Approval::Yes),
            on_event: Box::new(|_| {}),
        }
    }

    /// Asked before every tool that changes files or runs commands.
    pub fn on_approval(&mut self, approve: impl FnMut(&str, &Value) -> Approval + 'static) {
        self.approve = Box::new(approve);
    }

    pub fn on_event(&mut self, on_event: impl for<'a> FnMut(&Event<'a>) + 'static) {
        self.on_event = Box::new(on_event);
    }

    pub fn tool_names(&self) -> Vec<&str> {
        self.tools.iter().map(|t| t.name()).collect()
    }

    pub fn tools(&self) -> &[Box<dyn Tool>] {
        &self.tools
    }

    /// More tools, for the requests still to come (MCP servers that
    /// finished connecting after the chat's prompt was shown).
    pub fn add_tools(&mut self, mut tools: Vec<Box<dyn Tool>>) {
        self.tools.append(&mut tools);
    }

    /// Hide these groups' tools until the model loads them; the system prompt
    /// gets their index. Call before the first request.
    pub fn defer(&mut self, groups: Vec<ToolGroup>) {
        let index = group_index(&groups);
        self.config.system_prompt.push_str(&index);
        self.groups = groups;
        self.loaded.clear();
        self.refresh_system();
    }

    /// More groups to hide in small-window mode only (MCP servers that
    /// connected after the chat began).
    pub fn defer_in_small_window(&mut self, mut groups: Vec<ToolGroup>) {
        let Some(small) = self.small_window.as_mut() else { return };
        small.groups.append(&mut groups);
        self.refresh_system();
    }

    /// The groups hidden now: the ones hidden always; in small-window mode
    /// its own first (one per id), then any hidden-always group whose tools
    /// they don't already hide (a large MCP server is in both, by two ids).
    fn active_groups(&self) -> Vec<ToolGroup> {
        let Some(small) = self.small_window.as_ref().filter(|s| s.applied) else { return self.groups.clone() };
        let mut groups: Vec<ToolGroup> = Vec::new();
        for group in &small.groups {
            if !groups.iter().any(|g| g.id == group.id) {
                groups.push(group.clone());
            }
        }
        let covered = |name: &String| small.groups.iter().any(|g| g.tools.contains(name));
        for group in &self.groups {
            if !group.tools.iter().all(covered) && !groups.iter().any(|g| g.id == group.id) {
                groups.push(group.clone());
            }
        }
        groups
    }

    /// The system message from the prompt: as it is, or in small-window
    /// mode without its left-out notes and with the mode's line and index.
    fn refresh_system(&mut self) {
        let mut prompt = self.config.system_prompt.clone();
        if let Some(small) = self.small_window.as_ref().filter(|s| s.applied) {
            let index = group_index(&self.groups);
            if !index.is_empty() {
                if let Some(at) = prompt.rfind(&index) {
                    prompt.replace_range(at..at + index.len(), "");
                }
            }
            for text in small.left_out.iter().filter(|t| !t.is_empty()) {
                if let Some(at) = prompt.find(text.as_str()) {
                    prompt.replace_range(at..at + text.len(), "");
                }
            }
            prompt.push_str(&small.line);
            prompt.push_str(&group_index(&self.active_groups()));
        }
        self.messages[0] = json!({ "role": "system", "content": prompt });
    }

    /// At the start of a request, and whenever the window may have changed
    /// during one (the re-check, a cut, a fallback): small-window mode on for
    /// a small window (the result cap set for it), off above it. True when
    /// the mode turned on or off: the tool definitions to send changed.
    fn update_small_window(&mut self) -> bool {
        let window = self.config.context_window;
        let Some(small) = self.small_window.as_mut() else { return false };
        let small_now = window <= SMALL_WINDOW;
        let cap = if small_now { crate::tools::small_window_cap(window) } else { None };
        if cap != small.cap {
            small.cap = cap;
            (small.set_cap)(cap);
        }
        if small_now == small.applied {
            return false;
        }
        small.applied = small_now;
        self.refresh_system();
        true
    }

    /// Puts the person's profile block in the instructions in place of
    /// `old` (the block there now, empty when none), for the requests still
    /// to come: a profile written or changed during the chat.
    pub fn set_profile(&mut self, old: &str, new: &str) {
        match self.config.system_prompt.find(old).filter(|_| !old.is_empty()) {
            Some(at) => self.config.system_prompt.replace_range(at..at + old.len(), new),
            None => self.config.system_prompt.push_str(new),
        }
        self.refresh_system();
    }

    /// Puts a tool in, in place of one with its name when there is one (a
    /// tool of the user's own, saved or changed during the chat).
    pub fn replace_tool(&mut self, tool: Box<dyn Tool>) {
        self.tools.retain(|have| have.name() != tool.name());
        self.tools.push(tool);
    }

    /// Takes a tool out. Returns whether it was there.
    pub fn remove_tool(&mut self, name: &str) -> bool {
        let before = self.tools.len();
        self.tools.retain(|have| have.name() != name);
        self.tools.len() < before
    }

    /// More groups to hide until loaded, beside the ones there already (a
    /// server added or connected after the chat began). What is loaded stays
    /// loaded; the system prompt's index is rewritten to list them all.
    pub fn defer_more(&mut self, mut groups: Vec<ToolGroup>) {
        if groups.is_empty() {
            return;
        }
        let old = group_index(&self.groups);
        if !old.is_empty() {
            if let Some(at) = self.config.system_prompt.rfind(&old) {
                self.config.system_prompt.replace_range(at..at + old.len(), "");
            }
        }
        self.groups.append(&mut groups);
        self.config.system_prompt.push_str(&group_index(&self.groups));
        self.refresh_system();
    }

    /// Offer the routines saved in these folders through `run_routine`.
    pub fn enable_routines(&mut self, folders: Vec<std::path::PathBuf>) {
        self.routine_folders = folders;
    }

    /// Whether the latest request changed a file or ran a command.
    pub fn acted(&self) -> bool {
        self.acted
    }

    /// The files the latest request wrote or edited (as the model named them).
    pub fn changed_files(&self) -> &[String] {
        &self.changed
    }

    /// One question to the model on the side, outside the conversation (the
    /// notes update). Its tokens count in `usage`. None when it fails.
    pub fn aside(&mut self, prompt: &str) -> Option<String> {
        let request = [json!({ "role": "user", "content": prompt })];
        let reply = self.model.chat(&request, &[]).ok()?;
        self.usage.add(reply.usage);
        Some(reply.content)
    }

    /// A tool's image, for this model: back to be shown when it sees; when
    /// it can't, the vision model's description added to the tool's `text`
    /// instead, or, with no vision model, a note that it was left out.
    fn take_image(&mut self, image: Image, text: &mut String) -> Option<Image> {
        let vision = self.vision.clone().filter(|v| v.lock().is_ok_and(|v| v.active));
        if let Some(vision) = vision {
            let Ok(mut vision) = vision.lock() else { return None };
            (self.on_event)(&Event::Note("the vision model looked at a tool's image"));
            match vision.describe(&[image], "") {
                Ok(description) => text.push_str(&format!(
                    "\n[You cannot see images, so the vision model {} looked at this one for you:]\n{description}",
                    vision.name
                )),
                Err(why) => text.push_str(&format!("\n[The vision model could not look at the image: {why}]")),
            }
            return None;
        }
        if self.sees_images == Some(false) {
            text.push_str("\n[This model cannot see images, so the image was left out.]");
            return None;
        }
        Some(image)
    }

    /// The groups loaded in this conversation.
    pub fn loaded_groups(&self) -> &[String] {
        &self.loaded
    }

    /// The tool definitions sent now: every tool not in an unloaded group,
    /// then `load_tools` while groups exist, then each loaded group's tools in
    /// load order, so loading never moves what came before.
    fn definitions(&self) -> Vec<Value> {
        let groups = self.active_groups();
        let hidden: Vec<&str> = groups.iter().flat_map(|g| g.tools.iter().map(String::as_str)).collect();
        let mut out: Vec<Value> = self.tools.iter().filter(|t| !hidden.contains(&t.name())).map(|t| definition(t.as_ref())).collect();
        if !self.routine_folders.is_empty() {
            let saved = crate::routines::all(&self.routine_folders);
            if !saved.is_empty() {
                out.push(crate::routines::run_definition(&saved));
            }
        }
        if !groups.is_empty() {
            out.push(load_tools_definition());
        }
        for id in &self.loaded {
            let Some(group) = groups.iter().find(|g| &g.id == id) else { continue };
            out.extend(group.tools.iter().filter_map(|name| self.tools.iter().find(|t| t.name() == name)).map(|t| definition(t.as_ref())));
        }
        if !self.artifacts.is_empty() {
            out.extend(crate::artifacts::definitions());
        }
        out
    }

    /// `run_routine`: its steps one after another through `run_tool`, so each
    /// is approved like the model's own call; the first failure stops it.
    fn run_routine(&mut self, args: &Value, refused: &mut Option<String>) -> (bool, String) {
        let wanted = args["name"].as_str().unwrap_or("");
        let saved = crate::routines::all(&self.routine_folders);
        let Some(routine) = saved
            .iter()
            .find(|r| r["name"] == wanted)
            .or_else(|| saved.iter().find(|r| r["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(wanted))))
            .cloned()
        else {
            let known: Vec<&str> = saved.iter().filter_map(|r| r["name"].as_str()).collect();
            return (
                false,
                format!("No routine named '{wanted}'. Saved: {}.", if known.is_empty() { "none".to_string() } else { known.join(", ") }),
            );
        };
        let name = routine["name"].as_str().unwrap_or(wanted).to_string();
        let values = match crate::routines::inputs_for(&routine, &args["inputs"]) {
            Ok(values) => values,
            Err(missing) => {
                return (
                    false,
                    format!("Routine '{name}' needs: {}. Ask for the missing value, or take it from the conversation.", missing.join("; ")),
                )
            }
        };
        let steps = routine["steps"].as_array().cloned().unwrap_or_default();
        let mut report = Vec::new();
        for (index, step) in steps.iter().enumerate() {
            let tool = step["tool"].as_str().unwrap_or("");
            let label = step["note"]
                .as_str()
                .map(|n| crate::routines::fill(&json!(n), &values))
                .and_then(|v| v.as_str().map(String::from))
                .unwrap_or_else(|| tool.to_string());
            let (ok, text) = if tool == crate::routines::RUN {
                (false, "a routine cannot run another routine".to_string())
            } else if self.stop.requested() {
                (false, STOP_NOTE.to_string())
            } else {
                let filled = crate::routines::fill(&step["arguments"], &values);
                let (ok, text, _) = self.run_tool(tool, &filled.to_string(), refused);
                (ok, text)
            };
            if !ok || refused.is_some() {
                report.push(format!("{}. {label} → FAILED: {}", index + 1, crate::text::one_line(&text, 400)));
                let rest = steps.len() - index - 1;
                if rest > 0 {
                    report.push(format!("Stopped; {rest} step{} not run.", if rest == 1 { "" } else { "s" }));
                }
                return (false, format!("Routine '{name}':\n{}", report.join("\n")));
            }
            report.push(format!("{}. {label} → {}", index + 1, crate::text::one_line(&text, 160)));
        }
        crate::routines::mark_succeeded(&self.routine_folders, &name);
        (true, format!("Routine '{name}' completed.\n{}", report.join("\n")))
    }

    /// `load_tools`: what was loaded, already loaded, or unknown.
    fn load_groups(&mut self, args: &Value) -> (bool, String) {
        let ids: Vec<String> = match &args["groups"] {
            Value::Array(list) => list.iter().filter_map(Value::as_str).map(str::to_string).collect(),
            Value::String(one) => vec![one.clone()],
            _ => return (false, "Pass `groups`: a list of group ids.".to_string()),
        };
        let mut lines = Vec::new();
        let (mut already, mut unknown) = (Vec::new(), Vec::new());
        let groups = self.active_groups();
        for id in ids {
            match groups.iter().find(|g| g.id == id) {
                None => unknown.push(id),
                Some(_) if self.loaded.contains(&id) => already.push(id),
                Some(group) => {
                    lines.push(format!("Loaded {id}: {}. Available from your next step.", group.tools.join(", ")));
                    self.loaded.push(id);
                }
            }
        }
        if !already.is_empty() {
            lines.push(format!("Already loaded: {}.", already.join(", ")));
        }
        if !unknown.is_empty() {
            let mut available: Vec<&str> = groups.iter().map(|g| g.id.as_str()).collect();
            available.sort();
            lines.push(format!("No tool group named {}. Groups you can load: {}.", unknown.join(", "), available.join(", ")));
        }
        (unknown.is_empty() || lines.len() > 1, lines.join("\n"))
    }

    /// Another model from here on; the conversation so far comes along.
    pub fn set_model(&mut self, model: Box<dyn Model>) {
        self.model = model;
        self.window_checked = false;
        self.last_sent = None;
        self.cut_warned = false;
    }

    /// The model's context window in tokens, once it is known.
    pub fn set_context_window(&mut self, tokens: usize) {
        self.config.context_window = tokens;
        self.window_source = None;
    }

    /// The context window in use now: it may have been lowered during the
    /// session (`running_window`, a cut prompt).
    pub fn context_window(&self) -> usize {
        self.config.context_window
    }

    /// Forget the conversation; the standing instructions stay.
    pub fn clear(&mut self) {
        self.messages.truncate(1);
        self.loaded.clear();
        self.artifacts.clear();
        self.last_prompt_tokens = 0;
        self.last_sent = None;
    }

    /// The conversation without its system prompt: what a saved chat keeps.
    pub fn history(&self) -> &[Value] {
        &self.messages[1..]
    }

    /// Picks up a saved conversation under this agent's system prompt.
    pub fn restore(&mut self, history: Vec<Value>) {
        self.clear();
        self.messages.extend(history.into_iter().filter(|m| m["role"] != "system"));
    }

    fn stopped(&mut self, turn: usize) -> RunResult {
        // Keep the conversation well formed for the next request.
        if self.messages.last().is_some_and(|m| m["role"] == "user") {
            self.messages.push(json!({ "role": "assistant", "content": "(stopped by the user)" }));
        }
        RunResult { outcome: Outcome::Stopped, answer: String::new(), turns: turn }
    }

    pub fn run(&mut self, task: &str) -> RunResult {
        self.run_with_images(task, Vec::new())
    }

    /// A request with images the person attached, for a model that sees them:
    /// they go in the request's message, after its text.
    pub fn run_with_images(&mut self, task: &str, images: Vec<Image>) -> RunResult {
        // Reasoning a chat-completions server sent goes back only within the
        // request it belongs to (DeepSeek's rule); a new request drops it.
        for message in self.messages.iter_mut() {
            if message.get("native").is_some_and(|n| n.get(crate::provider::REASONING_FIELD).is_some()) {
                message.as_object_mut().map(|o| o.remove("native"));
            }
        }
        // The time there is goes in the task itself, so the prompt before it
        // stays the same (and cached) from run to run.
        let task = match self.time_limit {
            Some((start, limit)) => format!(
                "{task}\n\n[time note] You have {} for this task in all; work not saved by then is lost. \
                 Plan for it.",
                minutes(limit.saturating_sub(start.elapsed()))
            ),
            None => task.to_string(),
        };
        let content = if images.is_empty() {
            json!(task)
        } else {
            let mut parts = vec![json!({ "type": "text", "text": task })];
            parts.extend(images.iter().map(|image| json!({ "type": "image_url", "image_url": { "url": image.data_url() } })));
            Value::Array(parts)
        };
        self.messages.push(json!({ "role": "user", "content": content }));
        self.update_small_window();
        let mut time_warned = 0.0;
        let mut definitions = self.definitions();
        let limited = self.config.max_turns != usize::MAX;
        let nudge_at = (limited && self.config.max_turns >= 10).then(|| self.config.max_turns / 5 * 4);
        let input_at_start = self.usage.input;
        let mut budget_warned = false;
        let mut repeated: (String, usize) = (String::new(), 0);
        let mut fetches: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        let mut empty_replies = 0;
        // Tool errors from the latest step, and how often the model was asked
        // about them (SwiftAgentKit's repair retry).
        let mut failed: Vec<(String, String)> = Vec::new();
        let mut repairs = 0;
        let mut gate_asks = 0;
        let mut reviewed = false;
        self.acted = false;
        self.changed.clear();
        if let Some(gate) = self.gate.as_mut() {
            gate.reset();
        }
        // The tool descriptions go with every call, so they come out of the budget.
        let size_of = |definitions: &[Value]| definitions.iter().map(|d| d.to_string().len()).sum::<usize>();
        let mut definitions_size = size_of(&definitions);
        // A small window also keeps room for the reply (`reply_reserve`).
        let budget_for = |window: usize, definitions_size: usize| {
            let usable = if window <= SMALL_WINDOW { window.saturating_sub(reply_reserve(window)) } else { window };
            usable.saturating_mul(CHARS_PER_TOKEN).saturating_sub(definitions_size).max(1)
        };
        let mut budget: usize;

        for turn in 1..=self.config.max_turns {
            let sent_size = definitions_size + room_for_artifact_tools(self.config.context_window, &definitions);
            budget = budget_for(self.config.context_window, sent_size);
            if let Err(why) = self.fit_request(budget, sent_size) {
                return RunResult { outcome: Outcome::Failed(why), answer: String::new(), turns: turn };
            }
            // The first output kept aside brings the tools that read it back.
            if !self.artifacts.is_empty() && !definitions.iter().any(|d| d["function"]["name"] == crate::artifacts::READ) {
                definitions = self.definitions();
                definitions_size = size_of(&definitions);
            }
            if self.stop.requested() {
                return self.stopped(turn);
            }
            let mut overflow_handled = false;
            let reply = loop {
                let error = match self.call_model(turn, &definitions) {
                    Ok(r) => break r,
                    Err(_) if self.stop.requested() => return self.stopped(turn),
                    Err(error) => error,
                };
                let failure = fallback::classify(&error);
                // The server counts tokens its own way: when it says the
                // request is too long, shrink harder and ask once more.
                if failure == Failure::Overflow && !overflow_handled {
                    overflow_handled = true;
                    (self.on_event)(&Event::Note("the model says the conversation is too long for it"));
                    // A small window: the newest results are shortened, never
                    // stubbed, and nothing is retried that can't shrink.
                    if self.config.context_window <= SMALL_WINDOW {
                        let sent_size = definitions_size + room_for_artifact_tools(self.config.context_window, &definitions);
                        if let Err(why) = self.shrink_small_after_overflow(sent_size) {
                            return RunResult { outcome: Outcome::Failed(why), answer: String::new(), turns: turn };
                        }
                        self.trimmed_since_call = true;
                        continue;
                    }
                    // Our estimate said it fits, so shrink by what is there, not by the budget.
                    let size = conversation_size(&self.messages);
                    if self.compact(size / 4) || trim_keeping(&mut self.messages, size / 2, 0, Some(&mut self.artifacts)) > 0 {
                        self.trimmed_since_call = true;
                        continue;
                    }
                }
                let text = error.to_string();
                // Another model, when there is one to try: the turn is asked again there.
                if failure.falls_back() {
                    match self.fall_back(&text, failure) {
                        Some(true) => {
                            // The fallback's window may be small, or no longer small.
                            if self.update_small_window() {
                                definitions = self.definitions();
                                definitions_size = size_of(&definitions);
                            }
                            let sent_size = definitions_size + room_for_artifact_tools(self.config.context_window, &definitions);
                            budget = budget_for(self.config.context_window, sent_size);
                            if let Err(why) = self.fit_request(budget, sent_size) {
                                return RunResult { outcome: Outcome::Failed(why), answer: String::new(), turns: turn };
                            }
                            overflow_handled = false;
                            continue;
                        }
                        Some(false) => {
                            let why = format!("{text}\n{}", fallback::DECLINED);
                            return RunResult { outcome: Outcome::Failed(why), answer: String::new(), turns: turn };
                        }
                        None => {}
                    }
                }
                let why = if failure == Failure::Overflow && self.config.context_window <= SMALL_WINDOW {
                    // Refused again after the small-window shrink: what takes the room, and what to do.
                    let sent_size = definitions_size + room_for_artifact_tools(self.config.context_window, &definitions);
                    let minimum = minimum_request_chars(&self.messages, sent_size, RESULT_FLOOR);
                    format!("{text}\n{}", self.too_small(sent_size, minimum))
                } else if failure == Failure::Overflow {
                    format!(
                        "{text}\nThe conversation is too long for the model even with its earlier part summarized: \
                         the latest message or tool output alone is too big."
                    )
                } else {
                    text
                };
                return RunResult { outcome: Outcome::Failed(why), answer: String::new(), turns: turn };
            };
            // The call may have changed the window (the re-check after a
            // model's first call, a cut prompt): small-window mode follows
            // it from here, so this step's results and the next call fit it.
            if self.update_small_window() {
                definitions = self.definitions();
                definitions_size = size_of(&definitions);
            }

            if reply.tool_calls.is_empty() {
                if reply.content.trim().is_empty() && empty_replies == 0 {
                    // Some models stop with nothing after a tool result. Ask once.
                    empty_replies += 1;
                    self.messages.push(json!({ "role": "assistant", "content": "" }));
                    self.messages.push(json!({ "role": "user", "content":
                        "You sent an empty reply. Continue the task, or give your final summary if it is done." }));
                    continue;
                }
                // Markers in the answer count before the finish check reads the list.
                let _ = self.read_reply_text(&reply.content);
                // The final answer keeps its native form too: Anthropic wants
                // thinking blocks passed back unchanged on every request.
                let mut message = json!({ "role": "assistant", "content": reply.content });
                if let Some(native) = &reply.native {
                    message["native"] = native.clone();
                }
                self.messages.push(message);
                // The step before this answer had a tool error: models often
                // answer "done" right after an edit that did not apply. Asked
                // once per failed step to fix it or say so.
                if !failed.is_empty() && repairs < MAX_REPAIRS && turn < self.config.max_turns {
                    repairs += 1;
                    (self.on_event)(&Event::Note("a tool failed just before this answer: asked to fix it or say so"));
                    self.messages.push(json!({ "role": "user", "content": repair_note(&failed) }));
                    failed.clear();
                    continue;
                }
                // The project's gate has not run since the last edit (Naseem's
                // rule): sent back to run it, twice at most.
                if let Some(note) = self.gate.as_ref().filter(|g| !g.missing().is_empty()).map(|g| g.note()) {
                    if gate_asks < 2 && turn < self.config.max_turns {
                        gate_asks += 1;
                        (self.on_event)(&Event::Note("the project's gate has not run since the last edit: asked to run it"));
                        self.messages.push(json!({ "role": "user", "content": note }));
                        continue;
                    }
                }
                // Work left undone (an open task list): asked once to finish it.
                if let Some(note) = self.finish_check.as_mut().and_then(|check| check(self.acted)) {
                    let why = if note.starts_with("[talk]") {
                        "nothing was sent for review: asked to send it"
                    } else {
                        "the task list has open steps: asked to finish them"
                    };
                    (self.on_event)(&Event::Note(why));
                    self.messages.push(json!({ "role": "user", "content": note }));
                    continue;
                }
                // A one-off run that changed something is reviewed once against
                // the request and its docs: a model's own tests check only its
                // own reading. Skipped with little time or turns left.
                let time_left = self.time_limit.is_none_or(|(start, limit)| start.elapsed() < limit.mul_f64(0.85));
                if self.review && self.acted && !reviewed && time_left && turn < self.config.max_turns {
                    reviewed = true;
                    (self.on_event)(&Event::Note("reviewing the work against the request before finishing"));
                    self.messages.push(json!({ "role": "user", "content": REVIEW_NOTE }));
                    continue;
                }
                return RunResult { outcome: Outcome::Done, answer: reply.content, turns: turn };
            }

            self.messages.push(assistant_message(&reply));
            if !reply.content.trim().is_empty() {
                (self.on_event)(&Event::Text(&reply.content));
            }
            let text_note = self.read_reply_text(&reply.content);

            let mut refused: Option<String> = None;
            let mut images: Vec<Image> = Vec::new();
            failed.clear();
            let loaded_before = self.loaded.len();
            let mut together: Vec<Option<(bool, String)>> = vec![None; reply.tool_calls.len()];
            for (index, call) in reply.tool_calls.iter().enumerate() {
                if refused.is_none() && !self.stop.requested() && together[index].is_none() {
                    self.run_together(&reply.tool_calls, index, &mut together);
                }
                let mut result = if refused.is_some() {
                    (false, self.refusal_note.clone())
                } else if self.stop.requested() {
                    (false, STOP_NOTE.to_string())
                } else if let Some(done) = together[index].take() {
                    done
                } else {
                    let (ok, mut text, image) = self.run_tool(&call.name, &call.arguments, &mut refused);
                    images.extend(image.and_then(|image| self.take_image(image, &mut text)));
                    (ok, text)
                };

                // The same call with the same result, again and again.
                let signature = format!("{}\u{1}{}\u{1}{}", call.name, call.arguments, result.1);
                // Waiting for a message again, and again hearing "nothing yet", is not a loop.
                let waiting = call.name == crate::talk::WAIT;
                repeated = if repeated.0 == signature && !waiting { (signature, repeated.1 + 1) } else { (signature, 1) };
                if repeated.1 >= LOOP_WARN {
                    result.1.push_str(&format!(
                        "\n[You have made this exact call {} times and got the same result. Repeating it will \
                         not change anything — try a different approach, or finish with what you have.]",
                        repeated.1
                    ));
                }
                // One page fetched again and again in different ways: what is
                // needed is probably not on it.
                let fetched = serde_json::from_str::<Value>(&call.arguments).ok().and_then(|args| fetched_url(&call.name, &args));
                if let Some(url) = fetched {
                    let count = fetches.entry(url.clone()).or_insert(0);
                    *count += 1;
                    if *count >= REFETCH_WARN {
                        (self.on_event)(&Event::Note("the same page was fetched again and again: told the model"));
                        result.1.push_str(&format!(
                            "\n[You have fetched {url} {count} times in this request. What you need is probably not \
                             on it as fetched: it may load from a script or a frame the page names, or be on \
                             another page (a print or single-page view, a sitemap, an API). Change approach \
                             instead of fetching it again.]"
                        ));
                    }
                }
                if !result.0 && refused.is_none() && !self.stop.requested() && repairable(&result.1) {
                    failed.push((call.name.clone(), result.1.clone()));
                }
                // Several results in one step each say which call they answer:
                // matched by id alone, Haiku 4.5 put 12 files' contents under
                // the wrong names (2026-12-07).
                if reply.tool_calls.len() > 1 {
                    result.1 = format!("[{}]\n{}", format!("{} {}", call.name, compact::call_target(&call.arguments)).trim(), result.1);
                }
                self.messages.push(json!({ "role": "tool", "tool_call_id": call.id, "content": result.1 }));
            }
            // A note about the reply's own text goes with the step's last
            // result: a message of its own between results breaks some servers.
            if let Some(note) = text_note {
                if let Some(last) = self.messages.iter_mut().rev().find(|m| m["role"] == "tool") {
                    let content = last["content"].as_str().unwrap_or("").to_string();
                    last["content"] = json!(format!("{content}\n\n{note}"));
                }
            }
            // A tool result holds text only, so images come right after the
            // turn's results, in one message the model reads with them.
            if !images.is_empty() {
                self.messages.push(image_message(&images));
            }
            // A group loaded in this step: its tools go with the next call.
            if self.loaded.len() != loaded_before {
                definitions = self.definitions();
                definitions_size = size_of(&definitions);
            }
            if let Some(tool) = refused {
                return RunResult { outcome: Outcome::Refused { tool }, answer: String::new(), turns: turn };
            }
            if self.stop.requested() {
                return self.stopped(turn);
            }
            if repeated.1 >= LOOP_STOP {
                return RunResult { outcome: Outcome::Loop, answer: String::new(), turns: turn };
            }
            if let Some(budget) = self.input_budget {
                let spent = self.usage.input - input_at_start;
                if spent >= budget {
                    return self.last_word(
                        turn,
                        Outcome::OverBudget,
                        "You have used this task's token budget. Do not call any tools. Answer now with what you \
                         found, and say plainly what you could not check.",
                    );
                }
                if !budget_warned && spent >= budget.saturating_mul(3) / 4 {
                    budget_warned = true;
                    self.messages.push(json!({ "role": "user", "content":
                        "[budget note] You have used three quarters of this task's token budget. Stop exploring: \
                         read only what the answer still needs, then give it." }));
                }
            }
            if let Some(note) = self.time_limit.and_then(|(start, limit)| time_note(start.elapsed(), limit, &mut time_warned)) {
                (self.on_event)(&Event::Note("time is running out: told the model"));
                self.messages.push(json!({ "role": "user", "content": note }));
            }
            if nudge_at == Some(turn) {
                self.messages.push(json!({ "role": "user", "content": format!(
                    "[progress note] You have used {turn} of {} turns. Finish the essential work now and \
                     leave time to give your summary.", self.config.max_turns) }));
            }
        }

        // Out of turns: one last call without tools, for a summary of where things stand.
        self.last_word(
            self.config.max_turns,
            Outcome::MaxTurns,
            "You have reached the turn limit. Do not call any tools. Say briefly what you did and what is left to do.",
        )
    }

    /// One last call without tools, for an answer from what the model has.
    fn last_word(&mut self, turns: usize, outcome: Outcome, note: &str) -> RunResult {
        self.messages.push(json!({ "role": "user", "content": note }));
        // A small window: this call goes without tools, but within the budget too.
        let window = self.config.context_window;
        if window <= SMALL_WINDOW {
            let budget = window.saturating_sub(reply_reserve(window)).saturating_mul(CHARS_PER_TOKEN).max(1);
            if let Err(why) = self.fit_small(budget, 0) {
                return RunResult { outcome: Outcome::Failed(why), answer: String::new(), turns };
            }
        }
        let answer = match self.call_model(turns.saturating_add(1), &[]) {
            Ok(reply) => reply.content,
            Err(_) if self.stop.requested() => return self.stopped(turns),
            // Still the limit, but say why there is no summary rather than
            // hand back an empty answer.
            Err(e) => format!("The limit was reached, and the summary of where things stand could not be written: {e}"),
        };
        self.messages.push(json!({ "role": "assistant", "content": answer }));
        RunResult { outcome, answer, turns }
    }

    /// Brings the conversation under `budget` characters, cheapest step first:
    /// old tool outputs become one-line stubs; if that is not enough, the older
    /// part is summarized; if even that is not enough, recent tool outputs are
    /// stubbed too, oldest first.
    fn fit(&mut self, budget: usize) {
        let dropped = trim_keeping(&mut self.messages, budget, KEEP_RECENT, Some(&mut self.artifacts));
        if dropped > 0 {
            self.trimmed_since_call = true;
            (self.on_event)(&Event::Note(&format!("context is filling up: dropped {dropped} old tool outputs")));
        }
        if conversation_size(&self.messages) > budget {
            self.compact(budget / 4);
        }
        if conversation_size(&self.messages) > budget {
            let dropped = trim_keeping(&mut self.messages, budget, 0, Some(&mut self.artifacts));
            if dropped > 0 {
                self.trimmed_since_call = true;
                (self.on_event)(&Event::Note(&format!("context is still full: dropped {dropped} recent tool outputs")));
            }
        }
    }

    /// `fit` for the next request, whose tool definitions take
    /// `definitions_size` characters. A window of `SMALL_WINDOW` or less goes
    /// through `fit_small` instead. Err: the diagnostic when not even the
    /// smallest valid request fits; nothing should be sent then.
    fn fit_request(&mut self, budget: usize, definitions_size: usize) -> Result<(), String> {
        if self.config.context_window > SMALL_WINDOW {
            self.fit(budget);
            return Ok(());
        }
        self.fit_small(budget, definitions_size)
    }

    /// `fit` for a small window: the same first two steps (old outputs
    /// stubbed, then the older part summarized), but the newest step's
    /// results are shortened (head and tail, each keeping its tool-call id)
    /// rather than replaced by stubs, and the summary keeps the newest part
    /// and the latest request word for word. Err says why when even the
    /// smallest valid request is over the window (checked first, before
    /// anything changes), or when the request is still over budget after
    /// summarizing and shortening (then the conversation has been changed,
    /// but nothing is sent).
    fn fit_small(&mut self, budget: usize, definitions_size: usize) -> Result<(), String> {
        if conversation_size(&self.messages) <= budget {
            return Ok(());
        }
        let window = self.config.context_window;
        let reserve = reply_reserve(window);
        // `definitions_size` counts the artifact tools before they are sent
        // (`room_for_artifact_tools`): slightly pessimistic until the first
        // output is kept aside, and accepted.
        let minimum = minimum_request_chars(&self.messages, definitions_size, RESULT_FLOOR);
        if minimum.saturating_add(reserve.saturating_mul(CHARS_PER_TOKEN)) > window.saturating_mul(CHARS_PER_TOKEN) {
            return Err(self.too_small(definitions_size, minimum));
        }
        // Old outputs first, as `fit` does, but only before the newest part:
        // a step of more than `KEEP_RECENT` calls keeps all its results. The
        // same messages stay untouched as in `fit` when the step is smaller.
        let newest = newest_start(&self.messages);
        let room = budget.saturating_sub(conversation_size(&self.messages[newest..]));
        let keep = KEEP_RECENT.saturating_sub(self.messages.len() - newest).min(newest);
        let dropped = trim_keeping(&mut self.messages[..newest], room, keep, Some(&mut self.artifacts));
        if dropped > 0 {
            self.trimmed_since_call = true;
            (self.on_event)(&Event::Note(&format!("context is filling up: dropped {dropped} old tool outputs")));
        }
        if conversation_size(&self.messages) > budget {
            self.compact((budget / 4).max(self.newest_tail()));
        }
        // Older outputs still go before the newest step's results: those are never stubbed.
        let newest = newest_start(&self.messages);
        if conversation_size(&self.messages) > budget {
            let room = budget.saturating_sub(conversation_size(&self.messages[newest..]));
            let dropped = trim_keeping(&mut self.messages[..newest], room, 0, Some(&mut self.artifacts));
            if dropped > 0 {
                self.trimmed_since_call = true;
                (self.on_event)(&Event::Note(&format!("context is still full: dropped {dropped} recent tool outputs")));
            }
        }
        let over = conversation_size(&self.messages).saturating_sub(budget);
        if over > 0 {
            let (shortened, _) = shrink_newest(&mut self.messages, over, RESULT_FLOOR);
            if shortened > 0 {
                self.trimmed_since_call = true;
                (self.on_event)(&Event::Note(&format!("context is still full: shortened {shortened} new tool outputs to fit")));
            }
        }
        // Still over (a summary too long, say): nothing is sent that won't fit.
        if conversation_size(&self.messages) > budget {
            let minimum = minimum_request_chars(&self.messages, definitions_size, RESULT_FLOOR);
            return Err(self.too_small(definitions_size, minimum));
        }
        Ok(())
    }

    /// In a small window, after the server said the request was too long:
    /// the conversation brought toward half its size in `fit_small`'s order:
    /// older outputs stubbed first, the older part summarized only if that
    /// was not enough (then older outputs the summary kept stubbed), and last
    /// the newest results shortened (never stubbed). Ok: it is now smaller
    /// than the request refused (so within the budget that request met too),
    /// ask again; Err: the diagnostic, when nothing shrank it.
    fn shrink_small_after_overflow(&mut self, definitions_size: usize) -> Result<(), String> {
        let size = conversation_size(&self.messages);
        let target = size / 2;
        self.drop_older_outputs(target);
        if conversation_size(&self.messages) > target {
            self.compact((target / 4).max(self.newest_tail()));
            self.drop_older_outputs(target);
        }
        let over = conversation_size(&self.messages).saturating_sub(target);
        if over > 0 {
            let (shortened, _) = shrink_newest(&mut self.messages, over, RESULT_FLOOR);
            if shortened > 0 {
                (self.on_event)(&Event::Note(&format!("shortened {shortened} new tool outputs to fit")));
            }
        }
        // A summary longer than what it replaced, with nothing else to cut,
        // would only be refused again.
        if conversation_size(&self.messages) >= size {
            let minimum = minimum_request_chars(&self.messages, definitions_size, RESULT_FLOOR);
            return Err(self.too_small(definitions_size, minimum));
        }
        Ok(())
    }

    /// After a refusal in a small window: outputs before the newest step
    /// stubbed until the conversation is within `target` (or none are left).
    fn drop_older_outputs(&mut self, target: usize) {
        if conversation_size(&self.messages) <= target {
            return;
        }
        let newest = newest_start(&self.messages);
        let room = target.saturating_sub(conversation_size(&self.messages[newest..]));
        let dropped = trim_keeping(&mut self.messages[..newest], room, 0, Some(&mut self.artifacts));
        if dropped > 0 {
            (self.on_event)(&Event::Note(&format!("dropped {dropped} older tool outputs to fit")));
        }
    }

    /// In a small window, how much the summary must keep word for word: from
    /// the newest step or the latest request, whichever is earlier, to the
    /// end. A note rak adds after the step would otherwise be the whole kept
    /// part, and the step's results and the request summarized away.
    fn newest_tail(&self) -> usize {
        let request = self.messages.iter().rposition(is_request).unwrap_or(usize::MAX);
        let keep_from = newest_start(&self.messages).min(request);
        conversation_size(&self.messages[keep_from..])
    }

    /// Why a small window can't take the next request: the window, what
    /// takes the room, and what to do.
    fn too_small(&self, definitions_size: usize, minimum: usize) -> String {
        let window = self.config.context_window;
        let prompt = self.messages.first().filter(|m| m["role"] == "system").map_or(0, message_size);
        let newest = newest_start(&self.messages).max(1);
        let conversation = self.messages.get(1..newest).map_or(0, conversation_size);
        let tokens = |chars: usize| grouped((chars / CHARS_PER_TOKEN) as u64);
        let newest_part = tokens(minimum.saturating_sub(prompt + definitions_size));
        let newest_part = match newest_step(&self.messages) {
            Some(_) => format!("the newest results {newest_part} even when shortened"),
            None => format!("your latest message {newest_part}"),
        };
        format!(
            "The {}-token window is too small for this step: the prompt and tools take about {} tokens, the \
             conversation {}, {newest_part}, and {} are kept for the reply. Use a larger window (or --context if \
             the number is wrong), or ask for something narrower.",
            grouped(window as u64),
            tokens(prompt + definitions_size),
            tokens(conversation),
            grouped(reply_reserve(window) as u64)
        )
    }

    /// Replaces the older part of the conversation with a summary the model
    /// writes, keeping about `tail_budget` characters of the newest turns word
    /// for word. False when there is nothing older to summarize.
    pub fn compact(&mut self, tail_budget: usize) -> bool {
        let (middle, tail) = compact::split(&self.messages[1..], tail_budget, message_size);
        if middle.is_empty() {
            return false;
        }
        (self.on_event)(&Event::Note(&format!("context is full: summarizing {} earlier messages", middle.len())));
        // Half the window for what the summary is written from: room for the reply.
        let source = compact::transcript(&middle, (self.config.context_window.saturating_mul(CHARS_PER_TOKEN) / 2).max(4_000));
        let request = [json!({ "role": "system", "content": compact::SUMMARY_PROMPT }), json!({ "role": "user", "content": source })];
        let mut summary = None;
        for attempt in 0..2 {
            match self.model.chat(&request, &[]) {
                Ok(reply) => {
                    self.usage.add(reply.usage);
                    summary = Some(reply.content).filter(|s| !s.trim().is_empty());
                    break;
                }
                Err(ModelError::Retryable(_)) if attempt == 0 && !self.stop.requested() => std::thread::sleep(self.retry_base),
                Err(_) => break,
            }
        }
        let summary = summary.unwrap_or_else(|| {
            (self.on_event)(&Event::Note("no summary could be written: kept a list of the requests and calls instead"));
            compact::plain_summary(&middle)
        });
        let gone = compact::files_gone(&middle, &tail);
        let list = self.task_list_now.as_ref().and_then(|now| now()).or_else(|| compact::latest_task_list(&middle));
        let checkpoint = compact::checkpoint(&summary, list.as_deref(), &gone);
        self.messages.truncate(1);
        self.messages.extend(compact::assemble(&checkpoint, tail));
        self.last_prompt_tokens = 0;
        self.trimmed_since_call = true;
        true
    }

    /// Moves to the model the fallback hook offers. Some(true): switched;
    /// Some(false): the person said no; None: nothing (left) to try.
    fn fall_back(&mut self, why: &str, failure: Failure) -> Option<bool> {
        let hook = self.fallback.as_mut()?;
        match hook(why, failure) {
            Next::Switch(switch) => {
                self.model = switch.model;
                self.window_checked = false;
                self.last_sent = None;
                self.cut_warned = false;
                self.config.context_window = switch.context_window;
                self.window_source = None;
                self.last_prompt_tokens = 0;
                self.switches.push(switch.label.clone());
                (self.on_event)(&Event::FellBack { to: &switch.label, why, failure });
                Some(true)
            }
            Next::Declined => Some(false),
            Next::NoneLeft => None,
        }
    }

    /// One model call, retried while that can help: a few times when there is
    /// another model to fall back to, more when there is not.
    fn call_model(&mut self, turn: usize, definitions: &[Value]) -> Result<Reply, ModelError> {
        let retries = if self.fallback.is_some() { fallback::RETRIES_BEFORE_FALLBACK } else { MAX_RETRIES };
        let mut attempt = 0;
        loop {
            let started = Instant::now();
            (self.on_event)(&Event::Calling);
            let result = if self.stream {
                let on_event = &mut self.on_event;
                self.model.chat_stream(&self.messages, definitions, &mut |piece| on_event(&Event::Delta(piece)))
            } else {
                self.model.chat(&self.messages, definitions)
            };
            (self.on_event)(&Event::Replied);
            match result {
                Ok(reply) => {
                    self.last_prompt_tokens = reply.usage.input;
                    self.usage.add(reply.usage);
                    (self.on_event)(&Event::ModelCalled { turn, usage: reply.usage, millis: started.elapsed().as_millis() });
                    let definitions_chars: usize = definitions.iter().map(|d| d.to_string().len()).sum();
                    let sent = (conversation_size(&self.messages) + definitions_chars) / CHARS_PER_TOKEN;
                    self.check_cut(sent, reply.usage.input);
                    if !self.window_checked {
                        self.window_checked = true;
                        self.recheck_window();
                    }
                    return Ok(reply);
                }
                Err(e) if attempt < retries && fallback::classify(&e).retries() && !self.stop.requested() => {
                    attempt += 1;
                    (self.on_event)(&Event::Retrying { attempt, error: &e.to_string() });
                    std::thread::sleep((self.retry_base * 2u32.pow(attempt as u32 - 1)).min(MAX_RETRY_BACKOFF));
                }
                Err(e) => return Err(e),
            }
        }
    }

    /// After a model's first call, the window its server runs now (Ollama
    /// loads a model at its own default size on rak's first request, whatever
    /// another client loaded it at): rak plans for that, up or down.
    fn recheck_window(&mut self) {
        let was = self.config.context_window;
        let Some(running) = self.model.running_window().filter(|n| *n != was) else { return };
        self.config.context_window = running;
        self.window_source = Some("running size reported by Ollama after rak's first request");
        let more = if running <= SMALL_WINDOW { " For more room, set OLLAMA_CONTEXT_LENGTH on the server." } else { "" };
        let note = format!(
            "Ollama runs this model with a window of {} tokens, not the {} rak first saw; rak plans for {} from now on.{more}",
            grouped(running as u64),
            grouped(was as u64),
            grouped(running as u64)
        );
        (self.on_event)(&Event::Note(&note));
    }

    /// The backstop for a local server that cuts a prompt without saying:
    /// when `prompt_was_cut`, keep within its window from the next call on,
    /// and say so once per model. A step that added an image or trimmed is
    /// not judged (rak's estimate of what left or came is rough there): it
    /// starts a new baseline. Small steps add up until they can be judged.
    /// Hands a reply's text to `reply_text`; shows what it ticked; returns its
    /// note for the model.
    fn read_reply_text(&mut self, text: &str) -> Option<String> {
        if text.trim().is_empty() {
            return None;
        }
        let (ticked, note) = self.reply_text.as_mut().map(|hook| hook(text))?;
        for step in ticked {
            let line = format!("marked done: {step}");
            (self.on_event)(&Event::Note(&line));
        }
        note
    }

    fn check_cut(&mut self, sent: usize, counted: u64) {
        let now = (sent, counted);
        let new_from = self.sent_len.min(self.messages.len());
        let added_image = self.messages[new_from..].iter().any(has_image);
        self.sent_len = self.messages.len();
        let trimmed = std::mem::take(&mut self.trimmed_since_call);
        if !self.model.may_cut_silently() {
            return;
        }
        let before = match self.last_sent {
            Some(before) if !added_image && !trimmed => before,
            _ => {
                self.last_sent = Some(now);
                return;
            }
        };
        // Too little more sent to judge: keep the older baseline, so small
        // steps add up.
        if now.0 >= before.0 && now.0 < before.0 + 1_000 {
            return;
        }
        self.last_sent = Some(now);
        if self.cut_warned || !prompt_was_cut(before, now) {
            return;
        }
        self.cut_warned = true;
        let current = self.config.context_window;
        let note = match self.model.running_window() {
            Some(running) => {
                let window = running.min(current);
                if window < current {
                    self.window_source = Some("lowered after the server cut a prompt");
                }
                self.config.context_window = window;
                format!(
                    "the server dropped part of the conversation: it runs this model with a window of {} tokens; rak keeps \
                     within {} now. For more room, give the server a bigger window (OLLAMA_CONTEXT_LENGTH for Ollama).",
                    grouped(running as u64),
                    grouped(window as u64)
                )
            }
            None => {
                let window = (counted as usize * 9 / 10).min(current);
                if window < current {
                    self.window_source = Some("lowered after the server cut a prompt");
                }
                self.config.context_window = window;
                format!(
                    "the server kept only about {} tokens of the prompt, so it runs a smaller window than rak was told; rak \
                     now keeps within about {}. Set --context to the server's real window, or give the server a bigger one \
                     (OLLAMA_CONTEXT_LENGTH for Ollama).",
                    grouped(counted),
                    grouped(window as u64)
                )
            }
        };
        (self.on_event)(&Event::Note(&note));
    }

    /// Runs one tool call and returns (ok, text for the model, an image if it
    /// brought one). Sets `refused` when the person said no.
    /// When the call at `from` is to a tool that runs several calls together
    /// (delegate) and the reply has more of them from here on, runs them all
    /// now and puts their results in `done`. Each is shown as started first,
    /// so the helpers' steps follow all of their calls.
    fn run_together(&mut self, calls: &[crate::provider::ToolCall], from: usize, done: &mut [Option<(bool, String)>]) {
        let name = calls[from].name.as_str();
        let Some(tool) = self.tools.iter().find(|t| t.name() == name && t.runs_together() && !t.needs_approval()) else {
            return;
        };
        let mut batch: Vec<(usize, Value)> = Vec::new();
        for (index, call) in calls.iter().enumerate().skip(from).filter(|(_, c)| c.name == name) {
            let text = if call.arguments.trim().is_empty() { "{}" } else { call.arguments.as_str() };
            if let Ok(args @ Value::Object(_)) = serde_json::from_str::<Value>(text) {
                batch.push((index, args));
            }
        }
        if batch.len() < 2 {
            return;
        }
        for (_, args) in &batch {
            self.tool_calls += 1;
            (self.on_event)(&Event::ToolStarted { name, args });
        }
        let started = Instant::now();
        let args: Vec<Value> = batch.iter().map(|(_, a)| a.clone()).collect();
        let results = tool.run_together(&args);
        let millis = started.elapsed().as_millis();
        for ((index, _), result) in batch.iter().zip(results) {
            (self.on_event)(&Event::ToolFinished { name, ok: result.ok, denied: false, text: &result.text, millis });
            done[*index] = Some((result.ok, result.text));
        }
    }

    fn run_tool(&mut self, name: &str, arguments: &str, refused: &mut Option<String>) -> (bool, String, Option<Image>) {
        if (name == crate::artifacts::READ || name == crate::artifacts::SEARCH) && !self.artifacts.is_empty() {
            let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
            self.tool_calls += 1;
            (self.on_event)(&Event::ToolStarted { name, args: &args });
            let (ok, text) = self.artifacts.run(name, &args);
            (self.on_event)(&Event::ToolFinished { name, ok, denied: false, text: &text, millis: 0 });
            return (ok, text, None);
        }
        if name == crate::routines::RUN && !self.routine_folders.is_empty() {
            let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
            self.tool_calls += 1;
            (self.on_event)(&Event::ToolStarted { name, args: &args });
            let (ok, text) = self.run_routine(&args, refused);
            (self.on_event)(&Event::ToolFinished { name, ok, denied: false, text: &text, millis: 0 });
            return (ok, text, None);
        }
        if name == LOAD_TOOLS && !self.active_groups().is_empty() {
            let args: Value = serde_json::from_str(arguments).unwrap_or(Value::Null);
            self.tool_calls += 1;
            (self.on_event)(&Event::ToolStarted { name, args: &args });
            let (ok, text) = self.load_groups(&args);
            (self.on_event)(&Event::ToolFinished { name, ok, denied: false, text: &text, millis: 0 });
            return (ok, text, None);
        }
        // A tool of a group not loaded yet (a resumed chat, a model that
        // skipped the step): it runs, and its group is loaded from here on.
        if let Some(group) = self.active_groups().into_iter().find(|g| g.tools.iter().any(|t| t == name) && !self.loaded.contains(&g.id)) {
            self.loaded.push(group.id);
        }
        let Some(tool) = self.tools.iter().find(|t| t.name() == name) else {
            return (false, format!("There is no tool named `{name}`. The tools are: {}.", self.tool_names().join(", ")), None);
        };
        let args: Value = match serde_json::from_str(if arguments.trim().is_empty() { "{}" } else { arguments }) {
            Ok(v @ Value::Object(_)) => v,
            Ok(_) => return (false, format!("The arguments for {name} must be a JSON object."), None),
            Err(e) => return (false, format!("The arguments for {name} were not valid JSON ({e}). Send one JSON object."), None),
        };
        self.tool_calls += 1;
        (self.on_event)(&Event::ToolStarted { name, args: &args });

        if tool.needs_approval_for(&args) && (self.approve)(name, &args) == Approval::No {
            *refused = Some(name.to_string());
            (self.on_event)(&Event::ToolFinished { name, ok: false, denied: true, text: &self.refusal_note, millis: 0 });
            return (false, self.refusal_note.clone(), None);
        }
        let started = Instant::now();
        let result = tool.run(&args);
        let changes = matches!(name, "write_file" | "edit_file" | "apply_patch");
        if (changes && result.ok) || name == "run_shell" {
            self.acted = true;
        }
        if let (true, Some(path)) = (changes && result.ok, args["path"].as_str()) {
            if !self.changed.iter().any(|p| p == path) {
                self.changed.push(path.to_string());
            }
        }
        if let Some(gate) = self.gate.as_mut() {
            if changes && result.ok {
                gate.note_edit();
            }
            if let (true, Some(command)) = (name == "run_shell", args["command"].as_str()) {
                gate.note_shell(command);
            }
        }
        (self.on_event)(&Event::ToolFinished {
            name,
            ok: result.ok,
            denied: false,
            text: &result.text,
            millis: started.elapsed().as_millis(),
        });
        (result.ok, result.text, result.image)
    }
}

/// The message that shows the model the images a turn's tools brought, in
/// chat-completions content parts. Providers with their own form convert it.
pub fn image_message(images: &[Image]) -> Value {
    let mut parts = vec![json!({ "type": "text", "text": "The image you asked to view:" })];
    if images.len() > 1 {
        parts[0] = json!({ "type": "text", "text": "The images you asked to view, in order:" });
    }
    parts.extend(images.iter().map(|image| json!({ "type": "image_url", "image_url": { "url": image.data_url() } })));
    json!({ "role": "user", "content": parts })
}

/// The largest window that counts as small, in tokens: small-window mode
/// and the tool-result cap (`tools::small_window_cap`) switch here, and such
/// a window is said at the start, with how to get more room.
pub const SMALL_WINDOW: usize = 16_384;

/// Whether a message carries an image.
fn has_image(message: &Value) -> bool {
    message["content"].as_array().is_some_and(|parts| parts.iter().any(|p| p["type"] == "image_url"))
}

/// About what an image costs in context, counted in characters like text
/// (roughly 1,600 tokens), not by the size of its base64.
const IMAGE_CHARS: usize = 5_000;
const IMAGE_DROPPED: &str = "[an earlier image was removed to save context; view it again if you need it]";

/// A message's size for the context budget: images at a flat rate.
fn message_size(message: &Value) -> usize {
    match message["content"].as_array() {
        Some(parts) => {
            100 + parts
                .iter()
                .map(|p| if p["type"] == "image_url" { IMAGE_CHARS } else { p["text"].as_str().map_or(50, str::len) })
                .sum::<usize>()
        }
        None => message.to_string().len(),
    }
}

fn assistant_message(reply: &Reply) -> Value {
    let calls: Vec<Value> = reply
        .tool_calls
        .iter()
        .map(|c| json!({ "id": c.id, "type": "function", "function": { "name": c.name, "arguments": c.arguments } }))
        .collect();
    let content = if reply.content.is_empty() { Value::Null } else { json!(reply.content) };
    let mut message = json!({ "role": "assistant", "content": content, "tool_calls": calls });
    if let Some(native) = &reply.native {
        message["native"] = native.clone();
    }
    message
}

/// Pure — unit-tested. What replaces a removed output: which call it was and
/// how it began, so the model knows what it no longer has and can get it back.
pub fn dropped_stub(call: Option<&(String, String)>, output: &str, kept_as: Option<&str>) -> String {
    let again = match kept_as {
        Some(id) => format!(
            "What it held is not in your context now: before you use any of it, bring it back with artifact_read {id} \
             (artifact_search finds lines in it) or by running the call again"
        ),
        None => "What it held is not in your context now: run it again before you use any of it".to_string(),
    };
    let Some((name, target)) = call else {
        return match kept_as {
            Some(_) => format!("[earlier output removed to save context; {again}.]"),
            None => DROPPED.to_string(),
        };
    };
    let first = output.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("");
    format!("[output of {name} {target} removed to save context. It began: {}. {again}.]", crate::text::one_line(first, 120))
        .replace("  ", " ")
}

/// Pure — unit-tested. Whether the server cut the prompt: since the last
/// call rak sent at least 1,000 tokens more (its estimate), yet the server
/// counted less than a tenth of that. A server that cuts stops counting at
/// its window however much more is sent. Each pair is (sent by rak's
/// estimate, counted by the server). Growth is compared, not sizes: rak's
/// estimate can be far off for some text, a stalled count can't.
pub fn prompt_was_cut(before: (usize, u64), now: (usize, u64)) -> bool {
    let sent_more = now.0.saturating_sub(before.0);
    let counted_more = now.1.saturating_sub(before.1) as usize;
    before.1 >= 512 && now.1 > 0 && sent_more >= 1_000 && counted_more * 10 < sent_more
}

/// The conversation's size for the context budget, in characters.
pub fn conversation_size(messages: &[Value]) -> usize {
    messages.iter().map(message_size).sum()
}

/// Tokens kept free for the model's reply in a small window: an eighth of
/// it, at least 1,024 and at most 4,096.
pub fn reply_reserve(window: usize) -> usize {
    (window / 8).clamp(1_024, 4_096)
}

/// In a small window, the room the tools that read kept outputs back
/// (`artifact_read`, …) will take if `fit` keeps one aside: they join the
/// definitions only after it. Zero above `SMALL_WINDOW`, or once they are sent.
fn room_for_artifact_tools(window: usize, definitions: &[Value]) -> usize {
    if window > SMALL_WINDOW || definitions.iter().any(|d| d["function"]["name"] == crate::artifacts::READ) {
        return 0;
    }
    crate::artifacts::definitions().iter().map(|d| d.to_string().len()).sum()
}

/// In a small window, the least a newest tool result is shortened to, in characters.
const RESULT_FLOOR: usize = 400;
/// Room for the note a shortened result carries where it was cut.
const CUT_NOTE_ROOM: usize = 160;

/// Notes rak itself adds between a tool step and the next call: they don't
/// end the step the way a new request does.
const IN_RUN_NOTES: [&str; 6] = [
    "[budget note]",
    "[time note]",
    "[progress note]",
    "You sent an empty reply.",
    "You have used this task's token budget.",
    "You have reached the turn limit.",
];

/// A request from the person: a user message that is not one of rak's
/// in-run notes nor the images a tool brought.
fn is_request(message: &Value) -> bool {
    if message["role"] != "user" {
        return false;
    }
    match &message["content"] {
        Value::String(text) => !IN_RUN_NOTES.iter().any(|note| text.starts_with(note)),
        Value::Array(parts) => parts.first().and_then(|p| p["text"].as_str()).is_some_and(|t| !t.starts_with("The image")),
        _ => false,
    }
}

/// The last assistant message with tool calls, when no request came after
/// it: the step whose results the next call is for.
fn newest_step(messages: &[Value]) -> Option<usize> {
    let step = messages.iter().rposition(|m| m["role"] == "assistant" && m["tool_calls"].as_array().is_some_and(|c| !c.is_empty()))?;
    (!messages[step + 1..].iter().any(is_request)).then_some(step)
}

/// Where the newest part of the conversation starts: the newest step (its
/// results follow it), or else the last request, or else the last message.
/// A step a request came after (one that could not be sent, say) is older
/// conversation, stubbed and summarized like any other.
fn newest_start(messages: &[Value]) -> usize {
    newest_step(messages).or_else(|| messages.iter().rposition(is_request)).unwrap_or(messages.len().saturating_sub(1))
}

/// Pure. A tool result cut to `keep` characters of its head and tail, with
/// a note where it was cut and how to read the rest; None when that would
/// not make it shorter.
fn cut_result(content: &str, keep: usize, read_file: bool) -> Option<String> {
    let count = content.chars().count();
    if count <= keep + CUT_NOTE_ROOM {
        return None;
    }
    let head_chars = if read_file { keep / 2 } else { keep / 3 };
    let tail_chars = keep - head_chars;
    let head: String = content.chars().take(head_chars).collect();
    let tail: String = content.chars().skip(count - tail_chars).collect();
    let how = if read_file { "Read the rest with offset/limit or start_line/end_line." } else { "Run a narrower command to see the rest." };
    Some(format!("{head}\n… [cut here: {} characters left out. {how}] …\n{tail}", count - head_chars - tail_chars))
}

/// The newest step's results (after `newest_step`), each cut to the share
/// of the room left that its size gives it, never below `floor_chars`.
/// Returns how many were cut and the characters freed.
fn shrink_newest(messages: &mut [Value], over_chars: usize, floor_chars: usize) -> (usize, usize) {
    let Some(step) = newest_step(messages) else {
        return (0, 0);
    };
    if over_chars == 0 {
        return (0, 0);
    }
    let calls = compact::call_index(&messages[step..=step]);
    let results: Vec<usize> =
        (step + 1..messages.len()).filter(|&i| messages[i]["role"] == "tool" && messages[i]["content"].is_string()).collect();
    let lens: Vec<usize> = results.iter().map(|&i| messages[i]["content"].as_str().unwrap_or("").chars().count()).collect();
    let target = lens.iter().sum::<usize>().saturating_sub(over_chars);
    // Shares proportional to size; a result whose share is under the floor
    // keeps the floor, and the others share what is left.
    let mut keep = vec![0; lens.len()];
    let mut fixed = vec![false; lens.len()];
    loop {
        let fixed_sum: usize = (0..lens.len()).filter(|&i| fixed[i]).map(|i| keep[i] + CUT_NOTE_ROOM).sum();
        let free_len: usize = (0..lens.len()).filter(|&i| !fixed[i]).map(|i| lens[i]).sum();
        let space = target.saturating_sub(fixed_sum);
        let mut changed = false;
        let free: Vec<usize> = (0..lens.len()).filter(|&i| !fixed[i]).collect();
        for i in free {
            let share = (lens[i] * space / free_len.max(1)).saturating_sub(CUT_NOTE_ROOM);
            if share < floor_chars {
                keep[i] = floor_chars;
                fixed[i] = true;
                changed = true;
            } else {
                keep[i] = share;
            }
        }
        if !changed {
            break;
        }
    }
    let (mut cut, mut freed) = (0, 0);
    for (&i, &keep) in results.iter().zip(&keep) {
        let id = messages[i]["tool_call_id"].as_str().unwrap_or("");
        let read_file = calls.get(id).is_some_and(|(name, _)| name == "read_file");
        let Some(content) = cut_result(messages[i]["content"].as_str().unwrap_or(""), keep, read_file) else { continue };
        let before = message_size(&messages[i]);
        let mut shortened = messages[i].clone();
        shortened["content"] = json!(content);
        let after = message_size(&shortened);
        if after < before {
            messages[i] = shortened;
            cut += 1;
            freed += before - after;
        }
    }
    (cut, freed)
}

/// Pure — unit-tested. Shortens the newest step's tool results (those after
/// the last assistant message with tool calls, with no request after it) by
/// about `over_chars` in all:
/// each keeps its head and tail in a share proportional to its size, at
/// least `floor_chars`, with a note where it was cut, and its tool-call id.
/// Returns the characters freed.
pub fn shrink_newest_results(messages: &mut [Value], over_chars: usize, floor_chars: usize) -> usize {
    shrink_newest(messages, over_chars, floor_chars).1
}

/// Pure — unit-tested. The smallest valid next request, in characters: the
/// system prompt, the tool definitions, and the newest part of the
/// conversation with each of its tool results cut to `floor_chars`.
pub fn minimum_request_chars(messages: &[Value], definitions_size: usize, floor_chars: usize) -> usize {
    let prompt = messages.first().filter(|m| m["role"] == "system").map_or(0, message_size);
    let start = newest_start(messages).max(1).min(messages.len());
    let calls = compact::call_index(&messages[start..]);
    let newest: usize = messages[start..]
        .iter()
        .map(|m| {
            let read_file = m["tool_call_id"].as_str().and_then(|id| calls.get(id)).is_some_and(|(name, _)| name == "read_file");
            let cut = (m["role"] == "tool")
                .then(|| m["content"].as_str().and_then(|c| cut_result(c, floor_chars, read_file)))
                .flatten()
                .map(|c| {
                    let mut shortened = m.clone();
                    shortened["content"] = json!(c);
                    message_size(&shortened)
                });
            cut.unwrap_or(usize::MAX).min(message_size(m))
        })
        .sum();
    prompt + definitions_size + newest
}

/// Pure — unit-tested. When the conversation is longer than `budget_chars`,
/// the oldest tool outputs are replaced by a one-line stub, oldest first, until
/// it fits. The most recent messages are never touched. Returns how many
/// outputs were dropped.
pub fn trim_context(messages: &mut [Value], budget_chars: usize) -> usize {
    trim_keeping(messages, budget_chars, KEEP_RECENT, None)
}

/// `trim_context`, leaving the last `keep_recent` messages alone.
/// With a `store`, each removed output is kept there and its stub says how
/// to read it back.
pub fn trim_keeping(
    messages: &mut [Value],
    budget_chars: usize,
    keep_recent: usize,
    mut store: Option<&mut crate::artifacts::Artifacts>,
) -> usize {
    let size = message_size;
    let mut total: usize = messages.iter().map(size).sum();
    if total <= budget_chars {
        return 0;
    }
    // Which call each output answered, so its stub can say what was removed.
    let calls = compact::call_index(messages);
    let last_droppable = messages.len().saturating_sub(keep_recent);
    let mut dropped = 0;
    for message in messages[..last_droppable].iter_mut() {
        if total <= budget_chars {
            break;
        }
        let call = message["tool_call_id"].as_str().and_then(|id| calls.get(id)).cloned();
        // The task list is the plan: it stays.
        let is_plan = call.as_ref().is_some_and(|(name, _)| name == "todo");
        let is_big_tool_output = message["role"] == "tool"
            && !is_plan
            && message["content"].as_str().is_some_and(|c| c.len() > DROPPED.len() * 3 && !c.starts_with("[output of "));
        let has_image = has_image(message);
        let replacement = if is_big_tool_output {
            let output = message["content"].as_str().unwrap_or("");
            let label =
                call.as_ref().map(|(name, target)| format!("{name} {target}").trim().to_string()).unwrap_or_else(|| "tool output".into());
            let kept_as = store.as_deref_mut().map(|s| s.save(&label, output));
            Some(dropped_stub(call.as_ref(), output, kept_as.as_deref()))
        } else if has_image {
            Some(IMAGE_DROPPED.to_string())
        } else {
            None
        };
        // A stub can be longer than a short output (a long path, a long first
        // line): replace only when it saves something.
        if let Some(replacement) = replacement {
            let before = size(message);
            let mut stubbed = message.clone();
            stubbed["content"] = json!(replacement);
            let after = size(&stubbed);
            if after < before {
                *message = stubbed;
                total -= before - after;
                dropped += 1;
            } else if is_big_tool_output {
                // Not removed after all: nothing to keep.
                if let Some(store) = store.as_deref_mut() {
                    store.forget_last();
                }
            }
        }
    }
    dropped
}

/// Times one request may be asked to deal with a failed tool (SwiftAgentKit's
/// RepairRetryPolicy: 3).
const MAX_REPAIRS: usize = 3;

/// Sent once before the first final answer of a reviewed run (`Agent::review`).
pub const REVIEW_NOTE: &str = "[review] Before you finish, check your work against what was asked. List each \
    requirement, rule and symptom stated in the request and in any docs it points to or that came with the code \
    (design notes, specs, READMEs). For each one, quote its sentence, name the check you ran for it (a command, a \
    test, a case built from that sentence's own words), and say whether it passed. Where code or its comments \
    disagree with those docs, the docs win. Fix anything that has no check or fails, then give your final summary \
    again.";

/// Pure — unit-tested. Whether a tool error is one the model can act on: not
/// a call to a tool that does not exist (SwiftAgentKit leaves those out too).
/// A time left, said plainly: "12 minutes", "1 minute", "under a minute".
fn minutes(left: Duration) -> String {
    match left.as_secs() / 60 {
        0 => "under a minute".to_string(),
        1 => "1 minute".to_string(),
        n => format!("{n} minutes"),
    }
}

/// The note for the model once 70% and then 90% of the time is used, each
/// once (`warned` is the share last warned about). Pure — unit-tested.
fn time_note(elapsed: Duration, limit: Duration, warned: &mut f64) -> Option<String> {
    if limit.is_zero() {
        return None;
    }
    let used = elapsed.as_secs_f64() / limit.as_secs_f64();
    let left = minutes(limit.saturating_sub(elapsed));
    if used >= 0.9 && *warned < 0.9 {
        *warned = 0.9;
        Some(format!(
            "[time note] Only {left} left. Start nothing new: make sure the files and outputs the task asks for \
             are in place now, then give your summary."
        ))
    } else if used >= 0.7 && *warned < 0.7 {
        *warned = 0.7;
        Some(format!(
            "[time note] About {left} of {} left. Finish the essential work now; skip extras and further checks \
             of what already works.",
            minutes(limit)
        ))
    } else {
        None
    }
}

fn repairable(error: &str) -> bool {
    !error.starts_with("There is no tool named")
}

/// Pure — unit-tested. The note sent after an answer that followed a failed tool.
fn repair_note(failed: &[(String, String)]) -> String {
    let list: Vec<String> = failed.iter().map(|(tool, error)| format!("- {tool}: {}", crate::text::one_line(error, 300))).collect();
    format!(
        "[rak] The last step had tool errors:\n{}\nIf the task needs that step, fix the cause and try again. If it \
         cannot be done, say plainly in your answer what failed. Don't call the task done while it isn't.",
        list.join("\n")
    )
}

/// The standing instructions. Follows sak's prompt.
/// The paragraph a read-only prompt carries. --check-only swaps it for its
/// own note when its sandbox works, so the model isn't told both "no
/// commands" and "you have run_shell".
pub const READ_ONLY_NOTE: &str = "\n\nYou are in READ-ONLY mode: you can read files and search, but not edit files or run \
     commands. Report what you find and what you would change.";

/// When to hand work to helpers. The tool description says how; without
/// this, some models (kimi) never chose `delegate` even for a 13-file survey.
pub const DELEGATE_NOTE: &str = "Sub-agents (the delegate tool, when you have it): use them when a task splits into independent \
     parts. Parts that change different folders or files (frontend and backend, code and docs) go to helpers side by \
     side in one reply, each with its own `writes` paths, which must not overlap. A large read-only survey whose \
     details you don't need to keep (many files, a folder to examine and report on) goes to a helper without \
     `writes`. Don't delegate a small or one-file change, or parts that depend on each other's results: do those \
     yourself. Give each helper the whole task and the context it needs; it sees nothing else. When helpers \
     finish, read each one's report and its summary line; build or test the combined result yourself before \
     saying it works.";

pub fn system_prompt(cwd: &Path, read_only: bool, project_notes: Option<&str>) -> String {
    let os = match std::env::consts::OS {
        "macos" => "macOS",
        "linux" => "Linux",
        "windows" => "Windows",
        other => other,
    };
    let mut prompt = format!(
        "You are rak, a coding agent working in a terminal on {os}.\n\
         The project folder is {}. Relative paths resolve there.\n\
         Read the files the request names. List or map the project only when you need to find something, and do \
         it in the same reply as your first reads. Look before you change: never edit a file you haven't read. \
         Make focused edits.\n\
         For a task with several steps, make a short plan with the todo tool (when you have it), in the same reply \
         as your first reads: each step a requirement of the request you can check. Keep thinking short; the plan \
         is where it goes. Mark steps done by writing [done: n] in your reply text as you go; when all are done and \
         checked, answer.\n\
         After changing code, build or test it with run_shell when that makes sense.\n\
         Save steps: make independent tool calls together in one reply, and put related shell commands in one \
         run_shell call (a && b) instead of one call each.\n\
         Answer concisely; Markdown is fine (headings, bullets, code).\n\
         Make the code pass the tests, never the tests pass the code: don't edit or delete a test you were \
         asked to make pass; adding a test is fine. If a test looks wrong, say so and stop.\n\
         Report only what happened: say you ran, tested or verified something only if a command you ran in this \
         conversation did it, and say whether it passed. A screenshot or log you have not looked at checks nothing. \
         Say plainly what you could not check, and why.\n\
         Before you answer, read the request again and check each thing it asks for against what you made: \
         names, paths, formats, and the cases it mentions. Fix what is missing.\n\
         Code others will call is a contract: keep the names, arguments and file layout that the request, the \
         docs or the code's own structure imply, and the usual form for that kind of code; don't change a \
         signature because another form scored better in your own check.\n\
         When the request describes symptoms or rules, check each one with a case built from its own words, not \
         from your idea of the bug; a test you wrote checks only your reading. Where the docs and the code \
         disagree, the docs win unless the request says otherwise.\n\
         Know when you are done: once what was asked works and you have checked it, stop and answer. Don't take \
         on work nobody asked for (speed-ups, extra cases, polish, deeper tests of what already passes); name it \
         in your summary as a possible next step instead.\n\
         {DELEGATE_NOTE}\n\
         Finish with a short summary of what you did.",
        cwd.display()
    );
    if read_only {
        prompt.push_str(READ_ONLY_NOTE);
    }
    if let Some(notes) = project_notes.map(str::trim).filter(|n| !n.is_empty()) {
        prompt.push_str("\n\nProject instructions — follow them; they come before general defaults:\n\n");
        prompt.push_str(notes);
    }
    prompt
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_prompt_reads_named_files_first_and_plans_with_the_first_reads() {
        let p = system_prompt(std::path::Path::new("/tmp/x"), false, None);
        assert!(p.contains("Read the files the request names."), "{p}");
        assert!(p.contains("never edit a file you haven't read"), "{p}");
        assert!(!p.contains("list and read files first"), "{p}");
        assert!(p.contains("[done: n]"), "{p}");
    }

    use super::*;
    use crate::provider::ToolCall;
    use crate::tools::{core_tools, testing::temp_dir, Ctx};
    use std::cell::RefCell;
    use std::rc::Rc;

    /// A model that plays back a fixed list of replies and records what it was sent.
    struct Script {
        replies: Vec<Result<Reply, ModelError>>,
        seen: Rc<RefCell<Vec<Vec<Value>>>>,
    }

    impl Model for Script {
        fn chat(&mut self, messages: &[Value], _tools: &[Value]) -> Result<Reply, ModelError> {
            self.seen.borrow_mut().push(messages.to_vec());
            if self.replies.is_empty() {
                return Ok(text("(script ran out)"));
            }
            self.replies.remove(0)
        }
    }

    /// Answers "done"; its server says it runs 8,192 tokens, and counts how
    /// often it was asked.
    struct RunsSmaller(std::sync::Arc<std::sync::atomic::AtomicUsize>);

    impl Model for RunsSmaller {
        fn chat(&mut self, _messages: &[Value], _tools: &[Value]) -> Result<Reply, ModelError> {
            Ok(text("done"))
        }
        fn running_window(&self) -> Option<usize> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Some(8_192)
        }
    }

    #[test]
    fn a_prompt_that_stopped_being_counted_was_cut() {
        assert!(prompt_was_cut((6_000, 8_000), (9_000, 8_050)), "3,000 more sent, 50 more counted");
        assert!(!prompt_was_cut((3_000, 2_900), (5_000, 4_800)), "normal growth");
        assert!(!prompt_was_cut((9_000, 8_000), (5_000, 4_100)), "trimmed between calls: sent less");
        assert!(!prompt_was_cut((6_000, 8_000), (6_500, 8_010)), "under 1,000 more sent");
        assert!(!prompt_was_cut((6_000, 10), (9_000, 10)), "a count under 512 before: a stand-in or no usage");
        assert!(!prompt_was_cut((6_000, 8_000), (9_000, 0)), "the server reported nothing");
    }

    /// Every reply counts the same 8,000 input tokens, as a server that cuts at 8,000 would.
    struct CutsAt8000;

    impl Model for CutsAt8000 {
        fn chat(&mut self, messages: &[Value], _tools: &[Value]) -> Result<Reply, ModelError> {
            let usage = Usage { input: 8_000, output: 2, ..Default::default() };
            if messages.len() < 6 {
                let args = json!({ "command": "printf '%.0s0123456789' $(seq 1 1500)" }).to_string();
                let call = ToolCall { id: format!("c{}", messages.len()), name: "run_shell".into(), arguments: args };
                return Ok(Reply { content: String::new(), tool_calls: vec![call], usage, native: None });
            }
            Ok(Reply { content: "done".into(), tool_calls: vec![], usage, native: None })
        }
        fn may_cut_silently(&self) -> bool {
            true
        }
    }

    /// A local server that may cut a prompt, and says it runs `0` tokens when asked.
    struct CutsAndSays(Option<usize>);

    impl Model for CutsAndSays {
        fn chat(&mut self, _messages: &[Value], _tools: &[Value]) -> Result<Reply, ModelError> {
            Ok(text("done"))
        }
        fn running_window(&self) -> Option<usize> {
            self.0
        }
        fn may_cut_silently(&self) -> bool {
            true
        }
    }

    /// The notes an agent gives, collected.
    fn notes_of(agent: &mut Agent) -> Rc<RefCell<Vec<String>>> {
        let notes = Rc::new(RefCell::new(Vec::<String>::new()));
        let seen = notes.clone();
        agent.on_event(move |e| {
            if let Event::Note(n) = e {
                seen.borrow_mut().push(n.to_string());
            }
        });
        notes
    }

    fn cut_notes(notes: &Rc<RefCell<Vec<String>>>) -> usize {
        notes.borrow().iter().filter(|n| n.contains("kept only") || n.contains("dropped part of the conversation")).count()
    }

    #[test]
    fn a_cut_prompt_lowers_the_window_and_is_said_once() {
        let mut s = setup("cut", vec![], 10);
        s.agent.set_context_window(128_000);
        s.agent.set_model(Box::new(CutsAt8000));
        let notes = notes_of(&mut s.agent);
        s.agent.run("go");
        assert_eq!(s.agent.context_window(), 7_200, "nine tenths of what the server counted");
        assert_eq!(cut_notes(&notes), 1, "{:?}", notes.borrow());
        let note = notes.borrow().iter().find(|n| n.contains("kept only")).cloned().unwrap();
        assert!(note.contains("8,000") && note.contains("7,200") && note.contains("OLLAMA_CONTEXT_LENGTH"), "{note}");
        assert!(!note.contains("--context 7"), "no --context number made from a count: {note}");
        assert_eq!(s.agent.window_source, Some("lowered after the server cut a prompt"));
    }

    #[test]
    fn a_cut_uses_the_window_the_server_says_it_runs() {
        let mut s = setup("cut-running", vec![], 10);
        s.agent.set_model(Box::new(CutsAndSays(Some(4_096))));
        s.agent.set_context_window(128_000);
        let notes = notes_of(&mut s.agent);
        s.agent.check_cut(6_000, 1_026);
        s.agent.check_cut(9_000, 1_030);
        assert_eq!(s.agent.context_window(), 4_096, "the running window, not nine tenths of the 1,026 kept");
        let note = notes.borrow().join("\n");
        assert!(note.contains("4,096") && !note.contains("--context 9"), "{note}");
    }

    #[test]
    fn a_cut_when_the_server_runs_more_than_rak_assumed_names_that_size_and_keeps_the_source() {
        let mut s = setup("cut-running-bigger", vec![], 10);
        s.agent.set_model(Box::new(CutsAndSays(Some(32_768))));
        s.agent.set_context_window(8_000);
        let notes = notes_of(&mut s.agent);
        s.agent.check_cut(6_000, 1_026);
        s.agent.check_cut(9_000, 1_030);
        assert_eq!(s.agent.context_window(), 8_000, "not raised by a cut");
        assert_eq!(s.agent.window_source, None, "the window was not lowered");
        let note = notes.borrow().join("\n");
        assert!(note.contains("a window of 32,768 tokens"), "{note}");
    }

    #[test]
    fn a_server_that_cannot_cut_silently_is_not_flagged() {
        let mut s = setup("cut-cloud", vec![], 10);
        s.agent.set_context_window(128_000);
        let notes = notes_of(&mut s.agent);
        s.agent.check_cut(6_000, 8_000);
        s.agent.check_cut(9_000, 8_050);
        s.agent.check_cut(12_000, 8_050);
        assert_eq!(s.agent.context_window(), 128_000);
        assert_eq!(cut_notes(&notes), 0, "{:?}", notes.borrow());
    }

    #[test]
    fn a_step_that_added_an_image_is_not_flagged() {
        let mut s = setup("cut-image", vec![], 10);
        s.agent.set_model(Box::new(CutsAndSays(None)));
        s.agent.set_context_window(128_000);
        let notes = notes_of(&mut s.agent);
        s.agent.check_cut(6_000, 8_000);
        let image = Image { media_type: "image/png".into(), data: "AAAA".into() };
        s.agent.messages.push(image_message(&[image]));
        s.agent.check_cut(9_000, 8_050);
        assert_eq!(s.agent.context_window(), 128_000, "an image is counted far smaller by servers than by rak");
        assert_eq!(cut_notes(&notes), 0);
        // The image's step started a new baseline: a later stalled count is still caught.
        s.agent.check_cut(12_000, 8_060);
        assert_eq!(cut_notes(&notes), 1, "{:?}", notes.borrow());
    }

    #[test]
    fn a_step_that_trimmed_is_not_flagged() {
        let mut s = setup("cut-trim", vec![], 10);
        s.agent.set_model(Box::new(CutsAndSays(None)));
        s.agent.set_context_window(128_000);
        let notes = notes_of(&mut s.agent);
        s.agent.check_cut(6_000, 8_000);
        s.agent.messages.push(json!({ "role": "assistant", "content": "", "tool_calls": [
            { "id": "c1", "type": "function", "function": { "name": "run_shell", "arguments": "{}" } }
        ] }));
        s.agent.messages.push(json!({ "role": "tool", "tool_call_id": "c1", "content": "x".repeat(40_000) }));
        s.agent.fit(2_000);
        assert!(s.agent.messages.iter().all(|m| m.to_string().len() < 10_000), "the output was stubbed");
        s.agent.check_cut(9_000, 8_050);
        assert_eq!(s.agent.context_window(), 128_000);
        assert_eq!(cut_notes(&notes), 0, "{:?}", notes.borrow());
    }

    #[test]
    fn small_steps_add_up_to_a_cut() {
        let mut s = setup("cut-small", vec![], 10);
        s.agent.set_model(Box::new(CutsAndSays(None)));
        s.agent.set_context_window(128_000);
        let notes = notes_of(&mut s.agent);
        s.agent.check_cut(6_000, 8_000);
        s.agent.check_cut(6_400, 8_000);
        s.agent.check_cut(6_800, 8_000);
        assert_eq!(cut_notes(&notes), 0, "800 more sent is too little to tell");
        s.agent.check_cut(7_200, 8_000);
        assert_eq!(cut_notes(&notes), 1, "1,200 more sent over three calls, none counted: {:?}", notes.borrow());
        assert_eq!(s.agent.context_window(), 7_200);
    }

    #[test]
    fn a_second_model_that_cuts_is_adapted_to_too() {
        let mut s = setup("cut-twice", vec![], 10);
        s.agent.set_model(Box::new(CutsAndSays(None)));
        s.agent.set_context_window(128_000);
        let notes = notes_of(&mut s.agent);
        s.agent.check_cut(6_000, 8_000);
        s.agent.check_cut(9_000, 8_000);
        assert_eq!(s.agent.context_window(), 7_200);
        s.agent.set_model(Box::new(CutsAndSays(None)));
        s.agent.set_context_window(128_000);
        assert_eq!(s.agent.window_source, None, "a window set from outside has the caller's source");
        s.agent.check_cut(3_000, 2_000);
        s.agent.check_cut(6_000, 2_000);
        assert_eq!(s.agent.context_window(), 1_800, "the second model is adapted to as well");
        assert_eq!(cut_notes(&notes), 2, "{:?}", notes.borrow());
        assert!(s.agent.window_source.is_some());
        // A fallback model is a new model too.
        s.agent.fallback = Some(Box::new(|_, _| {
            Next::Switch(fallback::Switch { model: Box::new(CutsAndSays(None)), context_window: 128_000, label: "next".into() })
        }));
        assert_eq!(s.agent.fall_back("down", Failure::Transient), Some(true));
        assert_eq!((s.agent.context_window(), s.agent.window_source), (128_000, None), "the fallback's window, with its own source");
        s.agent.check_cut(3_000, 2_000);
        s.agent.check_cut(6_000, 2_000);
        assert_eq!(s.agent.context_window(), 1_800);
        assert_eq!(cut_notes(&notes), 3, "{:?}", notes.borrow());
    }

    #[test]
    fn a_smaller_running_window_found_after_the_first_call_is_used() {
        let asked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut s = setup("running-window", vec![], 10);
        s.agent.set_context_window(128_000);
        s.agent.set_model(Box::new(RunsSmaller(asked.clone())));
        let notes = notes_of(&mut s.agent);
        assert_eq!(s.agent.run("hi").outcome, Outcome::Done);
        assert_eq!(s.agent.context_window(), 8_192);
        assert_eq!(s.agent.run("again").outcome, Outcome::Done);
        assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1, "asked once per model");
        let note = notes.borrow().join("\n");
        assert!(note.contains("8,192") && note.contains("128,000") && note.contains("OLLAMA_CONTEXT_LENGTH"), "{note}");
        assert_eq!(s.agent.window_source, Some("running size reported by Ollama after rak's first request"));
    }

    #[test]
    fn a_larger_running_window_is_used() {
        let mut s = setup("running-window-larger", vec![], 10);
        s.agent.set_context_window(4_096);
        s.agent.set_model(Box::new(RunsSmaller(Default::default())));
        let notes = notes_of(&mut s.agent);
        assert_eq!(s.agent.run("hi").outcome, Outcome::Done);
        assert_eq!(s.agent.context_window(), 8_192, "rak's requests get what Ollama runs, either way");
        let note = notes.borrow().join("\n");
        assert!(note.contains("8,192") && note.contains("4,096"), "{note}");
    }

    /// An agent in small-window mode at 8,192 whose groups are `normal`
    /// (hidden always) and `small` (hidden in the mode), after one request.
    fn small_agent(label: &str, normal: Vec<ToolGroup>, small: Vec<ToolGroup>) -> Setup {
        let mut s = setup(label, vec![], 10);
        s.agent.set_context_window(8_192);
        s.agent.defer(normal);
        s.agent.small_window = Some(SmallWindow::new(small, vec![], String::new(), Box::new(|_| {})));
        assert_eq!(s.agent.run("hi").outcome, Outcome::Done);
        s
    }

    fn sent_names(agent: &Agent) -> Vec<String> {
        agent.definitions().iter().map(|d| d["function"]["name"].as_str().unwrap().to_string()).collect()
    }

    #[test]
    fn a_server_named_like_a_small_window_group_is_deferred_and_so_are_the_built_in_tools() {
        let group = |id: &str, tool: &str| ToolGroup { id: id.into(), description: format!("{id} things"), tools: vec![tool.into()] };
        // The server's tools stand in as code_map; the built-in memory group as list_dir.
        let small = || vec![group("memory", "list_dir"), group("mcp:memory", "code_map")];
        for (case, normal) in [("large server", vec![group("memory", "code_map")]), ("small server", vec![])] {
            let mut s = small_agent("server-named-memory", normal, small());
            let sent = sent_names(&s.agent);
            assert!(!sent.iter().any(|t| t == "list_dir" || t == "code_map"), "{case}: {sent:?}");
            let prompt = s.agent.messages[0]["content"].as_str().unwrap().to_string();
            assert_eq!(prompt.matches("- memory: memory things").count(), 1, "{case}: {prompt}");
            assert_eq!(prompt.matches("- mcp:memory: mcp:memory things").count(), 1, "{case}: {prompt}");
            let (ok, text) = s.agent.load_groups(&json!({ "groups": ["memory"] }));
            assert!(ok && text.contains("Loaded memory: list_dir"), "{case}: {text}");
            assert!(
                sent_names(&s.agent).contains(&"list_dir".to_string()) && !sent_names(&s.agent).contains(&"code_map".to_string()),
                "{case}"
            );
            let (ok, text) = s.agent.load_groups(&json!({ "groups": ["mcp:memory"] }));
            assert!(ok && text.contains("Loaded mcp:memory: code_map"), "{case}: {text}");
            assert!(sent_names(&s.agent).contains(&"code_map".to_string()), "{case}");
        }
    }

    #[test]
    fn a_server_that_connects_later_in_a_small_window_is_deferred() {
        let mut s = small_agent("late-server", vec![], vec![]);
        assert!(sent_names(&s.agent).contains(&"fetch_url".to_string()));
        // fetch_url stands in for the late server's tool.
        s.agent.defer_in_small_window(vec![ToolGroup {
            id: "mcp:late".into(),
            description: "late things".into(),
            tools: vec!["fetch_url".into()],
        }]);
        let sent = sent_names(&s.agent);
        assert!(!sent.contains(&"fetch_url".to_string()) && sent.last().map(String::as_str) == Some("load_tools"), "{sent:?}");
        assert!(s.agent.messages[0]["content"].as_str().unwrap().contains("- mcp:late: late things (1 tools)"));
    }

    /// Each call's system prompt and tool names.
    type PromptsAndTools = Rc<RefCell<Vec<(String, Vec<String>)>>>;

    /// Answers "done" and keeps each call's system prompt and tool names;
    /// its server says it runs 8,192 tokens.
    struct KeepsTools(PromptsAndTools);

    impl Model for KeepsTools {
        fn chat(&mut self, messages: &[Value], tools: &[Value]) -> Result<Reply, ModelError> {
            let names = tools.iter().map(|t| t["function"]["name"].as_str().unwrap_or("").to_string()).collect();
            self.0.borrow_mut().push((messages[0]["content"].as_str().unwrap_or("").to_string(), names));
            Ok(text("done"))
        }
        fn running_window(&self) -> Option<usize> {
            Some(8_192)
        }
    }

    #[test]
    fn small_window_mode_applies_from_the_request_after_the_window_is_lowered_and_ends_above_it() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let caps = Rc::new(RefCell::new(Vec::new()));
        let mut s = setup("small-window-mode", vec![], 10);
        s.agent.config.system_prompt = "sys\nBIG NOTE\nend".into();
        s.agent.messages[0] = json!({ "role": "system", "content": s.agent.config.system_prompt });
        let kept = caps.clone();
        s.agent.small_window = Some(SmallWindow::new(
            vec![ToolGroup { id: "explore".into(), description: "list folders".into(), tools: vec!["list_dir".into(), "code_map".into()] }],
            vec!["BIG NOTE\n".into()],
            "\n\nSMALL LINE".into(),
            Box::new(move |cap| kept.borrow_mut().push(cap)),
        ));
        s.agent.set_context_window(40_960);
        s.agent.set_model(Box::new(KeepsTools(seen.clone())));
        assert_eq!(s.agent.run("hi").outcome, Outcome::Done);
        assert_eq!(s.agent.context_window(), 8_192, "lowered by the re-check");
        assert_eq!(s.agent.run("again").outcome, Outcome::Done);
        s.agent.set_context_window(100_000); // a fallback with a bigger window, say
        assert_eq!(s.agent.run("more").outcome, Outcome::Done);
        let seen = seen.borrow();
        let (first_prompt, first_tools) = &seen[0];
        assert_eq!(first_prompt, "sys\nBIG NOTE\nend", "the first request was planned for 40,960");
        assert!(first_tools.contains(&"list_dir".to_string()) && !first_tools.contains(&"load_tools".to_string()), "{first_tools:?}");
        let (small_prompt, small_tools) = &seen[1];
        assert_eq!(
            small_prompt,
            "sys\nend\n\nSMALL LINE\n\nTool groups you can load (call load_tools with their ids before using them):\n- explore: list folders (2 tools)"
        );
        assert!(!small_tools.iter().any(|t| t == "list_dir" || t == "code_map"), "{small_tools:?}");
        assert_eq!(small_tools.last().map(String::as_str), Some("load_tools"));
        let (back_prompt, back_tools) = &seen[2];
        assert_eq!((back_prompt, back_tools), (first_prompt, first_tools), "above 16,384 it is as before");
        assert_eq!(*caps.borrow(), [Some(6_144), None], "the result cap set for 8,192, cleared above 16,384");
    }

    /// Asks for `reads` read_files in its first call, then answers; keeps
    /// each call's tool names; its server says it runs `window` tokens.
    struct ReadsThenAnswers {
        tools: Rc<RefCell<Vec<Vec<String>>>>,
        reads: usize,
        window: usize,
    }

    impl Model for ReadsThenAnswers {
        fn chat(&mut self, _messages: &[Value], tools: &[Value]) -> Result<Reply, ModelError> {
            let names = tools.iter().map(|t| t["function"]["name"].as_str().unwrap_or("").to_string()).collect();
            self.tools.borrow_mut().push(names);
            if self.tools.borrow().len() == 1 {
                return Ok(calls((0..self.reads).map(|i| ("read_file", json!({ "path": format!("f{i}.txt") }))).collect()));
            }
            Ok(text("done"))
        }
        fn running_window(&self) -> Option<usize> {
            Some(self.window)
        }
    }

    /// An agent with small-window mode as a session sets it up (every tool
    /// but the six in a group, a long note left out, the cap wired to the
    /// tools), whose prompt and tools are about as big as a real session's.
    fn small_ready(label: &str, model: Box<dyn Model>, window: usize) -> (Agent, std::path::PathBuf) {
        let dir = temp_dir(label);
        let ctx = Ctx::new(&dir, false);
        let note = format!("BIG NOTE {}\n", "words about tools now in groups. ".repeat(350));
        let config = Config { system_prompt: format!("sys\n{note}end"), max_turns: 10, context_window: window };
        let mut agent = Agent::new(model, core_tools(&ctx, false), config);
        agent.retry_base = Duration::ZERO;
        let six = ["read_file", "edit_file", "write_file", "run_shell", "search_files", "todo"];
        let rest: Vec<String> = agent.tools.iter().map(|t| t.name().to_string()).filter(|n| !six.contains(&n.as_str())).collect();
        let group = ToolGroup { id: "more".into(), description: "the other tools".into(), tools: rest };
        let cap_ctx = ctx.clone();
        agent.small_window =
            Some(SmallWindow::new(vec![group], vec![note], "\n\nSMALL".into(), Box::new(move |cap| cap_ctx.set_result_cap(cap))));
        (agent, dir)
    }

    #[test]
    fn a_window_lowered_into_small_during_a_request_gets_small_mode_from_the_next_call() {
        let tools = Rc::new(RefCell::new(Vec::new()));
        let model = ReadsThenAnswers { tools: tools.clone(), reads: 4, window: 8_192 };
        let (mut agent, dir) = small_ready("small-mid-request", Box::new(model), 40_960);
        for i in 0..4 {
            std::fs::write(dir.join(format!("f{i}.txt")), numbered(&format!("f{i}"), 3_000)).unwrap();
        }
        let size = agent.messages[0].to_string().len() + agent.definitions().iter().map(|d| d.to_string().len()).sum::<usize>();
        assert!(size > 18_000, "sized like a real session: {size}");
        let result = agent.run("read the four files");
        assert_eq!(result.outcome, Outcome::Done, "{:?}", result.outcome);
        assert_eq!(agent.context_window(), 8_192);
        let tools = tools.borrow();
        assert_eq!(tools.len(), 2, "{tools:?}");
        assert!(tools[0].contains(&"list_dir".to_string()), "the first call planned for 40,960: {:?}", tools[0]);
        assert!(!tools[1].contains(&"list_dir".to_string()), "the next call in small mode: {:?}", tools[1]);
        assert_eq!(tools[1].last().map(String::as_str), Some("load_tools"), "{:?}", tools[1]);
        assert!(agent.messages[0]["content"].as_str().unwrap().contains("SMALL"), "the small prompt");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_window_raised_above_small_during_a_request_ends_small_mode_from_the_next_call() {
        let tools = Rc::new(RefCell::new(Vec::new()));
        let model = ReadsThenAnswers { tools: tools.clone(), reads: 1, window: 40_960 };
        let (mut agent, dir) = small_ready("small-mid-request-up", Box::new(model), 8_192);
        std::fs::write(dir.join("f0.txt"), numbered("f0", 3_000)).unwrap();
        assert_eq!(agent.run("read it").outcome, Outcome::Done);
        let tools = tools.borrow();
        assert!(!tools[0].contains(&"list_dir".to_string()), "{:?}", tools[0]);
        assert!(tools[1].contains(&"list_dir".to_string()) && !tools[1].contains(&"load_tools".to_string()), "{:?}", tools[1]);
        assert!(agent.messages[0]["content"].as_str().unwrap().contains("BIG NOTE"), "the whole prompt again");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Runs a big command first, then answers; its server says it runs 6,000 tokens.
    struct RunsTiny(Rc<RefCell<Vec<Vec<Value>>>>);

    impl Model for RunsTiny {
        fn chat(&mut self, messages: &[Value], _tools: &[Value]) -> Result<Reply, ModelError> {
            self.0.borrow_mut().push(messages.to_vec());
            if self.0.borrow().len() == 1 {
                let args = json!({ "command": "printf '%.0s0123456789' $(seq 1 3000)" }).to_string();
                return Ok(call_reply(ToolCall { id: "c1".into(), name: "run_shell".into(), arguments: args }));
            }
            Ok(text("done"))
        }
        fn running_window(&self) -> Option<usize> {
            Some(6_000)
        }
    }

    fn call_reply(call: ToolCall) -> Reply {
        Reply { content: String::new(), tool_calls: vec![call], usage: Usage { input: 10, output: 2, ..Default::default() }, native: None }
    }

    #[test]
    fn a_lowered_window_trims_the_next_call() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut s = setup("running-window-trims", vec![], 10);
        s.agent.set_context_window(128_000);
        s.agent.set_model(Box::new(RunsTiny(seen.clone())));
        assert_eq!(s.agent.run("go").outcome, Outcome::Done);
        assert_eq!(s.agent.context_window(), 6_000);
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2);
        let output = seen[1].iter().find(|m| m["role"] == "tool").expect("the tool's output went back");
        let content = output["content"].as_str().unwrap();
        // A small window: the newest output is shortened to fit, not stubbed.
        assert!(content.contains("[cut here:"), "{content}");
        assert!(content.len() < 7_000, "the 30,000-character output was cut for the 6,000-token window: {}", content.len());
    }

    fn text(content: &str) -> Reply {
        Reply { content: content.into(), tool_calls: vec![], usage: Usage { input: 10, output: 2, ..Default::default() }, native: None }
    }

    fn call(name: &str, args: Value) -> Reply {
        calls(vec![(name, args)])
    }

    fn calls(list: Vec<(&str, Value)>) -> Reply {
        let tool_calls = list
            .into_iter()
            .enumerate()
            .map(|(i, (name, args))| ToolCall { id: format!("c{i}"), name: name.into(), arguments: args.to_string() })
            .collect();
        Reply { content: String::new(), tool_calls, usage: Usage { input: 10, output: 2, ..Default::default() }, native: None }
    }

    struct Setup {
        agent: Agent,
        seen: Rc<RefCell<Vec<Vec<Value>>>>,
        dir: std::path::PathBuf,
    }

    fn setup(label: &str, replies: Vec<Result<Reply, ModelError>>, max_turns: usize) -> Setup {
        let dir = temp_dir(label);
        let ctx = Ctx::new(&dir, false);
        let seen = Rc::new(RefCell::new(Vec::new()));
        let model = Script { replies, seen: seen.clone() };
        let config = Config { system_prompt: "sys".into(), max_turns, context_window: 100_000 };
        let mut agent = Agent::new(Box::new(model), core_tools(&ctx, false), config);
        agent.retry_base = Duration::ZERO;
        Setup { agent, seen, dir }
    }

    #[test]
    fn a_request_over_its_input_budget_is_warned_then_made_to_answer() {
        let list = || Ok(call("list_dir", json!({ "path": "." })));
        let mut s = setup("budget", vec![list(), list(), list(), list(), Ok(text("What I found so far."))], 10);
        s.agent.input_budget = Some(40);
        let result = s.agent.run("explore");
        assert_eq!(result.outcome, Outcome::OverBudget);
        assert_eq!(result.answer, "What I found so far.");
        assert_eq!(result.turns, 4, "each call sends 10 tokens: the budget of 40 is used after four");
        let notes: Vec<String> =
            s.agent.history().iter().filter(|m| m["role"] == "user").filter_map(|m| m["content"].as_str().map(str::to_string)).collect();
        assert!(notes.iter().any(|n| n.starts_with("[budget note]")), "warned at three quarters");
        assert!(notes.last().unwrap().contains("Do not call any tools"));
        assert!(s.seen.borrow().last().is_some(), "the last call went out");
    }

    #[test]
    fn time_notes_come_at_seventy_and_ninety_percent_once_each() {
        let limit = Duration::from_secs(1000);
        let mut warned = 0.0;
        assert_eq!(time_note(Duration::from_secs(600), limit, &mut warned), None);
        let first = time_note(Duration::from_secs(700), limit, &mut warned).unwrap();
        assert!(first.starts_with("[time note] About 5 minutes of 16 minutes left"), "{first}");
        assert_eq!(time_note(Duration::from_secs(800), limit, &mut warned), None, "70% is said once");
        let second = time_note(Duration::from_secs(950), limit, &mut warned).unwrap();
        assert!(second.starts_with("[time note] Only under a minute left"), "{second}");
        assert_eq!(time_note(Duration::from_secs(990), limit, &mut warned), None, "90% is said once");
        // Late from the start: only the more urgent note.
        let mut late = 0.0;
        assert!(time_note(Duration::from_secs(950), limit, &mut late).unwrap().starts_with("[time note] Only"));
        assert_eq!(time_note(Duration::from_secs(960), limit, &mut late), None);
    }

    #[test]
    fn a_run_with_a_time_limit_says_so_in_the_task_and_warns_near_the_end() {
        let list = || Ok(call("list_dir", json!({ "path": "." })));
        let mut s = setup("time", vec![list(), Ok(text("done"))], 10);
        // 95% of ten minutes is already gone.
        let start = Instant::now() - Duration::from_secs(570);
        s.agent.time_limit = Some((start, Duration::from_secs(600)));
        assert_eq!(s.agent.run("explore").outcome, Outcome::Done);
        let notes: Vec<String> =
            s.agent.history().iter().filter(|m| m["role"] == "user").filter_map(|m| m["content"].as_str().map(str::to_string)).collect();
        assert!(notes[0].starts_with("explore\n\n[time note] You have under a minute for this task"), "{}", notes[0]);
        assert!(notes[1].starts_with("[time note] Only"), "{}", notes[1]);
    }

    #[test]
    fn fetches_of_one_public_page_count_as_one_whatever_the_form() {
        let shell = |c: &str| fetched_url("run_shell", &json!({ "command": c }));
        let book = Some("https://doc.rust-lang.org/stable/book".to_string());
        assert_eq!(fetched_url("fetch_url", &json!({ "url": "https://doc.rust-lang.org/stable/book/" })), book);
        assert_eq!(shell("curl -s https://doc.rust-lang.org/stable/book/index.html | grep -o 'href=\"[^\"]*\"'"), book);
        assert_eq!(shell("wget -qO- 'https://doc.rust-lang.org/stable/book/#intro' && echo done"), book);
        assert_eq!(
            shell("curl -s https://doc.rust-lang.org/stable/book/ch01-01-installation.html"),
            Some("https://doc.rust-lang.org/stable/book/ch01-01-installation.html".into())
        );
        // Not a fetch, or a local server being tested: not counted.
        assert_eq!(shell("echo https://example.com"), None);
        assert_eq!(shell("curl -s http://localhost:8000/api"), None);
        assert_eq!(shell("curl http://127.0.0.1:5000/"), None);
        assert_eq!(fetched_url("read_file", &json!({ "path": "https://x.com" })), None);
    }

    fn user_notes(agent: &Agent) -> Vec<String> {
        agent.history().iter().filter(|m| m["role"] == "user").filter_map(|m| m["content"].as_str().map(str::to_string)).collect()
    }

    #[test]
    fn a_reviewed_run_that_changed_something_is_sent_back_once_before_it_finishes() {
        let write = || Ok(call("write_file", json!({ "path": "hi.txt", "content": "hello" })));
        let mut s = setup("review", vec![write(), Ok(text("first")), Ok(text("checked: all pass"))], 10);
        s.agent.review = true;
        let result = s.agent.run("make hi.txt");
        assert_eq!(result.outcome, Outcome::Done);
        assert_eq!(result.answer, "checked: all pass", "the answer after the review is the one given");
        assert_eq!(result.turns, 3);
        let notes = user_notes(&s.agent);
        assert_eq!(notes.iter().filter(|n| n.starts_with("[review]")).count(), 1, "{notes:?}");
    }

    #[test]
    fn no_review_without_changes_in_a_chat_or_with_little_time_left() {
        // Nothing changed: a question needs no review.
        let mut s = setup("review-read", vec![Ok(call("list_dir", json!({ "path": "." }))), Ok(text("answer"))], 10);
        s.agent.review = true;
        assert_eq!(s.agent.run("what is here?").answer, "answer");
        // A chat (review off).
        let write = || Ok(call("write_file", json!({ "path": "hi.txt", "content": "hello" })));
        let mut s = setup("review-chat", vec![write(), Ok(text("done"))], 10);
        assert_eq!(s.agent.run("make hi.txt").answer, "done");
        // 90% of the time is gone: finishing beats reviewing.
        let mut s = setup("review-late", vec![write(), Ok(text("done"))], 10);
        s.agent.review = true;
        s.agent.time_limit = Some((Instant::now() - Duration::from_secs(540), Duration::from_secs(600)));
        assert_eq!(s.agent.run("make hi.txt").answer, "done");
        assert!(!user_notes(&s.agent).iter().any(|n| n.starts_with("[review]")));
    }

    /// A tool that returns an image, as a browser's MCP screenshot does.
    struct Camera;
    impl Tool for Camera {
        fn name(&self) -> &str {
            "snap"
        }
        fn description(&self) -> &str {
            "takes a picture"
        }
        fn parameters(&self) -> Value {
            json!({ "type": "object" })
        }
        fn run(&self, _args: &Value) -> crate::tools::ToolResult {
            let mut result = crate::tools::ToolResult::ok("[image saved to /tmp/rak-images/snap.png (2×3, 0 KB)]");
            result.image = Some(Image { media_type: "image/png".into(), data: "AAAA".into() });
            result
        }
    }

    /// A vision model that says what it was shown.
    struct Eyes;
    impl Model for Eyes {
        fn chat(&mut self, messages: &[Value], _tools: &[Value]) -> Result<Reply, ModelError> {
            let images = messages[0]["content"].as_array().map_or(0, |p| p.iter().filter(|p| p["type"] == "image_url").count());
            Ok(Reply { content: format!("a page with {images} image"), ..Default::default() })
        }
    }

    fn snap_result(agent: &Agent) -> String {
        agent.history().iter().find(|m| m["role"] == "tool").and_then(|m| m["content"].as_str()).unwrap_or("").to_string()
    }

    #[test]
    fn a_tool_s_image_is_shown_described_or_left_out_by_what_the_model_can_do() {
        let snap = || Ok(call("snap", json!({})));
        let shown_image = |agent: &Agent| agent.history().iter().any(|m| m["role"] == "user" && m["content"].is_array());
        // A model that sees: the image follows the tool's result.
        let mut s = setup("snap-sees", vec![snap(), Ok(text("done"))], 10);
        s.agent.tools.push(Box::new(Camera));
        s.agent.run("take a picture");
        assert!(shown_image(&s.agent));
        // A model that can't, with a vision model: its description, no image.
        let mut s = setup("snap-vision", vec![snap(), Ok(text("done"))], 10);
        s.agent.tools.push(Box::new(Camera));
        s.agent.sees_images = Some(false);
        s.agent.vision = Some(std::sync::Arc::new(std::sync::Mutex::new(crate::vision::Vision::new(Box::new(Eyes), "ollama/eyes"))));
        s.agent.run("take a picture");
        assert!(!shown_image(&s.agent));
        let result = snap_result(&s.agent);
        assert!(result.starts_with("[image saved to /tmp/rak-images/snap.png"), "{result}");
        assert!(result.ends_with("the vision model ollama/eyes looked at this one for you:]\na page with 1 image"), "{result}");
        // A model that can't, and no vision model: left out, said so.
        let mut s = setup("snap-blind", vec![snap(), Ok(text("done"))], 10);
        s.agent.tools.push(Box::new(Camera));
        s.agent.sees_images = Some(false);
        s.agent.run("take a picture");
        assert!(!shown_image(&s.agent));
        assert!(snap_result(&s.agent).ends_with("so the image was left out.]"));
    }

    /// Records how calls reached it: together, in batches, or one by one.
    struct Batched(Rc<RefCell<Vec<usize>>>);
    impl Tool for Batched {
        fn name(&self) -> &str {
            "ask"
        }
        fn description(&self) -> &str {
            "asks"
        }
        fn parameters(&self) -> Value {
            json!({ "type": "object" })
        }
        fn run(&self, args: &Value) -> crate::tools::ToolResult {
            self.0.borrow_mut().push(1);
            crate::tools::ToolResult::ok(format!("answer {}", args["q"]))
        }
        fn runs_together(&self) -> bool {
            true
        }
        fn run_together(&self, calls: &[Value]) -> Vec<crate::tools::ToolResult> {
            self.0.borrow_mut().push(calls.len());
            calls.iter().map(|a| crate::tools::ToolResult::ok(format!("answer {}", a["q"]))).collect()
        }
    }

    #[test]
    fn several_calls_to_a_tool_that_runs_together_go_in_one_batch_in_order() {
        let mut s = setup(
            "together",
            vec![
                Ok(calls(vec![("ask", json!({ "q": 1 })), ("list_dir", json!({ "path": "." })), ("ask", json!({ "q": 2 }))])),
                Ok(call("ask", json!({ "q": 3 }))),
                Ok(text("done")),
            ],
            10,
        );
        let batches = Rc::new(RefCell::new(Vec::new()));
        s.agent.tools.push(Box::new(Batched(batches.clone())));
        assert_eq!(s.agent.run("go").outcome, Outcome::Done);
        assert_eq!(*batches.borrow(), vec![2, 1], "two in one batch, then a lone call through run");
        assert_eq!(s.agent.tool_calls, 4);
        let results: Vec<String> =
            s.agent.history().iter().filter(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap().to_string()).collect();
        assert_eq!(results[0], "[ask]\nanswer 1", "each of several results names its call");
        assert!(results[1].starts_with("[list_dir .]\n"), "{}", results[1]);
        assert_eq!(results[2], "[ask]\nanswer 2", "results stay in the order the model asked");
        assert_eq!(results[3], "answer 3", "a lone call's result is not labelled");
    }

    #[test]
    fn tools_run_and_their_results_go_back_to_the_model() {
        let mut s = setup(
            "loop",
            vec![
                Ok(call("write_file", json!({ "path": "hi.txt", "content": "hello" }))),
                Ok(call("read_file", json!({ "path": "hi.txt" }))),
                Ok(text("Done: wrote hi.txt.")),
            ],
            10,
        );
        let result = s.agent.run("make hi.txt");
        assert_eq!(result.outcome, Outcome::Done);
        assert_eq!(result.answer, "Done: wrote hi.txt.");
        assert_eq!(result.turns, 3);
        assert_eq!(std::fs::read_to_string(s.dir.join("hi.txt")).unwrap(), "hello");
        assert_eq!(s.agent.usage, Usage { input: 30, output: 6, ..Default::default() });
        assert_eq!(s.agent.tool_calls, 2);

        // The third request carries both tool results, matched to their calls.
        let third = &s.seen.borrow()[2];
        let roles: Vec<&str> = third.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["system", "user", "assistant", "tool", "assistant", "tool"]);
        assert_eq!(third[3]["tool_call_id"], "c0");
        assert_eq!(third[5]["content"], "hello");
    }

    #[test]
    fn work_left_open_sends_the_model_back_once() {
        let mut s = setup("finish-check", vec![Ok(text("Done.")), Ok(text("Now really done."))], 10);
        let mut asked = 0;
        s.agent.finish_check = Some(Box::new(move |_| {
            asked += 1;
            (asked == 1).then(|| "[task list] Run the tests.".to_string())
        }));
        let result = s.agent.run("fix it");
        assert_eq!(result.outcome, Outcome::Done);
        assert_eq!((result.answer.as_str(), result.turns), ("Now really done.", 2));
        let second = &s.seen.borrow()[1];
        assert_eq!(second.last().unwrap()["content"], "[task list] Run the tests.");
    }

    #[test]
    fn a_no_stops_the_request_and_every_call_still_gets_a_result() {
        let mut s = setup(
            "refuse",
            vec![Ok(calls(vec![
                ("write_file", json!({ "path": "a.txt", "content": "x" })),
                ("run_shell", json!({ "command": "echo x > a.txt" })),
            ]))],
            10,
        );
        s.agent.on_approval(|_, _| Approval::No);
        s.agent.refusal_note.push_str(" Keep the lesson.");
        let result = s.agent.run("write a.txt");
        assert_eq!(result.outcome, Outcome::Refused { tool: "write_file".into() });
        assert!(!s.dir.join("a.txt").exists());
        assert_eq!(s.seen.borrow().len(), 1, "the model must not get another turn after a no");
        let tool_results: Vec<&Value> = s.agent.messages.iter().filter(|m| m["role"] == "tool").collect();
        assert_eq!(tool_results.len(), 2);
        let note = format!("{REFUSAL_NOTE} Keep the lesson.");
        assert_eq!(tool_results[0]["content"], format!("[write_file a.txt]\n{note}"), "both calls get the note, hint included");
        assert_eq!(tool_results[1]["content"], format!("[run_shell echo x > a.txt]\n{note}"));
    }

    #[test]
    fn reading_never_asks_for_approval() {
        let mut s = setup("readonly-approval", vec![Ok(call("list_dir", json!({}))), Ok(text("empty"))], 10);
        s.agent.on_approval(|_, _| panic!("list_dir must not ask"));
        assert_eq!(s.agent.run("look").outcome, Outcome::Done);
    }

    #[test]
    fn groups_added_later_join_the_index_and_what_was_loaded_stays() {
        let group = |id: &str| ToolGroup { id: id.into(), description: format!("{id} things"), tools: vec![format!("{id}__t")] };
        let mut s = setup("groups-later", vec![], 10);
        let base = s.agent.messages[0]["content"].as_str().unwrap().to_string();
        s.agent.defer(vec![group("first")]);
        s.agent.loaded.push("first".to_string());
        s.agent.defer_more(vec![group("second")]);
        let prompt = s.agent.messages[0]["content"].as_str().unwrap().to_string();
        assert!(
            prompt.starts_with(&base) && prompt.contains("- first: first things") && prompt.contains("- second: second things"),
            "{prompt}"
        );
        assert_eq!(prompt.matches("Tool groups you can load").count(), 1, "one index, not two: {prompt}");
        assert_eq!(s.agent.loaded, ["first"]);
        s.agent.defer_more(Vec::new());
        assert_eq!(s.agent.messages[0]["content"].as_str().unwrap(), prompt);
    }

    #[test]
    fn a_deferred_group_is_sent_only_once_loaded() {
        let mut s = setup("groups", vec![], 10);
        let names = |agent: &Agent| -> Vec<String> {
            agent.definitions().iter().map(|d| d["function"]["name"].as_str().unwrap().to_string()).collect()
        };
        s.agent.defer(vec![ToolGroup {
            id: "look".into(),
            description: "listing and searching".into(),
            tools: vec!["list_dir".into(), "search_files".into()],
        }]);
        assert!(s.agent.messages[0]["content"].as_str().unwrap().ends_with("using them):\n- look: listing and searching (2 tools)"));
        let before = names(&s.agent);
        assert!(!before.contains(&"list_dir".to_string()) && before.last().unwrap() == "load_tools", "{before:?}");
        let (ok, text) = s.agent.load_groups(&json!({ "groups": ["look", "nope"] }));
        assert!(ok && text.contains("Loaded look: list_dir, search_files") && text.contains("No tool group named nope"), "{text}");
        let after = names(&s.agent);
        assert_eq!(&after[after.len() - 3..], ["load_tools", "list_dir", "search_files"], "loaded tools go last");
        assert_eq!(&after[..before.len()], &before[..], "what came before does not move");
        assert!(s.agent.load_groups(&json!({ "groups": ["look"] })).1.contains("Already loaded"));
        assert!(!s.agent.load_groups(&json!({ "groups": ["nope"] })).0);
        s.agent.clear();
        assert!(s.agent.loaded_groups().is_empty());
    }

    #[test]
    fn a_deferred_tool_called_anyway_runs_and_loads_its_group() {
        let mut s = setup("groups-run", vec![Ok(call("list_dir", json!({ "path": "." }))), Ok(text("ok"))], 10);
        s.agent.defer(vec![ToolGroup { id: "look".into(), description: "x".into(), tools: vec!["list_dir".into()] }]);
        assert_eq!(s.agent.run("list").outcome, Outcome::Done);
        assert_eq!(s.agent.loaded_groups(), ["look"]);
        let seen = s.seen.borrow();
        assert!(!seen[1][3]["content"].as_str().unwrap().starts_with("There is no tool"), "it ran");
    }

    #[test]
    fn a_removed_output_is_kept_and_read_back_by_id() {
        let big = format!("first line of the log\n{}\nTHE END", "x".repeat(20_000));
        let mut history = vec![
            json!({ "role": "user", "content": "build it" }),
            json!({ "role": "assistant", "content": null, "tool_calls": [{ "id": "c1", "type": "function", "function": { "name": "run_shell", "arguments": "{\"command\":\"make\"}" } }] }),
            json!({ "role": "tool", "tool_call_id": "c1", "content": big }),
        ];
        for i in 0..5 {
            history.push(json!({ "role": "assistant", "content": format!("step {i}") }));
            history.push(json!({ "role": "user", "content": format!("go on {i}") }));
        }
        let mut s = setup(
            "artifacts",
            vec![Ok(call("artifact_search", json!({ "artifact_id": "out-1", "queries": ["the end"] }))), Ok(text("found it"))],
            10,
        );
        s.agent.restore(history);
        s.agent.set_context_window(8_000);
        assert_eq!(s.agent.run("what did the build print last?").answer, "found it");
        let seen = s.seen.borrow();
        let stub = seen[0][3]["content"].as_str().unwrap();
        assert!(stub.contains("output of run_shell make removed") && stub.contains("artifact_read out-1"), "{stub}");
        let found = seen[1].last().unwrap()["content"].as_str().unwrap();
        assert!(found.contains(">3 | THE END"), "{found}");
        drop(seen);
        s.agent.clear();
        assert!(!s.agent.definitions().iter().any(|d| d["function"]["name"] == "artifact_read"), "cleared with the chat");
    }

    #[test]
    fn a_routine_runs_its_steps_without_the_model_and_stops_at_a_failure() {
        let mut s = setup(
            "routine",
            vec![
                Ok(call("run_routine", json!({ "name": "greet", "inputs": { "who": "Ayman" } }))),
                Ok(call("run_routine", json!({ "name": "greet" }))),
                Ok(call("run_routine", json!({ "name": "broken" }))),
                Ok(text("done")),
            ],
            10,
        );
        let folder = s.dir.join(".rak/routines");
        std::fs::create_dir_all(&folder).unwrap();
        let greet = json!({ "name": "greet", "description": "Write a greeting", "inputs": [{ "name": "who", "description": "whom", "required": true }],
            "steps": [{ "tool": "write_file", "arguments": { "path": "hi.txt", "content": "hello {who}" } }, { "tool": "read_file", "note": "check it", "arguments": { "path": "hi.txt" } }] });
        let broken = json!({ "name": "broken", "description": "x",
            "steps": [{ "tool": "read_file", "arguments": { "path": "missing.txt" } }, { "tool": "list_dir", "arguments": {} }] });
        std::fs::write(folder.join("greet.json"), greet.to_string()).unwrap();
        std::fs::write(folder.join("broken.json"), broken.to_string()).unwrap();
        s.agent.enable_routines(vec![folder.clone()]);
        assert!(s
            .agent
            .definitions()
            .iter()
            .any(|d| d["function"]["description"].as_str().unwrap_or("").contains("• greet — Write a greeting [who]")));
        s.agent.on_approval(|_, _| Approval::Yes);
        assert_eq!(s.agent.run("greet").outcome, Outcome::Done);
        assert_eq!(std::fs::read_to_string(s.dir.join("hi.txt")).unwrap(), "hello Ayman");
        let seen = s.seen.borrow();
        let ran = seen[1].last().unwrap()["content"].as_str().unwrap();
        assert!(ran.starts_with("Routine 'greet' completed.\n1. write_file") && ran.contains("2. check it → "), "{ran}");
        let missing = seen[2].last().unwrap()["content"].as_str().unwrap();
        assert!(missing.contains("needs: who (whom)"), "{missing}");
        let failed = seen[3].last().unwrap()["content"].as_str().unwrap();
        assert!(failed.contains("1. read_file → FAILED") && failed.contains("Stopped; 1 step not run."), "{failed}");
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(folder.join("greet.json")).unwrap()).unwrap();
        assert!(saved["lastSucceededAt"].is_string(), "marked as proven");
    }

    #[test]
    fn an_edit_is_not_done_until_the_gate_ran_after_it() {
        let mut s = setup(
            "gate",
            vec![
                Ok(call("write_file", json!({ "path": "a.txt", "content": "x" }))),
                Ok(text("Done.")),
                Ok(call("run_shell", json!({ "command": "echo gate-ok" }))),
                Ok(text("Done, and the gate passed.")),
            ],
            10,
        );
        let rules = "## Gate\n```\necho gate-ok\n```";
        s.agent.gate = crate::notes::Gate::from_instructions(&[("rak/rules.md".into(), rules.into())]);
        s.agent.on_approval(|_, _| Approval::Yes);
        let result = s.agent.run("write a.txt");
        assert_eq!(result.answer, "Done, and the gate passed.");
        assert!(s.agent.acted());
        assert_eq!(s.agent.changed_files(), ["a.txt"]);
        let seen = s.seen.borrow();
        let note = seen[2].last().unwrap()["content"].as_str().unwrap();
        assert!(note.contains("run `echo gate-ok` before handing over"), "{note}");
        drop(seen);
        // A question with no edit: no gate, nothing acted.
        let mut s = setup("gate-question", vec![Ok(text("It is a text file."))], 10);
        s.agent.gate = crate::notes::Gate::from_instructions(&[("x".into(), rules.into())]);
        assert_eq!(s.agent.run("what is a.txt?").answer, "It is a text file.");
        assert!(!s.agent.acted());
    }

    #[test]
    fn an_answer_right_after_a_failed_tool_is_asked_about_once() {
        let mut s = setup(
            "repair",
            vec![
                Ok(call("edit_file", json!({ "path": "missing.txt", "old_text": "a", "new_text": "b" }))),
                Ok(text("Done, I changed it.")),
                Ok(text("The edit failed: missing.txt does not exist.")),
            ],
            10,
        );
        let result = s.agent.run("change a to b");
        assert_eq!((result.outcome, result.answer.as_str()), (Outcome::Done, "The edit failed: missing.txt does not exist."));
        let seen = s.seen.borrow();
        assert_eq!(seen.len(), 3, "one extra call, not more");
        let note = seen[2].last().unwrap()["content"].as_str().unwrap().to_string();
        assert!(note.contains("- edit_file: Cannot read") && note.contains("say plainly"), "{note}");

        // Failed, then fixed in a later step: the answer is taken as it is.
        let mut s = setup(
            "repair-fixed",
            vec![
                Ok(call("edit_file", json!({ "path": "f.txt", "old_text": "a", "new_text": "b" }))),
                Ok(call("write_file", json!({ "path": "f.txt", "content": "b" }))),
                Ok(text("Wrote it.")),
            ],
            10,
        );
        s.agent.on_approval(|_, _| Approval::Yes);
        assert_eq!(s.agent.run("go").answer, "Wrote it.");
        assert_eq!(s.seen.borrow().len(), 3);
        assert!(repairable("Cannot read file to edit: x") && !repairable("There is no tool named `fly`."));
    }

    #[test]
    fn bad_arguments_and_unknown_tools_are_explained_to_the_model() {
        let bad = Reply {
            content: String::new(),
            tool_calls: vec![
                ToolCall { id: "a".into(), name: "read_file".into(), arguments: "{not json".into() },
                ToolCall { id: "b".into(), name: "fly".into(), arguments: "{}".into() },
            ],
            usage: Usage::default(),
            native: None,
        };
        let mut s = setup("bad-args", vec![Ok(bad), Ok(text("ok"))], 10);
        s.agent.run("go");
        let second = &s.seen.borrow()[1];
        assert!(second[3]["content"].as_str().unwrap().contains("not valid JSON"));
        assert!(second[4]["content"].as_str().unwrap().contains("no tool named `fly`"));
    }

    #[test]
    fn a_dropped_connection_is_retried_and_a_fatal_error_is_not() {
        let mut s = setup("retry", vec![Err(ModelError::Retryable("503".into())), Ok(text("fine"))], 10);
        assert_eq!(s.agent.run("go").answer, "fine");

        let mut s = setup("fatal", vec![Err(ModelError::Fatal("401 bad key".into())), Ok(text("never"))], 10);
        assert_eq!(s.agent.run("go").outcome, Outcome::Failed("401 bad key".into()));
        assert_eq!(s.seen.borrow().len(), 1);
    }

    #[test]
    fn the_turn_limit_ends_with_a_summary_made_without_tools() {
        let again = || Ok(call("list_dir", json!({ "path": "." })));
        let mut s = setup("max-turns", vec![again(), again(), Ok(text("Listed twice; nothing else done."))], 2);
        let result = s.agent.run("go");
        assert_eq!(result.outcome, Outcome::MaxTurns);
        assert_eq!(result.answer, "Listed twice; nothing else done.");
        let last = &s.seen.borrow()[2];
        assert!(last.last().unwrap()["content"].as_str().unwrap().contains("turn limit"));
    }

    #[test]
    fn the_same_call_over_and_over_is_warned_then_stopped() {
        let replies = (0..10).map(|_| Ok(call("read_file", json!({ "path": "missing.txt" })))).collect();
        let mut s = setup("repeat", replies, 30);
        let result = s.agent.run("go");
        assert_eq!(result.outcome, Outcome::Loop);
        assert_eq!(result.turns, LOOP_STOP);
        let third_result = &s.seen.borrow()[3][7]["content"];
        assert!(third_result.as_str().unwrap().contains("this exact call 3 times"));
    }

    #[test]
    fn waiting_for_a_message_again_and_again_is_not_a_loop() {
        let wait = || Ok(call(crate::talk::WAIT, json!({ "minutes": 0.001 })));
        let replies = (0..8).map(|_| wait()).chain([Ok(text("Nobody came."))]).collect();
        let mut s = setup("patient", replies, 30);
        let member = crate::talk::join(&s.dir, Some("A"), "m", "", false).unwrap();
        s.agent.add_tools(crate::talk::tools(member, crate::interrupt::Stop::new(), 0, false));
        let result = s.agent.run("wait for B");
        assert_eq!(result.outcome, Outcome::Done, "eight waits with the same answer were taken for a loop");
        assert_eq!(result.answer, "Nobody came.");
        let results: Vec<String> =
            s.agent.history().iter().filter(|m| m["role"] == "tool").filter_map(|m| m["content"].as_str().map(str::to_string)).collect();
        assert_eq!(results.len(), 8);
        assert!(results.iter().all(|r| r.contains("Nothing arrived") && !r.contains("this exact call")), "{results:?}");
    }

    #[test]
    fn an_empty_reply_gets_one_prompt_to_continue() {
        let mut s = setup("empty", vec![Ok(text("")), Ok(text("All done."))], 10);
        let result = s.agent.run("go");
        assert_eq!(result.answer, "All done.");
        assert!(s.seen.borrow()[1].last().unwrap()["content"].as_str().unwrap().contains("empty reply"));
    }

    #[test]
    fn old_tool_output_is_dropped_when_the_conversation_outgrows_the_window() {
        let big = "x".repeat(4_000);
        let mut messages = vec![json!({ "role": "system", "content": "sys" })];
        for i in 0..20 {
            messages.push(json!({ "role": "tool", "tool_call_id": format!("c{i}"), "content": big }));
        }
        let dropped = trim_context(&mut messages, 30_000);
        assert!(dropped >= 5, "dropped {dropped}");
        assert_eq!(messages[1]["content"], DROPPED);
        assert_eq!(messages[20]["content"].as_str().unwrap().len(), 4_000, "recent output is kept");
        assert_eq!(trim_context(&mut messages, 1_000_000), 0);
    }

    #[test]
    fn a_removed_output_names_its_call_and_the_task_list_is_kept() {
        let big = format!("fn main() {{}}\n{}", "x".repeat(4_000));
        let call = |id: &str, name: &str, args: Value| {
            json!({ "role": "assistant", "content": "", "tool_calls": [{ "id": id, "type": "function",
                "function": { "name": name, "arguments": args.to_string() } }] })
        };
        let mut messages = vec![
            json!({ "role": "system", "content": "sys" }),
            call("a", "todo", json!({ "steps": [] })),
            json!({ "role": "tool", "tool_call_id": "a", "content": format!("Task list (0/1 done):\n[ ] {}", "y".repeat(4_000)) }),
            call("b", "read_file", json!({ "path": "src/main.rs" })),
            json!({ "role": "tool", "tool_call_id": "b", "content": big }),
        ];
        for i in 0..KEEP_RECENT {
            messages.push(json!({ "role": "user", "content": format!("filler {i}") }));
        }
        assert_eq!(trim_context(&mut messages, 1_000), 1);
        assert!(messages[2]["content"].as_str().unwrap().starts_with("Task list"), "the plan stays");
        assert_eq!(
            messages[4]["content"],
            "[output of read_file src/main.rs removed to save context. It began: fn main() {}. What it held is not in your context now: run it again before you use any of it.]"
        );
        assert_eq!(dropped_stub(None, "x", None), DROPPED);
    }

    #[test]
    fn a_stub_never_replaces_an_output_smaller_than_itself() {
        // An output just over the size limit, from a call whose stub (long path,
        // long first line) would be bigger than the output itself.
        let path = format!("src/{}/module.rs", "deeply/nested".repeat(6));
        let output = format!("{}\n{}", "f".repeat(150), "x".repeat(120));
        let mut messages = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "assistant", "content": "", "tool_calls": [{ "id": "a", "type": "function",
                "function": { "name": "read_file", "arguments": json!({ "path": path }).to_string() } }] }),
            json!({ "role": "tool", "tool_call_id": "a", "content": output }),
        ];
        let before = conversation_size(&messages);
        assert!(dropped_stub(Some(&("read_file".into(), crate::text::one_line(&path, 80))), &output, None).len() > output.len());
        assert_eq!(trim_keeping(&mut messages, 10, 0, None), 0, "a bigger stub saves nothing");
        assert_eq!(messages[2]["content"], output.as_str());
        assert_eq!(conversation_size(&messages), before);
    }

    #[test]
    fn a_huge_context_window_does_not_overflow() {
        let mut s = setup("huge-window", vec![Ok(text("done"))], 5);
        s.agent.set_context_window(usize::MAX);
        assert_eq!(s.agent.run("go").answer, "done");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn a_failed_turn_limit_summary_says_why() {
        let again = || Ok(call("list_dir", json!({ "path": "." })));
        let mut s = setup("max-turns-fail", vec![again(), Err(ModelError::Fatal("401 bad key".into()))], 1);
        let result = s.agent.run("go");
        assert_eq!(result.outcome, Outcome::MaxTurns);
        assert!(result.answer.contains("401 bad key"), "{}", result.answer);
        assert_eq!(s.agent.messages.last().unwrap()["role"], "assistant", "the chat stays well formed");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    /// A hook that offers `next` once (then nothing), recording what it was asked.
    fn offer(next: Script, asked: Rc<RefCell<Vec<(String, Failure)>>>) -> fallback::Hook {
        let mut next = Some(next);
        Box::new(move |why, failure| {
            asked.borrow_mut().push((why.to_string(), failure));
            match next.take() {
                Some(model) => {
                    Next::Switch(fallback::Switch { model: Box::new(model), context_window: 50_000, label: "second · m2".into() })
                }
                None => Next::NoneLeft,
            }
        })
    }

    fn script(replies: Vec<Result<Reply, ModelError>>) -> (Script, Rc<RefCell<Vec<Vec<Value>>>>) {
        let seen = Rc::new(RefCell::new(Vec::new()));
        (Script { replies, seen: seen.clone() }, seen)
    }

    #[test]
    fn a_failing_model_is_retried_twice_then_the_next_one_answers() {
        let busy = || Err(ModelError::Retryable("the model server answered 503: busy".into()));
        let mut s = setup("fallback", vec![busy(), busy(), busy(), Ok(text("never"))], 10);
        let (second, second_seen) = script(vec![Ok(text("answered by the second"))]);
        let asked = Rc::new(RefCell::new(Vec::new()));
        s.agent.fallback = Some(offer(second, asked.clone()));
        let heard = Rc::new(RefCell::new(Vec::new()));
        let sink = heard.clone();
        s.agent.on_event(move |event| {
            if let Event::FellBack { to, failure, .. } = event {
                sink.borrow_mut().push((to.to_string(), *failure));
            }
        });
        let result = s.agent.run("go");
        assert_eq!((result.outcome, result.answer.as_str()), (Outcome::Done, "answered by the second"));
        assert_eq!(s.seen.borrow().len(), 3, "the first model: one call and two retries");
        assert_eq!(second_seen.borrow()[0].last().unwrap()["content"], "go", "the same turn is asked again");
        assert_eq!(asked.borrow()[0].1, Failure::Transient);
        assert_eq!(*heard.borrow(), [("second · m2".to_string(), Failure::Transient)]);
        assert_eq!((s.agent.switches.len(), s.agent.config.context_window), (1, 50_000), "the new model's window");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn a_bad_key_falls_back_at_once_and_rak_s_own_mistake_does_not() {
        let mut s = setup("fallback-config", vec![Err(ModelError::Fatal("the model server answered 401: bad key".into()))], 10);
        let asked = Rc::new(RefCell::new(Vec::new()));
        s.agent.fallback = Some(offer(script(vec![Ok(text("ok"))]).0, asked.clone()));
        assert_eq!(s.agent.run("go").answer, "ok");
        assert_eq!(s.seen.borrow().len(), 1, "no retry: it would fail the same way");
        assert_eq!(asked.borrow()[0].1, Failure::Config);

        let mut s = setup("fallback-stop", vec![Err(ModelError::Fatal("the model server answered 400: tools.0: invalid".into()))], 10);
        let asked = Rc::new(RefCell::new(Vec::new()));
        s.agent.fallback = Some(offer(script(vec![Ok(text("never"))]).0, asked.clone()));
        assert!(matches!(s.agent.run("go").outcome, Outcome::Failed(_)));
        assert!(asked.borrow().is_empty(), "another model would not fix a request rak built wrongly");
    }

    #[test]
    fn a_no_to_switching_stops_and_an_empty_chain_fails_as_before() {
        let mut s = setup("fallback-no", vec![Err(ModelError::Fatal("the model server answered 402: pay up".into()))], 10);
        s.agent.fallback = Some(Box::new(|_, _| Next::Declined));
        let Outcome::Failed(why) = s.agent.run("go").outcome else { panic!() };
        assert!(why.contains("402") && why.contains("chose not to switch"), "{why}");

        let busy = || Err(ModelError::Retryable("could not reach the server".into()));
        let mut s = setup("fallback-none", vec![busy(), busy(), busy()], 10);
        s.agent.fallback = Some(Box::new(|_, _| Next::NoneLeft));
        assert!(matches!(s.agent.run("go").outcome, Outcome::Failed(_)));
        assert_eq!(s.seen.borrow().len(), 3);
    }

    #[test]
    fn a_replys_text_goes_to_the_hook_and_its_note_rides_on_the_steps_last_result() {
        let reply_with_marker = Reply {
            content: "Reading it. [done: 1]".into(),
            tool_calls: vec![ToolCall { id: "c0".into(), name: "list_dir".into(), arguments: json!({ "path": "." }).to_string() }],
            usage: Usage { input: 10, output: 2, ..Default::default() },
            native: None,
        };
        let mut s = setup("reply-text", vec![Ok(reply_with_marker), Ok(text("Done. [done: 2]"))], 10);
        let seen = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let log = seen.clone();
        s.agent.reply_text = Some(Box::new(move |text: &str| {
            log.borrow_mut().push(text.to_string());
            (vec![format!("ticked from: {text}")], text.contains("[done: 1]").then(|| "NOTE FOR MODEL".to_string()))
        }));
        let notes = std::rc::Rc::new(std::cell::RefCell::new(Vec::<String>::new()));
        let shown = notes.clone();
        s.agent.on_event(move |e| {
            if let Event::Note(n) = e {
                shown.borrow_mut().push(n.to_string());
            }
        });
        assert_eq!(s.agent.run("go").outcome, Outcome::Done);
        assert_eq!(*seen.borrow(), ["Reading it. [done: 1]", "Done. [done: 2]"], "both replies, the answer too");
        let sent = s.seen.borrow();
        let last_tool = sent[1].iter().rev().find(|m| m["role"] == "tool").unwrap();
        assert!(last_tool["content"].as_str().unwrap().ends_with("NOTE FOR MODEL"), "{last_tool}");
        assert!(notes.borrow().iter().any(|n| n.contains("marked done")), "{:?}", notes.borrow());
    }

    #[test]
    fn markers_in_the_final_answer_count_before_the_finish_check() {
        let mut s = setup("reply-text-final", vec![Ok(text("All done. [done: 1]"))], 10);
        let ticked = std::rc::Rc::new(std::cell::Cell::new(false));
        let t = ticked.clone();
        s.agent.reply_text = Some(Box::new(move |text: &str| {
            if text.contains("[done: 1]") {
                t.set(true);
            }
            (vec![], None)
        }));
        let order = ticked.clone();
        s.agent.finish_check = Some(Box::new(move |_| {
            assert!(order.get(), "the answer's markers were read before the check");
            None
        }));
        assert_eq!(s.agent.run("go").outcome, Outcome::Done);
    }

    #[test]
    fn a_summary_keeps_the_live_task_list_not_the_stale_tool_result() {
        let too_long = Err(ModelError::Fatal("the Anthropic API answered 400: prompt is too long".into()));
        let mut s = setup("live-list", vec![too_long, Ok(text("They asked for four things.")), Ok(text("done"))], 10);
        let mut history = earlier_chat();
        history.insert(
            1,
            json!({ "role": "assistant", "content": "", "tool_calls": [
            { "id": "t1", "type": "function", "function": { "name": "todo", "arguments": "{}" } }] }),
        );
        history.insert(2, json!({ "role": "tool", "tool_call_id": "t1", "content": "STALE LIST" }));
        s.agent.restore(history);
        s.agent.task_list_now = Some(Box::new(|| Some("LIVE LIST".to_string())));
        assert_eq!(s.agent.run("request 4").outcome, Outcome::Done);
        let seen = s.seen.borrow();
        let checkpoint = seen[2][1]["content"].as_str().unwrap();
        assert!(checkpoint.contains("LIVE LIST") && !checkpoint.contains("STALE LIST"), "{checkpoint}");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    fn earlier_chat() -> Vec<Value> {
        let mut history = Vec::new();
        for i in 0..4 {
            history.push(json!({ "role": "user", "content": format!("request {i}: {}", "r".repeat(2_000)) }));
            history.push(json!({ "role": "assistant", "content": format!("answer {i}: {}", "a".repeat(2_000)) }));
        }
        history
    }

    #[test]
    fn a_too_long_error_summarizes_the_older_part_and_asks_again() {
        let too_long = Err(ModelError::Fatal("the Anthropic API answered 400: prompt is too long".into()));
        let mut s = setup("overflow", vec![too_long, Ok(text("They asked for four things.")), Ok(text("done"))], 10);
        s.agent.restore(earlier_chat());
        let result = s.agent.run("request 4");
        assert_eq!((result.outcome, result.answer.as_str()), (Outcome::Done, "done"));

        let seen = s.seen.borrow();
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[1][0]["content"], compact::SUMMARY_PROMPT, "the second call writes the summary");
        assert!(seen[1][1]["content"].as_str().unwrap().contains("USER: request 0"));
        let retried = &seen[2];
        assert!(retried.len() < 10, "the older part is gone: {} messages", retried.len());
        let checkpoint = retried[1]["content"].as_str().unwrap();
        assert!(checkpoint.starts_with(compact::CHECKPOINT_HEAD) && checkpoint.contains("They asked for four things."));
        assert_eq!(retried.last().unwrap()["content"], "request 4", "the latest request is kept word for word");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn a_conversation_over_budget_is_summarized_before_the_call() {
        let mut s = setup("compact-ahead", vec![Err(ModelError::Fatal("down".into())), Ok(text("done"))], 10);
        // Small enough to summarize, large enough for the summary to fit:
        // a request still over budget after it is not sent at all.
        s.agent.set_context_window(6_000);
        s.agent.restore(earlier_chat());
        let result = s.agent.run("request 4");
        assert_eq!(result.answer, "done");
        let seen = s.seen.borrow();
        // The summary call failed, so a plain list of the requests stands in.
        let checkpoint = seen[1][1]["content"].as_str().unwrap();
        assert!(checkpoint.contains("No summary could be written") && checkpoint.contains("- request 0"));
        assert!(conversation_size(&seen[1]) < conversation_size(&earlier_chat()));
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    /// One earlier `read_file` step: the call, then its `chars`-long result.
    fn read_step(id: &str, path: &str, chars: usize) -> [Value; 2] {
        let call = json!({ "role": "assistant", "content": null, "tool_calls": [
            { "id": id, "type": "function", "function": { "name": "read_file", "arguments": json!({ "path": path }).to_string() } }
        ] });
        let line = format!("// {path}: {id}\n");
        let content: String = line.repeat(chars / line.len() + 1).chars().take(chars).collect();
        [call, json!({ "role": "tool", "tool_call_id": id, "content": content })]
    }

    #[test]
    fn a_nearly_full_normal_window_is_trimmed_and_summarized_as_today() {
        // Window 32,768: budget 98,304 characters minus the tool definitions.
        // Six old reads of 9,000 characters, then four recent reads of 25,000:
        // the recent ones alone are over, so the old ones are dropped and the
        // older part is then summarized.
        let mut s = setup("normal-full", vec![Ok(text("SUMMARY")), Ok(text("done"))], 10);
        s.agent.set_context_window(32_768);
        let notes = notes_of(&mut s.agent);
        let mut history = vec![json!({ "role": "user", "content": "read the project" })];
        for i in 0..6 {
            history.extend(read_step(&format!("old{i}"), &format!("src/old{i}.rs"), 9_000));
        }
        for i in 0..4 {
            history.extend(read_step(&format!("new{i}"), &format!("src/new{i}.rs"), 25_000));
        }
        s.agent.restore(history);
        let result = s.agent.run("go on");
        assert_eq!((result.outcome, result.answer.as_str()), (Outcome::Done, "done"));
        assert_eq!(
            *notes.borrow(),
            vec![
                "context is filling up: dropped 6 old tool outputs".to_string(),
                "context is full: summarizing 21 earlier messages".into()
            ]
        );
        let seen = s.seen.borrow();
        assert_eq!(seen.len(), 2, "one summary call, then the turn's call");
        // The summary is written from the conversation with the six old outputs already stubbed.
        assert_eq!(seen[0][0]["content"], compact::SUMMARY_PROMPT);
        let source = seen[0][1]["content"].as_str().unwrap();
        assert_eq!(source.len(), 7_262);
        for i in 0..6 {
            assert!(source.contains(&format!("[output of read_file src/old{i}.rs removed to save context.")), "old{i}: {source}");
            assert!(source.contains(&format!("artifact_read out-{}", i + 1)), "old{i} kept to read back");
        }
        for i in 0..4 {
            assert!(!source.contains(&format!("[output of read_file src/new{i}.rs removed")), "new{i} was not stubbed");
            assert!(source.contains(&format!("RESULT of read_file src/new{i}.rs: // src/new{i}.rs: new{i}")), "new{i}");
        }
        // The request sent: the prompt, the checkpoint, its acknowledgement, the request.
        let sent = &seen[1];
        assert_eq!(sent.len(), 4);
        assert_eq!(conversation_size(sent), 722);
        let roles: Vec<&str> = sent.iter().map(|m| m["role"].as_str().unwrap()).collect();
        assert_eq!(roles, ["system", "user", "assistant", "user"]);
        let checkpoint = sent[1]["content"].as_str().unwrap();
        assert!(checkpoint.starts_with(compact::CHECKPOINT_HEAD) && checkpoint.contains("\n\nSUMMARY\n\n"), "{checkpoint}");
        assert!(checkpoint.contains("src/new0.rs, src/new1.rs, src/new2.rs, src/new3.rs, src/old0.rs"), "{checkpoint}");
        assert_eq!(sent[2]["content"], compact::ACKNOWLEDGEMENT);
        assert_eq!(sent[3]["content"], "go on");
        assert!(!sent.iter().any(|m| m["role"] == "tool"), "no tool output is left");
        assert_eq!(s.agent.messages.len(), 5, "and the answer after it");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    /// `chars` characters of numbered lines that start with `name`.
    fn numbered(name: &str, chars: usize) -> String {
        let text: String = (0..chars).map(|i| format!("{name} line {i:05}\n")).collect::<String>();
        text.chars().take(chars).collect()
    }

    #[test]
    fn a_nearly_full_8k_window_keeps_room_for_the_reply_and_shortens_new_results() {
        // Window 8,192; reserve 1,024 tokens: the whole request (conversation
        // and tool definitions) stays within (8,192 - 1,024) * 3 characters.
        let window_chars_less_reserve = (8_192 - 1_024) * CHARS_PER_TOKEN;
        let shell = "printf '%.0s0123456789' $(seq 1 500)";
        let step = calls(vec![
            ("read_file", json!({ "path": "a.txt" })),
            ("read_file", json!({ "path": "b.txt" })),
            ("run_shell", json!({ "command": shell })),
        ]);
        let mut s = setup("small-full", vec![Ok(step), Ok(text("SUMMARY")), Ok(text("done"))], 10);
        s.agent.set_context_window(8_192);
        std::fs::write(s.dir.join("a.txt"), numbered("a", 5_000)).unwrap();
        std::fs::write(s.dir.join("b.txt"), numbered("b", 5_000)).unwrap();
        let notes = notes_of(&mut s.agent);
        // Earlier conversation: the request and four old reads that nearly fill the budget.
        let mut history = vec![json!({ "role": "user", "content": "read the project" })];
        for i in 0..4 {
            history.extend(read_step(&format!("old{i}"), &format!("src/old{i}.rs"), 2_500));
        }
        s.agent.restore(history);
        let result = s.agent.run("go on");
        assert_eq!((result.outcome, result.answer.as_str()), (Outcome::Done, "done"));

        let seen = s.seen.borrow();
        assert_eq!(seen.len(), 3, "the step, the summary, the next call");
        let first = &seen[0];
        assert_eq!(first.iter().filter(|m| m["role"] == "tool").count(), 4, "the old reads fit before the step");
        // Older outputs went first, then the older part was summarized (as today).
        let notes = notes.borrow().clone();
        let at = |part: &str| notes.iter().position(|n| n.contains(part)).unwrap_or_else(|| panic!("no {part:?} in {notes:?}"));
        assert!(at("context is filling up: dropped") < at("context is full: summarizing"), "{notes:?}");
        assert_eq!(seen[1][0]["content"], compact::SUMMARY_PROMPT);
        assert!(seen[1][1]["content"].as_str().unwrap().contains("[output of read_file src/old0.rs removed"), "old0 dropped first");

        let sent = &seen[2];
        let definitions: usize = s.agent.definitions().iter().map(|d| d.to_string().len()).sum();
        let whole = conversation_size(sent) + definitions;
        assert!(whole <= window_chars_less_reserve, "room for the reply: {whole} > {window_chars_less_reserve}");
        assert!(!sent.iter().any(|m| m["content"].as_str().is_some_and(|c| c.contains("// src/old"))), "old outputs are gone");
        // The three new results are shortened, not dropped, each still answering its call.
        for (id, head, how) in [("c0", "[read_file a.txt]\na line 00000", "offset"), ("c1", "[read_file b.txt]\nb line 00000", "offset")]
            .into_iter()
            .chain([("c2", "[run_shell printf", "narrower command")])
        {
            let results: Vec<&Value> = sent.iter().filter(|m| m["role"] == "tool" && m["tool_call_id"] == id).collect();
            assert_eq!(results.len(), 1, "{id} answered once");
            let content = results[0]["content"].as_str().unwrap();
            assert!(content.starts_with(head), "{id} keeps its head: {content}");
            assert!(content.contains("[cut here:") && content.contains(how), "{id} says where it was cut: {content}");
            assert!(!content.starts_with("[output of "), "{id} is not a stub: {content}");
            assert!(content.len() < 5_000, "{id} is shorter: {}", content.len());
        }
        assert!(at("context is full: summarizing") < at("shortened 3 new tool outputs"), "{notes:?}");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn the_reply_reserve_is_an_eighth_of_the_window_within_bounds() {
        assert_eq!(reply_reserve(4_096), 1_024);
        assert_eq!(reply_reserve(8_192), 1_024);
        assert_eq!(reply_reserve(16_384), 2_048);
        assert_eq!(reply_reserve(32_768), 4_096);
        assert_eq!(reply_reserve(200_000), 4_096);
    }

    /// The system prompt, a request, one step of `calls` (name, target, result size).
    fn one_step(results: &[(&str, &str, usize)]) -> Vec<Value> {
        let tool_calls: Vec<Value> = results
            .iter()
            .enumerate()
            .map(|(i, (name, target, _))| {
                let args = if *name == "read_file" { json!({ "path": target }) } else { json!({ "command": target }) };
                json!({ "id": format!("c{i}"), "type": "function", "function": { "name": name, "arguments": args.to_string() } })
            })
            .collect();
        let mut messages = vec![
            json!({ "role": "system", "content": "sys" }),
            json!({ "role": "user", "content": "go" }),
            json!({ "role": "assistant", "content": null, "tool_calls": tool_calls }),
        ];
        for (i, (_, target, chars)) in results.iter().enumerate() {
            messages.push(json!({ "role": "tool", "tool_call_id": format!("c{i}"), "content": numbered(target, *chars) }));
        }
        messages
    }

    #[test]
    fn the_newest_results_are_shortened_in_proportion_and_keep_their_ids() {
        let mut messages = one_step(&[("read_file", "big.rs", 9_000), ("run_shell", "make", 3_000), ("read_file", "tiny.rs", 300)]);
        let before = conversation_size(&messages);
        let freed = shrink_newest_results(&mut messages, 6_000, 400);
        assert!(freed >= 6_000, "freed {freed}");
        assert_eq!(conversation_size(&messages), before - freed);
        let content = |i: usize| messages[i]["content"].as_str().unwrap().to_string();
        let (big, make, tiny) = (content(3), content(4), content(5));
        assert!(big.starts_with("big.rs line 00000") && big.contains("[cut here:") && big.contains("offset/limit"), "{big}");
        assert!(make.starts_with("make line 00000") && make.contains("Run a narrower command"), "{make}");
        assert!(big.len() > 2 * make.len(), "a share in proportion to size: {} vs {}", big.len(), make.len());
        assert_eq!(tiny, numbered("tiny.rs", 300), "a result under the floor is left whole");
        let ids: Vec<&str> = messages[3..].iter().map(|m| m["tool_call_id"].as_str().unwrap()).collect();
        assert_eq!(ids, ["c0", "c1", "c2"]);
        // Never below the floor, however much is over.
        let mut messages = one_step(&[("run_shell", "a", 5_000), ("run_shell", "b", 5_000)]);
        shrink_newest_results(&mut messages, 100_000, 400);
        for m in &messages[3..] {
            let c = m["content"].as_str().unwrap();
            assert!(c.len() >= 400 && c.len() < 700, "{}", c.len());
        }
        // Nothing over: nothing changed.
        let mut same = one_step(&[("run_shell", "a", 5_000)]);
        assert_eq!(shrink_newest_results(&mut same, 0, 400), 0);
        assert_eq!(same, one_step(&[("run_shell", "a", 5_000)]));
    }

    #[test]
    fn the_smallest_request_counts_the_prompt_the_tools_and_the_newest_results_at_the_floor() {
        let mut messages = one_step(&[("run_shell", "a", 5_000), ("read_file", "b", 200)]);
        // Older conversation before the step doesn't count: it can be summarized.
        messages.insert(1, json!({ "role": "user", "content": "x".repeat(50_000) }));
        let minimum = minimum_request_chars(&messages, 1_000, 400);
        let mut floored = messages.clone();
        shrink_newest_results(&mut floored, usize::MAX / 2, 400);
        let step: usize = floored[3..].iter().map(message_size).sum();
        assert_eq!(minimum, message_size(&messages[0]) + 1_000 + step);
        assert!(minimum < 3_000, "{minimum}");
    }

    #[test]
    fn small_window_mode_switches_at_16384() {
        for (window, small) in [(16_384, true), (16_385, false)] {
            let mut s = setup("small-switch", vec![], 10);
            s.agent.set_context_window(window);
            s.agent.messages.extend(one_step(&[("run_shell", "make", 60_000)]).into_iter().skip(1));
            let usable = if small { window - reply_reserve(window) } else { window };
            assert_eq!(s.agent.fit_request(usable * CHARS_PER_TOKEN, 0), Ok(()));
            let content = s.agent.messages[3]["content"].as_str().unwrap();
            assert_eq!(content.contains("[cut here:"), small, "{window}: {}", &content[..200.min(content.len())]);
            assert_eq!(content.starts_with("[output of run_shell make removed"), !small, "{window}");
            let _ = std::fs::remove_dir_all(&s.dir);
        }
    }

    #[test]
    fn an_8k_window_too_small_even_for_the_shortest_request_stops_with_a_diagnostic() {
        // Forty reads in one step: even with each result cut to its minimum
        // excerpt, the prompt, the tools, the results and the reply's reserve
        // are over 8,192 tokens.
        let reads: Vec<(&str, Value)> = (0..40).map(|i| ("read_file", json!({ "path": format!("f{i:02}.txt") }))).collect();
        let mut s = setup("small-minimum", vec![Ok(calls(reads)), Ok(text("SUMMARY")), Ok(text("done"))], 10);
        s.agent.set_context_window(8_192);
        for i in 0..40 {
            std::fs::write(s.dir.join(format!("f{i:02}.txt")), numbered(&format!("f{i:02}"), 1_000)).unwrap();
        }
        let result = s.agent.run("read them all");
        assert_eq!(s.seen.borrow().len(), 1, "no model call after the step: not even a summary");
        let Outcome::Failed(why) = result.outcome else { panic!("{:?}", result.outcome) };
        assert!(why.contains("8,192-token window is too small"), "names the window: {why}");
        assert!(why.contains("the prompt and tools") && why.contains("the newest results"), "what takes the room: {why}");
        assert!(why.contains("kept for the reply"), "{why}");
        assert!(why.contains("larger window") && why.contains("--context") && why.contains("narrower"), "what to do: {why}");
        assert_eq!(result.turns, 2);
        let last = s.agent.messages.iter().filter(|m| m["role"] == "tool").count();
        assert_eq!(last, 40, "every call still has its result in the conversation");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    /// `count` reads of `chars`-character files in one step, at an 8K window.
    fn many_reads(label: &str, count: usize, chars: usize, after: Vec<Result<Reply, ModelError>>) -> Setup {
        let reads: Vec<(&str, Value)> = (0..count).map(|i| ("read_file", json!({ "path": format!("f{i:02}.txt") }))).collect();
        let mut replies = vec![Ok(calls(reads))];
        replies.extend(after);
        let mut s = setup(label, replies, 10);
        s.agent.set_context_window(8_192);
        for i in 0..count {
            std::fs::write(s.dir.join(format!("f{i:02}.txt")), numbered(&format!("f{i:02}"), chars)).unwrap();
        }
        s
    }

    #[test]
    fn a_small_window_shortens_every_result_of_a_step_with_more_than_seven_calls() {
        let mut s = many_reads("small-twelve", 12, 1_500, vec![Ok(text("done"))]);
        let result = s.agent.run("read them all");
        assert_eq!(result.outcome, Outcome::Done);
        let seen = s.seen.borrow();
        assert_eq!(seen.len(), 2, "no summary: nothing older to summarize");
        let results: Vec<&str> = seen[1].iter().filter(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap()).collect();
        assert_eq!(results.len(), 12);
        for (i, content) in results.iter().enumerate() {
            assert!(!content.starts_with("[output of "), "c{i} is not a stub: {content}");
            assert!(content.contains("[cut here:"), "c{i} is shortened: {content}");
        }
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    /// The server's answer when a request is too long for it.
    fn too_long() -> Result<Reply, ModelError> {
        Err(ModelError::Fatal("the model server answered 400: context_length_exceeded".into()))
    }

    #[test]
    fn a_too_long_error_in_a_small_window_shortens_the_newest_result_instead_of_stubbing_it() {
        let read = call("read_file", json!({ "path": "big.txt" }));
        let mut s = setup("small-overflow", vec![Ok(read), too_long(), Ok(text("done"))], 10);
        s.agent.set_context_window(16_000);
        std::fs::write(s.dir.join("big.txt"), numbered("big", 6_000)).unwrap();
        let result = s.agent.run("read big.txt");
        assert_eq!(result.outcome, Outcome::Done);
        let seen = s.seen.borrow();
        assert_eq!(seen.len(), 3, "the step, the call that was too long, the retry");
        let retried = seen[2].iter().find(|m| m["role"] == "tool").unwrap()["content"].as_str().unwrap();
        assert!(!retried.starts_with("[output of "), "not a stub: {retried}");
        assert!(retried.contains("[cut here:") && retried.starts_with("big line 00000"), "shortened: {retried}");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    /// A server that counts more tokens than rak's estimate: it refuses any
    /// request with a tool output over `limit` characters. Reads big.txt
    /// first, writes summaries when asked, then answers.
    struct CountsMore {
        seen: Rc<RefCell<Vec<Vec<Value>>>>,
        limit: usize,
        summary: String,
    }

    impl Model for CountsMore {
        fn chat(&mut self, messages: &[Value], _tools: &[Value]) -> Result<Reply, ModelError> {
            self.seen.borrow_mut().push(messages.to_vec());
            if messages[0]["content"] == crate::compact::SUMMARY_PROMPT {
                return Ok(text(&self.summary));
            }
            let longest = messages.iter().filter(|m| m["role"] == "tool").map(message_size).max().unwrap_or(0);
            if longest > self.limit {
                return too_long();
            }
            if !messages.iter().any(|m| m["role"] == "tool") {
                return Ok(call("read_file", json!({ "path": "big.txt" })));
            }
            Ok(text("done"))
        }
    }

    #[test]
    fn a_too_long_error_in_a_small_window_summarizes_and_shortens_the_newest_result_before_retrying() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut s = setup("small-overflow-summary", vec![], 10);
        s.agent.set_context_window(8_192);
        s.agent.set_model(Box::new(CountsMore { seen: seen.clone(), limit: 4_000, summary: "SUMMARY of the earlier talk".into() }));
        // Some earlier conversation, small enough that rak's estimate says it all fits.
        for i in 0..4 {
            s.agent.messages.push(json!({ "role": "user", "content": format!("earlier question {i} {}", "q".repeat(200)) }));
            s.agent.messages.push(json!({ "role": "assistant", "content": format!("earlier answer {i} {}", "a".repeat(200)) }));
        }
        std::fs::write(s.dir.join("big.txt"), numbered("big", 5_500)).unwrap();
        let result = s.agent.run("read big.txt");
        assert_eq!(result.outcome, Outcome::Done, "{:?}", result.outcome);
        let seen = seen.borrow();
        let last = seen.last().unwrap();
        let retried = last.iter().find(|m| m["role"] == "tool").unwrap()["content"].as_str().unwrap();
        assert!(retried.contains("[cut here:") && retried.starts_with("big line 00000"), "shortened, not stubbed: {retried}");
        assert!(last.iter().any(|m| m["content"].as_str().is_some_and(|c| c.contains("SUMMARY of the earlier talk"))), "summarized");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn a_too_long_error_in_a_small_window_is_not_retried_when_the_summary_left_it_no_smaller() {
        // The summary is longer than the two short messages it replaces, and
        // the newest result is already under the floor: a retry would be
        // bigger than the request refused.
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut s = setup("small-overflow-long-summary", vec![], 10);
        s.agent.set_context_window(8_192);
        s.agent.set_model(Box::new(CountsMore { seen: seen.clone(), limit: 0, summary: "LONG SUMMARY ".repeat(300) }));
        s.agent.messages.push(json!({ "role": "user", "content": "earlier question" }));
        s.agent.messages.push(json!({ "role": "assistant", "content": "earlier answer" }));
        std::fs::write(s.dir.join("big.txt"), numbered("big", 300)).unwrap();
        let result = s.agent.run("read big.txt");
        let Outcome::Failed(why) = result.outcome else { panic!("{:?}", result.outcome) };
        assert!(why.contains("8,192-token window is too small"), "{why}");
        let calls: Vec<_> = seen.borrow().iter().filter(|m| m[0]["content"] != crate::compact::SUMMARY_PROMPT).cloned().collect();
        assert_eq!(calls.len(), 2, "the step and the refused call, no retry");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn a_too_long_error_in_a_small_window_with_nothing_to_shorten_stops_with_the_diagnostic() {
        // Three results already under the floor: nothing can shrink.
        let mut s = many_reads("small-overflow-floor", 3, 500, vec![too_long(), Ok(text("never"))]);
        s.agent.set_context_window(16_000);
        let result = s.agent.run("read them");
        let Outcome::Failed(why) = result.outcome else { panic!("{:?}", result.outcome) };
        assert!(why.contains("16,000-token window is too small"), "{why}");
        assert_eq!(s.seen.borrow().len(), 2, "no retry with stubs");
        let results: Vec<&Value> = s.agent.messages.iter().filter(|m| m["role"] == "tool").collect();
        assert!(results.iter().all(|m| !m["content"].as_str().unwrap().starts_with("[output of ")), "nothing stubbed");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    /// Reads new.txt, is refused once as too long, then answers; writes
    /// "SUMMARY" when asked for one.
    struct RefusesOnce {
        seen: Rc<RefCell<Vec<Vec<Value>>>>,
        calls: usize,
    }

    impl Model for RefusesOnce {
        fn chat(&mut self, messages: &[Value], _tools: &[Value]) -> Result<Reply, ModelError> {
            self.seen.borrow_mut().push(messages.to_vec());
            if messages[0]["content"] == crate::compact::SUMMARY_PROMPT {
                return Ok(text("SUMMARY"));
            }
            self.calls += 1;
            match self.calls {
                1 => Ok(call("read_file", json!({ "path": "new.txt" }))),
                2 => too_long(),
                _ => Ok(text("done")),
            }
        }
    }

    #[test]
    fn a_too_long_error_in_a_small_window_stubs_an_older_output_before_summarizing() {
        // 8K window: earlier requests, an older read of 6,000 characters, then
        // a newest read of 1,200. Stubbing the older output is enough.
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut s = setup("small-overflow-older-first", vec![], 10);
        s.agent.set_context_window(8_192);
        s.agent.set_model(Box::new(RefusesOnce { seen: seen.clone(), calls: 0 }));
        let mut history = Vec::new();
        for i in 0..3 {
            history.push(json!({ "role": "user", "content": format!("earlier question {i}") }));
            history.push(json!({ "role": "assistant", "content": format!("earlier answer {i}") }));
        }
        history.push(json!({ "role": "user", "content": "read the old file" }));
        history.extend(read_step("old", "src/old.rs", 6_000));
        history.push(json!({ "role": "assistant", "content": "read it" }));
        s.agent.restore(history);
        std::fs::write(s.dir.join("new.txt"), numbered("new", 1_200)).unwrap();
        let result = s.agent.run("read new.txt");
        assert_eq!(result.outcome, Outcome::Done, "{:?}", result.outcome);
        let seen = seen.borrow();
        assert!(seen.iter().all(|m| m[0]["content"] != crate::compact::SUMMARY_PROMPT), "no summary call");
        assert_eq!(seen.len(), 3, "the step, the refused call, the retry");
        let retried = &seen[2];
        let content = |id: &str| {
            retried.iter().find(|m| m["role"] == "tool" && m["tool_call_id"] == id).unwrap()["content"].as_str().unwrap().to_string()
        };
        assert!(content("old").starts_with("[output of read_file"), "the older output stubbed: {}", content("old"));
        let newest = retried.iter().rev().find(|m| m["role"] == "tool").unwrap()["content"].as_str().unwrap();
        assert_eq!(newest, numbered("new", 1_200), "the newest result whole");
        assert!(retried.iter().any(|m| m["content"] == "earlier question 0"), "the earlier requests kept");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn a_second_too_long_error_in_a_small_window_ends_with_the_small_window_diagnostic() {
        let read = call("read_file", json!({ "path": "big.txt" }));
        let mut s = setup("small-overflow-twice", vec![Ok(read), too_long(), too_long(), Ok(text("never"))], 10);
        s.agent.set_context_window(16_000);
        std::fs::write(s.dir.join("big.txt"), numbered("big", 6_000)).unwrap();
        let result = s.agent.run("read big.txt");
        let Outcome::Failed(why) = result.outcome else { panic!("{:?}", result.outcome) };
        assert!(why.contains("16,000-token window is too small"), "{why}");
        assert!(!why.contains("earlier part summarized"), "{why}");
        assert_eq!(s.seen.borrow().len(), 3, "the step, the refused call, the refused retry");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn a_fallback_to_a_small_window_gets_small_mode_from_its_first_call() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let bad_key = Script { replies: vec![Err(ModelError::Fatal("the model server answered 401: bad key".into()))], seen: seen.clone() };
        let (mut agent, dir) = small_ready("small-fallback", Box::new(bad_key), 32_768);
        let tools = Rc::new(RefCell::new(Vec::new()));
        let mut next = Some(KeepsTools(tools.clone()));
        agent.fallback = Some(Box::new(move |_, _| match next.take() {
            Some(model) => Next::Switch(fallback::Switch { model: Box::new(model), context_window: 8_192, label: "local · small".into() }),
            None => Next::NoneLeft,
        }));
        let result = agent.run("hi");
        assert_eq!(result.outcome, Outcome::Done, "{:?}", result.outcome);
        assert_eq!(agent.context_window(), 8_192);
        let tools = tools.borrow();
        let (prompt, first) = &tools[0];
        assert!(!first.contains(&"list_dir".to_string()), "{first:?}");
        assert_eq!(first.last().map(String::as_str), Some("load_tools"), "{first:?}");
        assert!(prompt.contains("SMALL") && !prompt.contains("BIG NOTE"), "the small prompt");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn after_the_diagnostic_the_next_request_goes_through() {
        let mut s = many_reads("small-after-diagnostic", 40, 1_000, vec![Ok(text("hi")), Ok(text("hi"))]);
        let first = s.agent.run("read them all");
        assert!(matches!(first.outcome, Outcome::Failed(_)), "{:?}", first.outcome);
        let next = s.agent.run("just tell me hi");
        assert_eq!(next.outcome, Outcome::Done, "the oversized step is now older conversation");
        let seen = s.seen.borrow();
        let sent = seen.last().unwrap();
        assert_eq!(sent.last().unwrap()["content"], "just tell me hi");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    /// Runs `calls` commands in one step, each printing `reps` * 10
    /// characters, then answers; its server says it runs `window` tokens.
    struct RunsAt {
        seen: Rc<RefCell<Vec<Vec<Value>>>>,
        window: usize,
        calls: usize,
        reps: usize,
    }

    impl Model for RunsAt {
        fn chat(&mut self, messages: &[Value], _tools: &[Value]) -> Result<Reply, ModelError> {
            self.seen.borrow_mut().push(messages.to_vec());
            if self.seen.borrow().len() == 1 {
                let args = |i: usize| json!({ "command": format!("printf '%.0s0123456789' $(seq 1 {})", self.reps + i) });
                return Ok(calls((0..self.calls).map(|i| ("run_shell", args(i))).collect()));
            }
            Ok(text("done"))
        }
        fn running_window(&self) -> Option<usize> {
            Some(self.window)
        }
    }

    #[test]
    fn a_window_lowered_to_above_16384_stubs_the_output_as_today() {
        // Six outputs of about 10,000 characters (run_shell's cap), over a
        // 20,000-token window: the oldest is stubbed, as before small-window mode.
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut s = setup("running-window-20k", vec![], 10);
        s.agent.set_context_window(128_000);
        s.agent.set_model(Box::new(RunsAt { seen: seen.clone(), window: 20_000, calls: 6, reps: 3_000 }));
        assert_eq!(s.agent.run("go").outcome, Outcome::Done);
        assert_eq!(s.agent.context_window(), 20_000);
        let seen = seen.borrow();
        assert_eq!(seen.len(), 2);
        let content = seen[1].iter().find(|m| m["role"] == "tool").unwrap()["content"].as_str().unwrap();
        assert!(content.starts_with("[output of run_shell"), "{}", &content[..200.min(content.len())]);
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn a_window_lowered_to_2000_stops_with_the_diagnostic() {
        let seen = Rc::new(RefCell::new(Vec::new()));
        let mut s = setup("running-window-2k", vec![], 10);
        s.agent.set_context_window(128_000);
        s.agent.set_model(Box::new(RunsAt { seen: seen.clone(), window: 2_000, calls: 1, reps: 3_000 }));
        let result = s.agent.run("go");
        let Outcome::Failed(why) = result.outcome else { panic!("{:?}", result.outcome) };
        assert!(why.contains("2,000-token window is too small"), "{why}");
        assert_eq!(seen.borrow().len(), 1, "no second model call");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn a_small_window_still_over_after_a_summary_stops_instead_of_sending() {
        // As in the 8K test above, but the summary written is itself too big:
        // with the new results at their floor the request is still over.
        let shell = "printf '%.0s0123456789' $(seq 1 500)";
        let step = calls(vec![
            ("read_file", json!({ "path": "a.txt" })),
            ("read_file", json!({ "path": "b.txt" })),
            ("run_shell", json!({ "command": shell })),
        ]);
        let huge = "S".repeat(30_000);
        let mut s = setup("small-big-summary", vec![Ok(step), Ok(text(&huge)), Ok(text("never"))], 10);
        s.agent.set_context_window(8_192);
        std::fs::write(s.dir.join("a.txt"), numbered("a", 5_000)).unwrap();
        std::fs::write(s.dir.join("b.txt"), numbered("b", 5_000)).unwrap();
        let mut history = vec![json!({ "role": "user", "content": "read the project" })];
        for i in 0..4 {
            history.extend(read_step(&format!("old{i}"), &format!("src/old{i}.rs"), 2_500));
        }
        s.agent.restore(history);
        let result = s.agent.run("go on");
        let Outcome::Failed(why) = result.outcome else { panic!("{:?}", result.outcome) };
        assert!(why.contains("8,192-token window is too small"), "{why}");
        assert_eq!(s.seen.borrow().len(), 2, "the step and the summary; nothing sent over budget");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn the_diagnostic_without_a_tool_step_names_the_latest_message() {
        let mut s = setup("small-huge-message", vec![Ok(text("never"))], 10);
        s.agent.set_context_window(8_192);
        let result = s.agent.run(&"x".repeat(40_000));
        let Outcome::Failed(why) = result.outcome else { panic!("{:?}", result.outcome) };
        assert!(why.contains("your latest message"), "{why}");
        assert!(!why.contains("the newest results"), "{why}");
        assert_eq!(s.seen.borrow().len(), 0);
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    /// The 8K scenario of `a_nearly_full_8k_window_…`, with `configure`
    /// applied before the run; the requests sent come back.
    fn small_full_with(label: &str, configure: impl FnOnce(&mut Agent)) -> Vec<Vec<Value>> {
        let shell = "printf '%.0s0123456789' $(seq 1 500)";
        let step = calls(vec![
            ("read_file", json!({ "path": "a.txt" })),
            ("read_file", json!({ "path": "b.txt" })),
            ("run_shell", json!({ "command": shell })),
        ]);
        let mut s = setup(label, vec![Ok(step), Ok(text("SUMMARY")), Ok(text("done"))], 10);
        s.agent.set_context_window(8_192);
        std::fs::write(s.dir.join("a.txt"), numbered("a", 5_000)).unwrap();
        std::fs::write(s.dir.join("b.txt"), numbered("b", 5_000)).unwrap();
        let mut history = vec![json!({ "role": "user", "content": "read the project" })];
        for i in 0..4 {
            history.extend(read_step(&format!("old{i}"), &format!("src/old{i}.rs"), 2_500));
        }
        s.agent.restore(history);
        configure(&mut s.agent);
        let result = s.agent.run("go on");
        assert_eq!(result.outcome, Outcome::Done, "{label}");
        let seen = s.seen.borrow().clone();
        let _ = std::fs::remove_dir_all(&s.dir);
        seen
    }

    #[test]
    fn a_note_after_the_newest_step_does_not_let_the_summary_take_its_results() {
        let timed = |agent: &mut Agent| {
            agent.time_limit = Some((Instant::now() - Duration::from_secs(540), Duration::from_secs(600)));
        };
        let budgeted = |agent: &mut Agent| agent.input_budget = Some(12);
        for (label, seen) in [
            ("small-time-note", small_full_with("small-time-note", timed)),
            ("small-budget-note", small_full_with("small-budget-note", budgeted)),
        ] {
            let sent = seen.last().unwrap();
            for id in ["c0", "c1", "c2"] {
                let results: Vec<&str> = sent
                    .iter()
                    .filter(|m| m["role"] == "tool" && m["tool_call_id"] == id)
                    .map(|m| m["content"].as_str().unwrap())
                    .collect();
                assert_eq!(results.len(), 1, "{label}: {id} answered once in {sent:?}");
                assert!(!results[0].starts_with("[output of ") && results[0].contains("[cut here:"), "{label}: {id}: {}", results[0]);
            }
            let request = sent.iter().any(|m| m["role"] == "user" && m["content"].as_str().is_some_and(|c| c.starts_with("go on")));
            assert!(request, "{label}: the person's request is kept");
        }
    }

    #[test]
    fn a_conversation_too_big_for_a_4000_window_stops_after_the_summary() {
        let mut s = setup("compact-ahead-4k", vec![Err(ModelError::Fatal("down".into())), Ok(text("never"))], 10);
        s.agent.set_context_window(4_000);
        s.agent.restore(earlier_chat());
        let result = s.agent.run("request 4");
        let Outcome::Failed(why) = result.outcome else { panic!("{:?}", result.outcome) };
        assert!(why.contains("4,000-token window is too small"), "{why}");
        assert_eq!(s.seen.borrow().len(), 1, "the summary call only");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn the_last_word_in_a_small_window_is_fitted_first() {
        // One turn: six reads of 4,000 characters, then the turn limit's
        // last call, which is over the 8K window's budget unless fitted.
        let mut s = many_reads("small-last-word", 6, 4_000, vec![Ok(text("where things stand"))]);
        s.agent.config.max_turns = 1;
        let result = s.agent.run("read them all");
        assert_eq!((result.outcome, result.answer.as_str()), (Outcome::MaxTurns, "where things stand"));
        let seen = s.seen.borrow();
        let sent = seen.last().unwrap();
        assert!(conversation_size(sent) <= (8_192 - 1_024) * CHARS_PER_TOKEN, "{}", conversation_size(sent));
        let results: Vec<&str> = sent.iter().filter(|m| m["role"] == "tool").map(|m| m["content"].as_str().unwrap()).collect();
        assert_eq!(results.len(), 6);
        assert!(results.iter().all(|c| !c.starts_with("[output of ") && c.contains("[cut here:")), "{results:?}");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn a_too_long_error_with_nothing_to_shrink_fails_and_says_why() {
        let too_long = || Err(ModelError::Fatal("the model server answered 400: context_length_exceeded".into()));
        let mut s = setup("overflow-alone", vec![too_long(), too_long()], 10);
        let result = s.agent.run("one huge message");
        let Outcome::Failed(why) = result.outcome else { panic!("{:?}", result.outcome) };
        assert!(why.contains("latest message or tool output alone is too big"), "{why}");
        assert_eq!(s.seen.borrow().len(), 1, "nothing could shrink, so no second call");
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn the_prompt_names_the_folder_and_carries_project_notes() {
        let p = system_prompt(Path::new("/work/app"), true, Some("Run `make check` before finishing.\n"));
        assert!(p.contains("The project folder is /work/app."));
        assert!(p.contains("READ-ONLY mode"));
        assert!(p.ends_with("Run `make check` before finishing."));
        assert!(!system_prompt(Path::new("/w"), false, None).contains("READ-ONLY"));
        // A solved task ends the run; extra work is named, not done.
        assert!(p.contains("Know when you are done") && p.contains("work nobody asked for"));
        // When to delegate, and when not.
        assert!(p.contains("Sub-agents") && p.contains("`writes` paths") && p.contains("Don't delegate a small"));
    }

    #[test]
    fn a_stop_request_ends_the_run_and_answers_every_call() {
        let mut s = setup(
            "stop",
            vec![Ok(calls(vec![("list_dir", json!({ "path": "." })), ("list_dir", json!({ "path": "." }))])), Ok(text("never"))],
            10,
        );
        // Ctrl-C arrives while the first tool is running.
        let stop = s.agent.stop.clone();
        s.agent.on_event(move |event| {
            if matches!(event, Event::ToolFinished { .. }) {
                stop.request();
            }
        });
        let result = s.agent.run("look");
        assert_eq!(result.outcome, Outcome::Stopped);
        assert_eq!(s.seen.borrow().len(), 1, "no model call after the stop");
        let tool_results: Vec<&Value> = s.agent.messages.iter().filter(|m| m["role"] == "tool").collect();
        assert_eq!(tool_results.len(), 2, "each call needs its result or the next request is malformed");
        assert!(tool_results[1]["content"].as_str().unwrap().contains("stopped"));
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn streamed_text_arrives_as_deltas_and_clear_forgets_the_conversation() {
        let mut s = setup("stream", vec![Ok(text("All done."))], 5);
        s.agent.stream = true;
        let heard = Rc::new(RefCell::new(String::new()));
        let sink = heard.clone();
        s.agent.on_event(move |event| {
            if let Event::Delta(piece) = event {
                sink.borrow_mut().push_str(piece);
            }
        });
        let result = s.agent.run("go");
        assert_eq!(result.answer, "All done.");
        assert_eq!(*heard.borrow(), "All done.");
        assert_eq!(s.agent.last_prompt_tokens, 10);
        s.agent.clear();
        assert_eq!(s.agent.messages.len(), 1);
        let _ = std::fs::remove_dir_all(&s.dir);
    }

    #[test]
    fn images_are_counted_at_a_flat_rate_and_old_ones_are_dropped_first_when_full() {
        let image = Image { media_type: "image/png".into(), data: "A".repeat(500_000) };
        let shown = image_message(&[image]);
        assert!(message_size(&shown) < 6_000, "an image counts as about 1,600 tokens, not its base64 length");
        assert_eq!(shown["content"][1]["type"], "image_url");

        let mut messages = vec![json!({ "role": "system", "content": "sys" }), shown];
        messages.extend((0..10).map(|i| json!({ "role": "user", "content": format!("message {i}") })));
        assert_eq!(trim_context(&mut messages, 100_000), 0, "under budget: kept");
        assert_eq!(trim_context(&mut messages, 500), 1);
        assert_eq!(messages[1]["content"], json!(IMAGE_DROPPED));
    }
}
