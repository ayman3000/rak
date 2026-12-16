//! `brainstorm` in a chat: the chat's model talks a question through with
//! another model set up here, for a few rounds, and gets the answers back as
//! data (rak::brainstorm, ported from Naseem). The partner has no tools and
//! sees only what it is handed. One brainstorm per request; its tokens count
//! as the request's.

use super::args::Options;
use super::output::Ui;
use super::session::{backend, make_provider};
use super::settings::key;
use super::style::Style;
use rak::brainstorm::{self, Match};
use rak::interrupt::Stop;
use rak::provider::Usage;
use rak::text::one_line;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// (name, label, model ids) of a provider set up here.
type Listed = (String, String, Vec<String>);

pub struct BrainstormTool {
    pub o: Options,
    pub stop: Stop,
    pub ui: Rc<RefCell<Ui>>,
    /// What the partner spent, added to the request's count (shared with delegate's).
    pub usage: Rc<Cell<Usage>>,
    /// Brainstormed in this request already: `run_one` clears it.
    pub used: Rc<Cell<bool>>,
    /// The providers' model lists, asked for once per chat.
    pub lists: RefCell<Vec<Listed>>,
    /// Brainstorm mode (`/brainstorm on`): the partner (provider, model). The
    /// chat's model brainstorms with it at decision points by itself.
    pub mode: RefCell<Option<(String, String)>>,
}

/// The tool as the agent holds it; the chat keeps the same one for /brainstorm.
pub struct Shared(pub Rc<BrainstormTool>);

/// Added to each request while brainstorm mode is on.
pub fn mode_note(model: &str) -> String {
    format!(
        "(From rak, not typed by the person:) The person turned on brainstorming with another model in this chat, with {model} as the partner: at a real decision point in this request — a design or product choice, a plan before building, a fix that failed twice — call brainstorm (model empty) before you decide, and give its ideas as its own. Not for simple questions, routine steps or tool work."
    )
}

/// The providers set up here: a key, a ChatGPT sign-in, or the default local server.
fn set_up() -> Vec<&'static rak::providers::Provider> {
    let default = key("RAK_PROVIDER");
    let mut providers: Vec<&rak::providers::Provider> = rak::providers::all()
        .iter()
        .filter(|p| match (&p.key, p.chatgpt) {
            (_, true) => rak::chatgpt::auth::status().is_some(),
            (Some(k), _) => key(k).is_some(),
            (None, _) => default.as_deref() == Some(p.name.as_str()),
        })
        .collect();
    providers.sort_by_key(|p| (default.as_deref() != Some(p.name.as_str()), !p.chatgpt));
    providers
}

impl BrainstormTool {
    /// The model lists of the providers a name may mean: those whose name it
    /// says, else all set up. Each provider's last-picked model counts even
    /// when its list can't be read.
    fn lists_for(&self, name: &str) -> Vec<Listed> {
        let low = name.to_lowercase();
        let all = set_up();
        let named: Vec<&rak::providers::Provider> =
            all.iter().copied().filter(|p| low.contains(&p.name.to_lowercase()) || low.contains(&p.label.to_lowercase())).collect();
        let wanted = if named.is_empty() { all } else { named };
        let mut out = Vec::new();
        for p in wanted {
            if let Some(known) = self.lists.borrow().iter().find(|l| l.0 == p.name) {
                out.push(known.clone());
                continue;
            }
            let mut po = self.o.clone();
            (po.provider, po.model, po.base_url) = (Some(p.name.clone()), None, None);
            let mut models =
                backend(&po, None).ok().and_then(|b| make_provider(&po, &b, "", &self.stop).list_models_quickly().ok()).unwrap_or_default();
            if let Some(last) = super::settings::last_model(&p.name) {
                if !models.contains(&last) {
                    models.push(last);
                }
            }
            let listed = (p.name.clone(), p.label.clone(), models);
            self.lists.borrow_mut().push(listed.clone());
            out.push(listed);
        }
        out
    }

    /// The partner: the one named, else the setting. Err: what to tell the chat's model.
    pub fn partner(&self, name: &str) -> Result<(String, String), String> {
        if name.is_empty() {
            if let Some(on) = self.mode.borrow().clone() {
                return Ok(on);
            }
            let model = key("RAK_BRAINSTORM_MODEL").filter(|m| !m.trim().is_empty());
            let provider = key("RAK_BRAINSTORM_PROVIDER").filter(|p| !p.trim().is_empty());
            return match (provider, model) {
                (Some(p), Some(m)) => Ok((p, m)),
                (None, Some(m)) => self.partner(&m),
                _ => {
                    let some: Vec<String> = set_up()
                        .iter()
                        .filter_map(|p| super::settings::last_model(&p.name).map(|m| format!("{m} ({})", p.label)))
                        .take(4)
                        .collect();
                    Err(format!(
                        "No brainstorm partner is set (/brainstorm on MODEL, or RAK_BRAINSTORM_MODEL in /settings). Ask the user which model to brainstorm with{} — a different vendor than yours usually adds more.",
                        if some.is_empty() { String::new() } else { format!(", e.g. {}", some.join(", ")) }
                    ))
                }
            };
        }
        let lists = self.lists_for(name);
        match brainstorm::resolve(name, &lists, key("RAK_PROVIDER").as_deref()) {
            Match::One(p, m) => Ok((p, m)),
            Match::Several(hits) => {
                let shown: Vec<String> = hits.iter().take(8).map(|(p, m)| format!("{m} ({p})")).collect();
                let more = if hits.len() > 8 { format!(" and {} more", hits.len() - 8) } else { String::new() };
                Err(format!(
                    "“{name}” matches several models set up here: {}{more}. Ask the user which one, then call brainstorm again with that exact name.",
                    shown.join("; ")
                ))
            }
            Match::None(closest) => Err(format!(
                "I can't find “{name}” among the models set up here{}. Tell the user, and don't brainstorm with another model instead.",
                if closest.is_empty() { String::new() } else { format!("; closest: {}", closest.join(", ")) }
            )),
        }
    }

    fn brainstorm(&self, args: &Value) -> Result<String, String> {
        let question = args["question"].as_str().unwrap_or("").trim();
        if question.is_empty() {
            return Err("Pass `question`.".to_string());
        }
        if self.used.get() {
            return Err("Already brainstormed once in this request: use what you have; the user can ask again.".to_string());
        }
        let context = args["context"].as_str().unwrap_or("");
        let name = args["model"].as_str().unwrap_or("").trim();
        let (provider, model) = self.partner(name)?;
        let mut po = self.o.clone();
        (po.provider, po.model, po.base_url) = (Some(provider.clone()), Some(model.clone()), None);
        let b = backend(&po, Some(&model)).map_err(|why| format!("{model} at {provider} can't be used: {why}. Tell the user."))?;
        let mut partner = make_provider(&po, &b, &model, &self.stop);
        let setting = key("RAK_BRAINSTORM_ROUNDS").and_then(|r| r.trim().parse().ok());
        let total = brainstorm::clamp_rounds(args["rounds"].as_i64(), setting);
        self.used.set(true);
        let mut messages = vec![json!({ "role": "system", "content": brainstorm::INSTRUCTIONS })];
        let mut answers: Vec<String> = Vec::new();
        let (mut stopped_early, mut note) = (false, None);
        for round in 1..=total {
            let ask =
                if round == 1 { brainstorm::first_ask(question, context) } else { format!("Round {round}. {}", brainstorm::FOLLOW_UP) };
            messages.push(json!({ "role": "user", "content": ask }));
            self.ui.borrow_mut().progress(Some(Style::Dim), &format!("  brainstorm · {model} at {provider} · round {round} of {total}…"));
            match partner.chat(&messages, &[]) {
                Ok(reply) => {
                    let mut spent = self.usage.get();
                    spent.add(reply.usage);
                    self.usage.set(spent);
                    let answer = rak::provider::without_thinking(&reply.content).trim().to_string();
                    if brainstorm::is_closing(&answer) {
                        stopped_early = true;
                        break;
                    }
                    self.ui.borrow_mut().progress(Some(Style::Dim), &format!("    {}", one_line(&answer, 110)));
                    messages.push(json!({ "role": "assistant", "content": answer.clone() }));
                    answers.push(answer);
                }
                Err(e) => {
                    note = Some(if self.stop.requested() { "stopped".to_string() } else { format!("{model} failed: {e}") });
                    break;
                }
            }
        }
        if answers.is_empty() {
            return Err(match note {
                Some(why) => format!("The brainstorm didn't happen ({why}). Go on without it and tell the user."),
                None => "The partner had nothing to add. Go on without it.".to_string(),
            });
        }
        let mut text = brainstorm::result(&format!("{model} ({provider})"), &answers, stopped_early);
        if let Some(why) = note {
            text.push_str(&format!("\n\n(It ended early: {why}.)"));
        }
        if model == self.o.model.clone().unwrap_or_default() {
            text.push_str("\n\nNote: that is the same model as this chat; a different vendor usually adds more.");
        }
        Ok(text)
    }
}

impl rak::tools::Tool for Shared {
    fn name(&self) -> &str {
        "brainstorm"
    }

    fn description(&self) -> &str {
        "Talk a question through with another model for a few rounds, and get its answers back — when the user asks (\"brainstorm with opus 5.5\", \"ask glm what it thinks\", \"get a second opinion from …\"), or at a real decision point the user would want a second view on (a design choice, a plan before building, a fix that failed twice). Not for simple questions or routine steps. Pass the partner as the user named it (any model set up here; empty for the default partner), the question, and everything it needs — the goal, your findings, the plan, constraints, your own first ideas — since it sees nothing else and has no tools. Once per request."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "model": { "type": "string", "description": "The partner model as the user named it (\"opus 5.5\", \"openrouter kimi\"); empty for the default partner." },
                "question": { "type": "string", "description": "What to brainstorm." },
                "context": { "type": "string", "description": "What the partner needs: the goal, your findings, the plan, constraints, your first ideas." },
                "rounds": { "type": "integer", "description": "Rounds, 1-6, only when the user asked for a number." }
            },
            "required": ["question", "context"]
        })
    }

    fn run(&self, args: &Value) -> rak::tools::ToolResult {
        // A name that matches nothing or several models, or a partner that
        // failed, is something to tell the user, not a step to fix: ok.
        match self.0.brainstorm(args) {
            Ok(text) | Err(text) => rak::tools::ToolResult::ok(text),
        }
    }
}
