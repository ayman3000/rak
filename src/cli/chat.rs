//! The chat: the welcome panel, the prompt loop and the slash commands.

use super::args::Options;
use super::editor::Editor;
use super::output;
use super::picker::{self, Choice, Picked};
use super::session::{
    backend, make_helper_backend, make_provider, provider_label, run_one, sync_helper_model, window_for, Backend, Session,
};
use super::settings::{give_key, home, key, key_files, key_source, last_model, remember_model};
use super::style::{cut, pad, paint, Style};
use super::{commands, menu, skills_command, term, welcome, VERSION};
use rak::provider::Model;
use rak::text::grouped;
use rak::text::one_line;
use serde_json::json;

pub fn mode_label(s: &Session) -> &'static str {
    if s.o.read_only {
        "read-only"
    } else if s.auto.get() {
        "auto mode"
    } else if s.granted.borrow().everything {
        // The person answered A, in this chat or the one it continues.
        "runs without asking"
    } else {
        "asks before changes"
    }
}

/// What decides whether a chat says how to set up the project's notes.
pub struct NotesTip {
    pub has_notes: bool,
    /// --read-only or --no-notes: nothing would be written.
    pub writes_off: bool,
    /// `rak -c`: the person came to carry on, not to set up.
    pub continuing: bool,
    /// The home folder or the top of the disk: not a project.
    pub broad: bool,
    /// Nothing in the folder to look at yet.
    pub empty: bool,
    /// The person said no here (alpha.43 asked a question).
    pub declined: bool,
    /// Chats in this folder that showed the tip already.
    pub shown: usize,
}

/// A tip is for learning that /init exists, not a standing notice.
pub const NOTES_TIP_TIMES: usize = 3;

/// Pure — unit-tested. Whether to show the tip: in a project that has no
/// notes, the first few chats there.
pub fn tips_notes(t: &NotesTip) -> bool {
    !t.has_notes && !t.writes_off && !t.continuing && !t.broad && !t.empty && !t.declined && t.shown < NOTES_TIP_TIMES
}

/// A project with no notes yet: one line saying /init sets them up. Many
/// never find /init. It is a line and not a question: a question stood
/// between the person and the prompt, swallowed a request typed at it, and
/// took that request for a no.
fn tip_notes(s: &Session, color: bool) {
    let empty = std::fs::read_dir(&s.cwd)
        .map(|entries| !entries.flatten().any(|e| !e.file_name().to_string_lossy().starts_with('.')))
        .unwrap_or(true);
    let tip = NotesTip {
        has_notes: s.has_notes,
        writes_off: s.o.read_only || s.o.no_notes,
        continuing: s.o.continue_last,
        broad: super::session::broad_folder_warning(&s.cwd, &home(), true).is_some(),
        empty,
        declined: super::trust::notes_declined(&s.cwd),
        shown: super::trust::notes_tips_shown(&s.cwd),
    };
    if !tips_notes(&tip) {
        return;
    }
    println!();
    println!(
        "{}",
        paint(
            color,
            Style::Dim,
            "No rak notes in this project yet. Type /init to set them up (about a minute), so every chat here starts knowing the project."
        )
    );
    super::trust::note_tip_shown(&s.cwd);
}

pub fn banner(s: &Session) {
    let info = welcome::Info {
        version: VERSION.to_string(),
        model: s.model.clone(),
        server: welcome::server_name(&s.backend.base_url),
        folder: welcome::short_path(&s.cwd.to_string_lossy(), &home(), 24),
        branch: welcome::git_branch(&s.cwd),
        mode: mode_label(s).to_string(),
        window: s.window,
        notes: (!s.instruction_files.is_empty())
            .then(|| ("rules".to_string(), s.instruction_files.join(", ")))
            .into_iter()
            .chain(s.has_notes.then(|| ("notes".to_string(), "rak/ (/notes)".to_string())))
            .chain(key_files().iter().map(|f| ("config".to_string(), welcome::short_path(&f.to_string_lossy(), &home(), 26))))
            .chain(
                (s.memory_notes > 0)
                    .then(|| ("memory".to_string(), format!("{} note{}", s.memory_notes, if s.memory_notes == 1 { "" } else { "s" }))),
            )
            .chain({
                let count = s.skills.read().unwrap().len();
                (count > 0).then(|| ("skills".to_string(), format!("{count} (/skills)")))
            })
            .chain(vision_note(s).map(|note| ("vision".to_string(), note)))
            .chain(s.helper_fixed.as_ref().map(|(b, m, _)| {
                ("helpers".to_string(), short_name(&format!("{}/{m}", b.provider.as_deref().unwrap_or(b.base_url.as_str()))))
            }))
            .chain(s.talk.as_ref().map(|member| ("talk".to_string(), super::talk_command::room_short(member))))
            .collect(),
        tool_groups: welcome::group(
            &s.core_tools.iter().map(String::as_str).collect::<Vec<_>>(),
            &s.mcp_servers,
            &s.mcp_pending.as_ref().map(|pending| pending.names()).unwrap_or_default(),
        ),
        tool_count: s.agent.tool_names().len(),
        warnings: s.mcp_problems.iter().chain(&s.window_note).cloned().collect(),
    };
    for line in welcome::panel(&info, term::size().0, s.ui.borrow().out_color) {
        println!("{line}");
    }
}

/// The welcome panel's vision line: the model that looks at images for one
/// that can't, or, for a model that can't see with none set, how to set one.
fn vision_note(s: &Session) -> Option<String> {
    match (&s.vision, s.main_sees) {
        (Some(vision), Some(true)) => Some(format!("{} (unused: the model sees)", short_name(&vision.lock().ok()?.name))),
        (Some(vision), _) => Some(short_name(&vision.lock().ok()?.name)),
        (None, Some(false)) => Some("none: set RAK_VISION_MODEL".to_string()),
        (None, _) => None,
    }
}

/// "provider/model" cut to fit the panel's left column.
fn short_name(name: &str) -> String {
    let chars: Vec<char> = name.chars().collect();
    if chars.len() <= 24 {
        name.to_string()
    } else {
        format!("…{}", chars[chars.len() - 23..].iter().collect::<String>())
    }
}

pub fn run(s: &mut Session, editor: &mut Editor) {
    banner(s);
    if let Some(warning) = super::session::broad_folder_warning(&s.cwd, &home(), true) {
        println!("{}", paint(s.ui.borrow().out_color, Style::Yellow, &warning));
    }
    let color = s.ui.borrow().out_color;
    tip_notes(s, color);
    // A newer release, as the last check saw it; then a new look behind the prompt, every 6 hours (1 hour while nothing newer is known).
    let at_start = super::update::notice();
    if let Some(newer) = &at_start {
        println!("{}", paint(color, Style::Yellow, newer));
    }
    // A release this look finds is said in this chat too, once, before the next prompt.
    let found = super::update::check_in_background(at_start);
    // What the prompt last said about background helpers, kept across prompts
    // so a note is shown once per result.
    let seen = std::rc::Rc::new(std::cell::Cell::new(0usize));
    let count = std::rc::Rc::new(std::cell::Cell::new(s.jobs.running_count()));
    // Once ever: offer to fill in the person's profile (user.md).
    super::me::offer(s);
    if s.o.remote {
        super::remote::attach(s);
    }
    loop {
        if let Some(newer) = super::update::take_notice(&found) {
            println!("{}", paint(color, Style::Yellow, &newer));
        }
        // The phone (with /remote): its requests come in at the prompt.
        super::remote::check_taken(s);
        let link = super::remote::live(s);
        match &link {
            Some(link) => {
                link.set_status(super::remote::status_line(s));
                let phone = link.clone();
                editor.set_wake(Some(Box::new(move || phone.next_text())));
            }
            None => editor.set_wake(None),
        }
        // The chat's commands, then one for each skill (they come and go in a chat).
        let skill_commands = skill_commands(s);
        let mut slash_commands = menu::commands(commands::HELP);
        slash_commands.extend(skill_commands.iter().map(|(command, _)| command.clone()));
        editor.set_commands(slash_commands.clone());
        let mut known: Vec<&str> = commands::KNOWN.to_vec();
        known.extend(skill_commands.iter().map(|(command, _)| command.name.as_str()));
        let folder = s.cwd.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
        println!();
        println!(
            "{}",
            welcome::status_rule(
                &s.model,
                effort_now(s).as_deref(),
                s.agent.last_prompt_tokens as usize,
                s.window,
                &folder,
                welcome::git_branch(&s.cwd).as_deref(),
                "",
                term::size().0,
                color
            )
        );
        if let Some(text) = s.next_line.take() {
            editor.start_with(&text);
        }
        let mode = format!("{}{}{}", mode_label(s), brainstorm_label(s), super::goal_command::label(s));
        let jobs = s.jobs.clone();
        editor.set_footer(Some(Box::new(move |cols, guess| welcome::input_footer(&mode, cols, guess, color, jobs.running_count()))));
        // Background helpers: a note when one ends, the footer redrawn when
        // their count changes, and the answers reported at an empty prompt.
        // Helpers started during the last request: no redraw just for them.
        count.set(s.jobs.running_count());
        let (jobs, said, counted) = (s.jobs.clone(), seen.clone(), count.clone());
        editor.set_news(Some(Box::new(move || {
            let (news, now_seen, now_count) = news_from(said.get(), counted.get(), jobs.ended_waiting(), jobs.running_count());
            said.set(now_seen);
            counted.set(now_count);
            news
        })));
        editor.set_ghost(Some(s.suggestion.clone()));
        // A request typed before the prompt was up (at the profile question) runs as typed.
        let typed_already = s.run_line.take().inspect(|text| println!("{} {text}", paint(color, Style::C45, "❯")));
        let Some(mut line) = typed_already.or_else(|| editor.read_line("❯ ", Style::C45, true)) else {
            if may_quit(s) {
                break;
            }
            continue;
        };
        if editor.take_deliver() {
            deliver_helpers(s);
            seen.set(0); // taken: the next result is noted afresh
            continue;
        }
        let from_phone = link.as_ref().is_some_and(|link| link.take_from_phone());
        if from_phone {
            let link = link.clone().unwrap();
            if line.starts_with('/') {
                super::remote::phone_command_in_chat(s, &link, &line);
                continue;
            }
            println!("{}", paint(color, Style::Dim, "(from the phone)"));
            if super::goal_command::takes(s, &line) {
                super::goal_command::resume(s, &line, true);
                seen.set(0);
                continue;
            }
            println!();
            link.set_busy(true);
            link.begin(&line, true);
            let more = extras(s);
            seen.set(0); // taken: a result that ends during the request is noted
            s.extra = join_extra(s.extra.take(), more);
            run_one(s, &line);
            link.set_busy(false);
            continue;
        }
        // A trailing backslash continues the request on the next line.
        while line.ends_with('\\') {
            line.pop();
            match editor.read_line("… ", Style::Dim, false) {
                Some(more) => line = format!("{line}\n{more}"),
                None => break,
            }
        }
        // "/mo" + Enter runs the menu's first match, "/model".
        let input = menu::resolve(line.trim(), &slash_commands, &known);
        if input.is_empty() {
            continue;
        }
        if input.starts_with('/') {
            if !run_command(s, &input) && may_quit(s) {
                break;
            }
            continue;
        }
        if super::goal_command::takes(s, &input) {
            super::goal_command::resume(s, &input, false);
            seen.set(0);
            continue;
        }
        println!();
        let link = super::remote::live(s);
        if let Some(link) = &link {
            link.set_busy(true);
            link.begin(&input, false);
        }
        let more = extras(s);
        seen.set(0); // taken: a result that ends during the request is noted
        s.extra = join_extra(s.extra.take(), more);
        run_one(s, &input);
        if let Some(link) = &link {
            link.set_busy(false);
        }
    }
    super::remote::detach(s, "⏹ The rak session ended. Its chat is saved: rak -c continues it at the computer.");
    offer_to_stop_jobs(s);
    println!("{}", paint(color, Style::Dim, "bye"));
}

/// A "/" command for each skill the agent can load in this chat.
/// Pure — unit-tested. What the prompt starts with once a skill is picked:
/// its command and a space, ready for the request. A skill with no command
/// of its own (its name is one of rak's commands) is asked for in words.
pub fn skill_start(name: &str, commands: &[(menu::Command, String)]) -> String {
    match commands.iter().find(|(_, skill)| skill == name) {
        Some((command, _)) => format!("{} ", command.name),
        None => format!("Use the skill \"{name}\": "),
    }
}

/// `/skills`: the skills as a list to pick from. Nobody remembers their
/// names, so picking one starts the next prompt with its command and the
/// person types only the request. Without a terminal to draw on, or with no
/// skills, the plain list.
fn pick_skill(s: &mut Session, color: bool) {
    use std::io::IsTerminal;
    let dim = |text: &str| paint(color, Style::Dim, text);
    loop {
        let on: Vec<(String, String)> =
            s.skills.read().unwrap().iter().map(|skill| (skill.name.clone(), skill.description.clone())).collect();
        let off: Vec<(String, String)> =
            s.skills_off.read().unwrap().iter().map(|skill| (skill.name.clone(), skill.description.clone())).collect();
        if (on.is_empty() && off.is_empty()) || !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
            skills_command::print_list(&s.skills.read().unwrap(), &s.skills_off.read().unwrap(), color);
            return;
        }
        println!(
            "{}",
            dim("Pick a skill with ↑/↓ and Enter, then type your request. Tab switches a skill off or on. Type to filter, Esc to leave.")
        );
        // The ones that are off come last, dim.
        let choices: Vec<Choice> = on
            .iter()
            .map(|(name, description)| Choice { name: name.clone(), note: description.clone(), dim: false })
            .chain(off.iter().map(|(name, description)| Choice { name: name.clone(), note: format!("(off) {description}"), dim: true }))
            .collect();
        match picker::pick(&choices, None, false, color) {
            Picked::Item(i) if i < on.len() => {
                let start = skill_start(&on[i].0, &skill_commands(s));
                println!("{}", dim(&format!("{}— type what you want done, or press Enter to run it as it is.", start)));
                s.next_line = Some(start);
                return;
            }
            // Enter on one that is off, or Tab on any: switch it, and show the list again.
            Picked::Item(i) | Picked::Tab(i) => {
                let turn_on = i >= on.len();
                let name = if turn_on { off[i - on.len()].0.clone() } else { on[i].0.clone() };
                set_skill(s, &name, turn_on, color);
            }
            _ => {
                println!("{}", dim("No skill picked. /skills list shows where each one is kept; /skills add URL, remove NAME, off NAME and on NAME change them."));
                return;
            }
        }
    }
}

/// Pure — unit-tested. What the prompt starts with once an engine is
/// picked, ready for the request.
pub fn engine_start(engine: &rak::engines::Engine) -> String {
    format!("Use the {} engine to make a {}: ", engine.title, engine.makes)
}

/// `/engines` with nothing after it: the engines as a list to pick from.
/// Picking one starts the next prompt with it, and the person types only
/// what to make. False when there is no terminal to draw on (the plain
/// list is shown instead).
fn pick_engine(s: &mut Session, color: bool) -> bool {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
        return false;
    }
    let dim = |text: &str| paint(color, Style::Dim, text);
    let home = rak::engines::home();
    let choices: Vec<Choice> = rak::engines::ENGINES
        .iter()
        .map(|e| {
            let state = match home.as_deref().and_then(|h| e.installed(h)) {
                Some(version) => format!("installed, {version}"),
                None => format!("downloaded when first used, {}", e.disk),
            };
            Choice { name: e.name.to_string(), note: format!("{} ({state})", e.what), dim: false }
        })
        .collect();
    println!("{}", dim("Pick an engine with ↑/↓ and Enter, then say what to make. Esc to leave."));
    match picker::pick(&choices, None, false, color) {
        Picked::Item(i) => {
            let start = engine_start(&rak::engines::ENGINES[i]);
            println!("{}", dim(&format!("{start}— type what you want made.")));
            s.next_line = Some(start);
        }
        _ => println!("{}", dim("No engine picked. /engines list shows them; /engines install|update|remove NAME changes them.")),
    }
    true
}

/// Switches a skill off or on and says what that means.
fn set_skill(s: &mut Session, name: &str, turn_on: bool, color: bool) {
    match rak::skills::switch(&s.skills, &s.skills_off, s.skills_off_file.as_deref(), name, turn_on) {
        Ok(name) if turn_on => println!("{}", paint(color, Style::Dim, &format!("{name} is on: the agent can use it again."))),
        Ok(name) => println!(
            "{}",
            paint(
                color,
                Style::Dim,
                &format!("{name} is off: the agent no longer sees or uses it. Its file is kept; /skills on {name} brings it back.")
            )
        ),
        Err(why) => println!("{}", paint(color, Style::Yellow, &why)),
    }
}

fn skill_commands(s: &Session) -> Vec<(menu::Command, String)> {
    let skills: Vec<(String, String)> =
        s.skills.read().unwrap().iter().map(|skill| (skill.name.clone(), skill.description.clone())).collect();
    menu::skill_commands(&skills, commands::KNOWN)
}

/// Pure — unit-tested. The background jobs as /jobs lists them, numbered.
pub fn job_lines(jobs: &[rak::tools::shell::JobInfo], home: &str) -> Vec<String> {
    let mut lines = Vec::new();
    for (i, job) in jobs.iter().enumerate() {
        let state = if job.running { format!("running {} min", job.minutes) } else { "ended".to_string() };
        lines.push(format!("  {}. {state} · pid {} · {}", i + 1, job.pid, one_line(&job.command, 70)));
        lines.push(format!("     log: {}", welcome::short_path(&job.log.to_string_lossy(), home, 90)));
    }
    lines
}

/// Ended background helpers, reported by themselves: their lines, then one
/// request with their answers, which the model reports.
fn deliver_helpers(s: &mut Session) {
    let ended = s.jobs.take_ended();
    if ended.is_empty() {
        return;
    }
    report_ended(s, &ended);
    println!();
    let text = rak::helper_jobs::delivery_text(&ended, &s.jobs.running());
    s.extra = join_extra(s.extra.take(), Some(text));
    let title = rak::helper_jobs::delivery_title(&ended);
    // The phone (with /remote) sees the request like any other.
    let link = super::remote::live(s);
    if let Some(link) = &link {
        link.set_busy(true);
        link.begin(&title, false);
    }
    // No new background helpers from this request: nobody asked for it.
    let paused = super::session::PauseBackground::new(&s.background_paused);
    run_one(s, &title);
    drop(paused);
    if let Some(link) = &link {
        link.set_busy(false);
    }
}

/// Ended helpers' lines, and what they spent added to the chat's totals.
fn report_ended(s: &mut Session, ended: &[(usize, String, rak::helper_jobs::Ended)]) {
    let color = s.ui.borrow().out_color;
    for (n, label, e) in ended {
        println!("{}", paint(color, Style::Dim, &rak::helper_jobs::finished_line(*n, label, e)));
        s.agent.usage.add(e.usage);
        s.helper_calls_total += e.tool_calls;
    }
}

/// Pure — unit-tested. Text rak adds to a request: what was carried over
/// (kept after a failed image read), then what is new.
pub fn join_extra(a: Option<String>, b: Option<String>) -> Option<String> {
    match (a, b) {
        (Some(a), Some(b)) => Some(format!("{a}\n\n{b}")),
        (a, b) => a.or(b),
    }
}

/// Pure — unit-tested. What the prompt hears about background helpers, given
/// what it last saw (`seen` ended waiting, `count` running) and what is so
/// now; returns the new `seen` and `count`. A note once per new ended count,
/// a redraw only when the running count changes.
pub fn news_from(seen: usize, count: usize, waiting: usize, now: usize) -> (super::editor::News, usize, usize) {
    let note = (waiting > seen).then(|| {
        if waiting == 1 {
            "● a background helper finished; its answer goes with your next message, or by itself if you clear the line".to_string()
        } else {
            format!(
                "● {waiting} background helpers ended; their answers go with your next message, or by themselves if you \
                 clear the line"
            )
        }
    });
    (super::editor::News { waiting: waiting > 0, note, redraw: now != count }, waiting, now)
}

/// " · brainstorm with MODEL" for the footer while brainstorm mode is on.
fn brainstorm_label(s: &Session) -> String {
    s.brainstorm.as_ref().and_then(|b| b.mode.borrow().clone()).map(|(_, m)| format!(" · brainstorm with {m}")).unwrap_or_default()
}

/// The note each request carries while brainstorm mode is on.
fn brainstorm_note(s: &Session) -> Option<String> {
    let (_, model) = s.brainstorm.as_ref()?.mode.borrow().clone()?;
    Some(super::brainstorm_tool::mode_note(&model))
}

/// What every request of the person's carries from rak: the helpers' news
/// and the brainstorm note.
pub fn extras(s: &mut Session) -> Option<String> {
    join_extra(helpers_extra(s), brainstorm_note(s))
}

/// Brainstorm mode belongs to a conversation: a new or resumed one starts without it.
fn brainstorm_off_for_new_chat(s: &mut Session) {
    let Some(b) = &s.brainstorm else { return };
    if b.mode.borrow_mut().take().is_some() {
        let color = s.ui.borrow().out_color;
        println!(
            "{}",
            paint(color, Style::Dim, "Brainstorming with another model is off in this conversation (/brainstorm on MODEL turns it on).")
        );
    }
}

/// `/brainstorm`: show the mode; `on [MODEL]` / a model name: on with that
/// partner (else the default one); `off`.
fn brainstorm_command(s: &mut Session, args: &str) {
    let color = s.ui.borrow().out_color;
    let dim = |text: &str| println!("{}", paint(color, Style::Dim, text));
    let Some(b) = s.brainstorm.clone() else {
        dim("This chat has no brainstorm tool (left out with --tools?).");
        return;
    };
    let words = args.trim();
    let (verb, name) = match words.split_once(' ') {
        Some((v, rest)) if v.eq_ignore_ascii_case("on") => ("on", rest.trim()),
        _ if words.eq_ignore_ascii_case("on") => ("on", ""),
        _ if words.eq_ignore_ascii_case("off") => ("off", ""),
        _ if words.is_empty() => ("show", ""),
        _ => ("on", words),
    };
    match verb {
        "show" => match b.mode.borrow().clone() {
            Some((p, m)) => dim(&format!("Brainstorming with another model is on: at real decision points the chat's model talks it through with {m} ({p}) first, then tells you what it said. /brainstorm off stops it.")),
            None => dim("Brainstorming with another model is off: the chat's model asks another model only when you say so (\"brainstorm with opus 5.5 about …\"). /brainstorm on MODEL has it ask that model at every real decision in this conversation."),
        },
        "off" => {
            let was = b.mode.borrow_mut().take();
            dim(if was.is_some() { "Brainstorming with another model is off." } else { "Brainstorming with another model was already off." });
        }
        _ => {
            *b.mode.borrow_mut() = None;
            if !name.is_empty() {
                dim(&format!("Looking for {name} among your models…"));
            }
            match b.partner(name) {
                Ok((p, m)) => {
                    dim(&format!(
                        "Brainstorming with another model is on: at real decision points (a design choice, a plan before building, a fix that failed twice) the chat's model talks it through with {m} ({p}) first, then tells you what it said — once per request, its tokens counted. /brainstorm off stops it."
                    ));
                    if m == s.model {
                        dim("That is the chat's own model: a different vendor usually adds more.");
                    }
                    *b.mode.borrow_mut() = Some((p, m));
                    // It will be used at every decision: send its definition now.
                    s.agent.load_group("brainstorm");
                }
                Err(why) => dim(&why.replace("call brainstorm again with that exact name", "type /brainstorm on with that exact name").replace(
                    "No brainstorm partner is set (/brainstorm on MODEL, or RAK_BRAINSTORM_MODEL in /settings). Ask the user which model to brainstorm with",
                    "Name the partner: /brainstorm on MODEL (or set RAK_BRAINSTORM_MODEL in /settings)",
                ).replace("Ask the user which one, then", "Pick one, then").replace(" Tell the user, and don't brainstorm with another model instead.", "")),
            }
        }
    }
}

/// What a request the person sends carries: answers that ended meanwhile, or
/// the note that helpers still run.
fn helpers_extra(s: &mut Session) -> Option<String> {
    let ended = s.jobs.take_ended();
    let running = s.jobs.running();
    if ended.is_empty() {
        return (!running.is_empty()).then(|| rak::helper_jobs::running_note(&running));
    }
    report_ended(s, &ended);
    Some(format!("(Also, from rak, not typed by the person:)\n{}", rak::helper_jobs::delivery_text(&ended, &running)))
}

/// Pure — unit-tested. After /clear, /new or /resume: background helpers
/// belong to this terminal, not to a conversation, so their answers still
/// come here. `running` and `waiting` (ended, not yet reported) helpers.
pub fn helpers_after_switch(running: usize, waiting: usize) -> Option<String> {
    if running > 0 {
        Some(if running == 1 {
            "1 helper still working; its answer will arrive in this chat. /helpers stop all stops it.".to_string()
        } else {
            format!("{running} helpers still working; their answers will arrive in this chat. /helpers stop all stops them.")
        })
    } else if waiting > 0 {
        Some("Answers from background helpers will arrive in this chat.".to_string())
    } else {
        None
    }
}

/// The line `helpers_after_switch` gives, dim, if any.
fn note_helpers_after_switch(s: &Session) {
    if let Some(line) = helpers_after_switch(s.jobs.running_count(), s.jobs.ended_waiting()) {
        println!("{}", paint(s.ui.borrow().out_color, Style::Dim, &line));
    }
}

/// Pure — unit-tested. /helpers: each background helper and where it is.
pub fn helper_lines(views: &[rak::helper_jobs::JobView]) -> Vec<String> {
    if views.is_empty() {
        return vec!["No background helpers in this chat.".to_string()];
    }
    let mut lines: Vec<String> = views
        .iter()
        .map(|v| {
            let state = match v.ended {
                None => {
                    let calls = if v.tool_calls == 1 { "1 tool call".to_string() } else { format!("{} tool calls", v.tool_calls) };
                    let step = if v.last_step.is_empty() { String::new() } else { format!(" · {}", v.last_step) };
                    format!("running {}m {}s · {calls}{step}", v.seconds / 60, v.seconds % 60)
                }
                Some(word) => format!("{word}, {}", if v.delivered { "reported" } else { "not yet reported" }),
            };
            format!("{}  {}  {state}", v.number, v.label)
        })
        .collect();
    lines.push("/helpers stop N · /helpers stop all".to_string());
    lines
}

/// /helpers, /helpers stop N, /helpers stop all.
fn helpers_command(s: &mut Session, args: &str) {
    let words: Vec<&str> = args.split_whitespace().collect();
    match words.as_slice() {
        [] => {
            for line in helper_lines(&s.jobs.snapshot()) {
                println!("{line}");
            }
        }
        ["stop", "all"] if s.jobs.running_count() == 0 => println!("No background helpers are running."),
        ["stop", "all"] => {
            s.jobs.stop_all();
            println!("Stopping them; each one's report says it was stopped.");
        }
        ["stop", n] => match n.parse::<usize>() {
            Ok(n) if s.jobs.stop(n) => println!("Stopping helper {n}; its report says it was stopped."),
            _ => println!("No running helper {n}: /helpers lists them with their numbers."),
        },
        _ => println!("Usage: /helpers, /helpers stop N, /helpers stop all"),
    }
}

/// Quitting with background helpers working: they end with rak, so ask once.
/// Off a terminal, or when the answer can't be read (input closed), quit.
fn may_quit(s: &Session) -> bool {
    let count = s.jobs.running_count();
    if count == 0 || !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        s.jobs.stop_all();
        return true;
    }
    let what = if count == 1 { "1 helper is".to_string() } else { format!("{count} helpers are") };
    print!("{what} still working; quitting stops {}. Quit? [y/N] ", if count == 1 { "it" } else { "them" });
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let mut answer = String::new();
    let closed = !matches!(std::io::stdin().read_line(&mut answer), Ok(n) if n > 0);
    let quit = closed || matches!(answer.trim().to_lowercase().as_str(), "y" | "yes");
    if quit {
        s.jobs.stop_all();
    }
    quit
}

/// /jobs: the servers rak started in the background; /jobs stop N or all.
fn jobs_command(s: &mut Session, args: &str) {
    let color = s.ui.borrow().out_color;
    let jobs = s.ctx.jobs.list();
    let mut words = args.split_whitespace();
    match (words.next(), words.next()) {
        (None, _) => {
            if jobs.is_empty() {
                println!("No background jobs in this chat. Servers the agent starts with run_shell's background mode show here.");
                return;
            }
            for line in job_lines(&jobs, &home()) {
                println!("{line}");
            }
            println!(
                "{}",
                paint(color, Style::Dim, "/jobs stop N stops one (and what it started); /jobs stop all stops every running one.")
            );
        }
        (Some("stop"), Some(which)) => {
            let chosen: Vec<&rak::tools::shell::JobInfo> = if which == "all" {
                jobs.iter().filter(|j| j.running).collect()
            } else {
                match which.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).and_then(|i| jobs.get(i)) {
                    Some(job) => vec![job],
                    None => {
                        println!("No job {which}: /jobs lists them with their numbers.");
                        return;
                    }
                }
            };
            if chosen.is_empty() {
                println!("No background job is running.");
            }
            for job in chosen {
                match s.ctx.jobs.stop(job.pid) {
                    Ok(()) => println!("Stopped pid {} ({}).", job.pid, one_line(&job.command, 60)),
                    Err(why) => println!("{}", paint(color, Style::Yellow, &format!("Couldn't stop pid {}: {why}", job.pid))),
                }
            }
        }
        _ => println!("Usage: /jobs, /jobs stop N, /jobs stop all"),
    }
}

/// When a chat ends with servers it started still running: asks whether to
/// stop them. Left running, they keep going after rak quits.
fn offer_to_stop_jobs(s: &Session) {
    let running = s.ctx.jobs.running();
    if running.is_empty() || !std::io::IsTerminal::is_terminal(&std::io::stdin()) {
        return;
    }
    let color = s.ui.borrow().out_color;
    let count = running.len();
    println!("{} still running:", if count == 1 { "1 background job is".to_string() } else { format!("{count} background jobs are") });
    for line in job_lines(&running, &home()) {
        println!("{line}");
    }
    print!("Stop {}? [y/N] ", if count == 1 { "it" } else { "them" });
    let _ = std::io::Write::flush(&mut std::io::stdout());
    let mut answer = String::new();
    let _ = std::io::stdin().read_line(&mut answer);
    if matches!(answer.trim().to_lowercase().as_str(), "y" | "yes") {
        for job in &running {
            let _ = s.ctx.jobs.stop(job.pid);
        }
        println!("Stopped.");
    } else {
        println!("{}", paint(color, Style::Dim, "Left running: they keep going after rak quits."));
    }
}

/// Lists the server's models, numbered. None when the server wouldn't say.
pub fn list_models(provider: &dyn Model, current: Option<&str>, color: bool) -> Option<Vec<String>> {
    match provider.list_models() {
        Ok(mut models) => {
            // Only models that can chat.
            models.retain(|m| !m.to_lowercase().contains("embed"));
            if models.len() > 60 {
                println!(
                    "{}",
                    paint(color, Style::Dim, &format!("({} models — showing the first 60; type any name to use it)", models.len()))
                );
                models.truncate(60);
            }
            for (i, model) in models.iter().enumerate() {
                let marker = if current == Some(model.as_str()) { paint(color, Style::Green, " ← current") } else { String::new() };
                println!("  {:>3}. {model}{marker}", i + 1);
            }
            Some(models)
        }
        Err(why) => {
            println!("{}", paint(color, Style::Yellow, &format!("Couldn't list the models: {why}")));
            None
        }
    }
}

/// Lets the person pick one of the provider's models with the arrow keys, or
/// type a name it doesn't list. None when they cancel (Esc) or the provider
/// can't list its models.
pub fn pick_model(provider: &dyn Model, current: Option<&str>, color: bool) -> Option<String> {
    let models = match provider.list_models() {
        Ok(models) => models,
        Err(why) => {
            println!("{}", paint(color, Style::Yellow, &format!("Couldn't list the models: {why}")));
            println!("{}", paint(color, Style::Dim, "You can still switch by name: /model NAME"));
            return None;
        }
    };
    if models.iter().all(|m| m.to_lowercase().contains("embed")) {
        println!("{}", paint(color, Style::Dim, "The provider lists no models. Switch by name: /model NAME"));
        return None;
    }
    pick_from(models, current, color)
}

/// The picker over a provider's models (those that can chat), a name not
/// listed typed in allowed. None when cancelled.
pub fn pick_from(mut models: Vec<String>, current: Option<&str>, color: bool) -> Option<String> {
    models.retain(|m| !m.to_lowercase().contains("embed"));
    let choices: Vec<Choice> = models.iter().map(|m| Choice { name: m.clone(), note: String::new(), dim: false }).collect();
    let start = current.and_then(|c| models.iter().position(|m| m == c));
    match picker::pick(&choices, start, true, color) {
        Picked::Item(i) => Some(models[i].clone()),
        Picked::Typed(name) => Some(name),
        Picked::Cancelled | Picked::Tab(_) => None,
    }
}

/// After the chosen provider fell back for a model it doesn't have: asks
/// whether to pick one of its models now, and on a yes goes back to it with
/// the one picked.
pub fn offer_models(s: &mut Session, o: Options, chosen: Backend) {
    use std::io::{BufRead, Write};
    let color = s.ui.borrow().out_color;
    let name = chosen.provider.clone().unwrap_or_else(|| provider_label(&chosen));
    // Typed keys show, and Esc doesn't stop anything while this is asked.
    let paused = super::esc::pause();
    super::term::discard_typed_ahead();
    print!("{}", paint(color, Style::Yellow, &format!("Pick another {name} model now? [y/n] › ")));
    let _ = std::io::stdout().flush();
    let mut typed = String::new();
    let _ = std::io::stdin().lock().read_line(&mut typed);
    drop(paused);
    if !super::chain::is_yes(&typed) {
        println!("{}", paint(color, Style::Dim, "Later: /provider goes back to it, and /model then lists its models."));
        return;
    }
    let lister = make_provider(&o, &chosen, "", &s.stop);
    let Some(model) = pick_model(lister.as_ref(), None, color) else { return };
    match backend(&o, Some(&model)) {
        Ok(picked) => use_backend(s, o, picked, &model, true),
        Err(why) => println!("{}", paint(color, Style::Yellow, &format!("Can't switch: {why}"))),
    }
}

pub fn switch_model(s: &mut Session, model: &str) {
    let color = s.ui.borrow().out_color;
    // A claude-* model may move the chat to Anthropic's API, and back.
    let backend = match backend(&s.o, Some(model)) {
        Ok(backend) => backend,
        Err(why) => {
            println!("{}", paint(color, Style::Yellow, &format!("Can't switch: {why}")));
            return;
        }
    };
    let moved = backend.base_url != s.backend.base_url;
    let o = s.o.clone();
    use_backend(s, o, backend, model, moved);
}

/// Lets the person pick a provider with the arrow keys; each row says whether
/// its key is set. None when they cancel (Esc).
fn pick_provider(s: &Session, color: bool) -> Option<String> {
    let all = rak::providers::all();
    let choices: Vec<Choice> = all
        .iter()
        .map(|p| {
            let (state, usable) = match &p.key {
                None if p.chatgpt => match rak::chatgpt::auth::status() {
                    Some(who) => (format!("signed in as {who}"), true),
                    None => ("not signed in".to_string(), false),
                },
                None => ("no key needed".to_string(), true),
                Some(name) if key(name).is_some() => (format!("{name} set"), true),
                Some(name) => (format!("{name} not set"), false),
            };
            Choice { name: p.name.clone(), note: format!("{}{}", pad(&p.label, 42), state), dim: !usable }
        })
        .collect();
    let current = all.iter().position(|p| s.backend.provider.as_deref() == Some(p.name.as_str()));
    match picker::pick(&choices, current, false, color) {
        Picked::Item(i) => Some(all[i].name.clone()),
        _ => None,
    }
}

/// Moves the chat to another provider: its own address and key, and the model
/// last picked there (or RAK_MODEL for the default provider, or one picked now).
pub fn switch_provider(s: &mut Session, name: &str) {
    let color = s.ui.borrow().out_color;
    let warn = |text: &str| println!("{}", paint(color, Style::Yellow, text));
    let Some(provider) = rak::providers::find(name) else {
        warn(&format!("No provider named `{name}`. They are: {}", rak::providers::names()));
        return;
    };
    let mut o: Options = s.o.clone();
    // The default provider keeps the address and model the key file gives it.
    let is_default = key("RAK_PROVIDER").is_some_and(|d| d.eq_ignore_ascii_case(&provider.name));
    o.provider = Some(provider.name.clone());
    o.provider_flag = !is_default;
    o.base_url = if is_default { key("RAK_BASE_URL") } else { None };
    o.base_url_flag = false;
    o.api_key_env = None;
    // No key for it yet: asked for now (not shown), saved, and used at once.
    let mut just_given = false;
    if let Some(name) = provider.key.as_ref().filter(|name| key(name).is_none()) {
        println!("{} needs {name}, which is not set.", provider.label);
        let Ok(target) = super::add_key::target(&provider.name) else { return };
        match super::add_key::add(&target, None, color) {
            Some(value) => {
                give_key(name, &value);
                just_given = true;
                s.log.write(json!({ "event": "key", "name": name }));
            }
            None => return println!("Staying with {} at {}.", s.model, provider_label(&s.backend)),
        }
    }
    // A ChatGPT plan with nobody signed in: the sign-in happens now.
    if provider.chatgpt && rak::chatgpt::auth::status().is_none() {
        println!("{} needs you to sign in.", provider.label);
        match super::login::sign_in(color, false) {
            Ok(account) => println!("{}", super::login::welcome(&account)),
            Err(why) => {
                warn(&why);
                return println!("Staying with {} at {}.", s.model, provider_label(&s.backend));
            }
        }
    }
    let backend_now = match backend(&o, None) {
        Ok(b) => b,
        Err(why) => return warn(&format!("Can't switch: {why}")),
    };
    let remembered = last_model(&backend_now.memory_key()).or_else(|| if is_default { super::settings::default_model().0 } else { None });
    let model = match remembered {
        Some(model) => model,
        None => {
            println!("No model picked yet for {}. These are its models:", provider.label);
            match pick_model(make_provider(&o, &backend_now, "", &s.stop).as_ref(), None, color) {
                Some(model) => model,
                None => {
                    println!("Staying with {} at {}.", s.model, provider_label(&s.backend));
                    if just_given {
                        let hint =
                            format!("The key is saved. If {} did not accept it, /keys {} replaces it.", provider.label, provider.name);
                        println!("{}", paint(color, Style::Dim, &hint));
                    }
                    return;
                }
            }
        }
    };
    use_backend(s, o, backend_now, &model, true);
}

/// From here on the chat uses this model at this backend; remembered as the
/// pick for that provider.
fn use_backend(s: &mut Session, o: Options, backend: Backend, model: &str, say_where: bool) {
    let color = s.ui.borrow().out_color;
    let via = if say_where { format!(" at {}", provider_label(&backend)) } else { String::new() };
    put_backend(s, o, backend, model);
    remember_model(&s.backend.memory_key(), model);
    // And for the next chat in this folder.
    super::settings::save_pick(&s.backend.memory_key(), model);
    println!("Now using {}{via}.", paint(color, Style::Bold, model));
    if let Some((_, helper, _)) = &s.helper_fixed {
        println!("{}", paint(color, Style::Dim, &format!("Helpers stay on {helper} (the helper model).")));
    }
}

/// The session's model from here on, without saying so or keeping it as a
/// pick (a workflow's step changes model this way).
pub fn put_backend(s: &mut Session, o: Options, backend: Backend, model: &str) {
    let provider = make_provider(&o, &backend, model, &s.stop);
    (s.window, s.window_source) = window_for(&o, provider.as_ref());
    // A model that sees takes images itself; one that can't, through the vision model.
    s.main_sees = provider.sees_images();
    s.agent.sees_images = s.main_sees;
    if let Some(Ok(mut vision)) = s.vision.as_ref().map(|v| v.lock()) {
        vision.active = s.main_sees != Some(true);
    }
    s.agent.set_context_window(s.window);
    s.agent.set_model(provider);
    s.o = o;
    s.backend = backend;
    s.model = model.to_string();
    sync_helper_model(s);
    s.log.write(json!({ "event": "model", "model": model, "provider": s.backend.provider.as_deref().unwrap_or("custom") }));
}

/// /add-dir [PATH]: lets the file tools reach another folder, for this chat.
/// Typed by the person, never by the model; the folder is shown as it
/// resolves, so a link or a `..` cannot hide where it leads.
fn add_dir(s: &mut Session, args: &str) {
    let color = s.ui.borrow().out_color;
    let dim = |text: &str| paint(color, Style::Dim, text);
    let short = |path: &std::path::Path| welcome::short_path(&path.to_string_lossy(), &home(), 70);
    if args.is_empty() {
        let extra = s.ctx.extra_folders();
        println!("The agent's file tools reach:");
        println!("  {}  {}", short(&s.ctx.cwd), dim("the project"));
        for folder in &extra {
            println!("  {}  {}", short(folder), dim("added for this chat"));
        }
        if s.ctx.any_path {
            println!("  {}", dim("and any other path: rak was started with --any-path"));
        } else if extra.is_empty() {
            println!("{}", dim("Add a folder with /add-dir PATH. It lasts for this chat only."));
        }
        return;
    }
    match s.ctx.add_folder(args, &super::session::protected_folders()) {
        Ok(folder) => {
            s.log.write(json!({ "event": "add_dir", "folder": folder.to_string_lossy() }));
            println!("{}", paint(color, Style::Green, &format!("✓ Added {} for this chat.", short(&folder))));
            let asks = if s.auto.get() {
                "Auto-approve is on, so edits there run without asking."
            } else {
                "Edits there ask first, as in the project."
            };
            println!("{}", dim(&format!("The agent can now read and write there. {asks}")));
        }
        Err(why) => println!("{}", paint(color, Style::Yellow, &format!("Not added: {why}."))),
    }
}

/// /key [NAME]: gives (or replaces) a key from inside the chat. The chat's
/// own provider picks the new key up at once.
fn key_command(s: &mut Session, args: &str) {
    let color = s.ui.borrow().out_color;
    let target = if args.is_empty() {
        match super::add_key::pick(&key_source, color) {
            Some(target) => target,
            None => return println!("{}", paint(color, Style::Dim, "Nothing changed.")),
        }
    } else {
        match super::add_key::target(args) {
            Ok(target) => target,
            Err(why) => return println!("{}", paint(color, Style::Yellow, &why)),
        }
    };
    let Some(value) = super::add_key::add(&target, key_source(&target.key), color) else { return };
    give_key(&target.key, &value);
    s.log.write(json!({ "event": "key", "name": target.key }));
    if target.key == "TAVILY_API_KEY" {
        return println!("{}", paint(color, Style::Dim, "web_search is there the next time rak starts."));
    }
    // The chat's own provider: its requests carry the new key from now on.
    let mine = s.backend.provider.as_deref().and_then(rak::providers::find).is_some_and(|p| p.key.as_deref() == Some(target.key.as_str()));
    if mine {
        match backend(&s.o, Some(&s.model)) {
            Ok(now) => {
                s.agent.set_model(make_provider(&s.o, &now, &s.model, &s.stop));
                s.backend = now;
                sync_helper_model(s);
                println!("{}", paint(color, Style::Dim, "This chat uses it from now on."));
            }
            Err(why) => println!("{}", paint(color, Style::Yellow, &why)),
        }
    } else {
        println!("{}", paint(color, Style::Dim, "Switch to it with /provider."));
    }
}

/// Pure — unit-tested. How an effort reads in the chat.
fn effort_label(effort: Option<&str>) -> String {
    match effort {
        Some(level) => level.to_string(),
        None => "default (the model's own)".to_string(),
    }
}

/// The effort this chat's requests carry now: none for a model that refused
/// the chat's default.
pub fn effort_now(s: &Session) -> Option<String> {
    super::session::effort_for(&s.o, &s.backend, &s.model)
}

/// The effort picker: the model's own default first, then the levels.
/// Some(None) is "default"; None when the person cancels (Esc).
fn pick_effort(current: Option<&str>, color: bool) -> Option<Option<String>> {
    let mut levels: Vec<Option<&str>> = vec![None];
    levels.extend(super::args::EFFORTS.iter().map(|l| Some(*l)));
    let note = |level: Option<&str>| match level {
        None => "send none: the model decides",
        Some("low") => "quicker answers, fewer reasoning tokens",
        Some("medium") => "between the two; a chat starts here",
        Some("high") => "more thinking on hard tasks",
        Some("xhigh") | Some("max") => "not every model takes it",
        _ => "",
    };
    let choices: Vec<Choice> =
        levels.iter().map(|l| Choice { name: l.unwrap_or("default").to_string(), note: note(*l).to_string(), dim: false }).collect();
    let start = levels.iter().position(|l| *l == current);
    match picker::pick(&choices, start, false, color) {
        Picked::Item(i) => Some(levels[i].map(str::to_string)),
        _ => None,
    }
}

/// Sends the chat's next requests (and its helpers') with this effort, and
/// keeps it for the next chat in this folder.
fn set_effort(s: &mut Session, effort: Option<String>) {
    let color = s.ui.borrow().out_color;
    s.o.effort = effort.clone();
    // Chosen now, so sent as chosen: no longer the chat's own default.
    (s.o.effort_auto, s.o.effort_none) = (false, effort.is_none());
    *s.helper_effort.borrow_mut() = (effort.clone(), false);
    s.agent.set_model(make_provider(&s.o, &s.backend, &s.model, &s.stop));
    s.log.write(json!({ "event": "effort", "effort": effort }));
    super::settings::save_pick_effort(effort.as_deref());
    let kept = if super::settings::keeps_picks() {
        "Chats in this folder start with it; /settings sets it for every folder."
    } else {
        "To keep one for every chat: /settings."
    };
    println!("Effort: {}. {}", paint(color, Style::Bold, &effort_label(effort.as_deref())), paint(color, Style::Dim, kept));
}

/// /settings: the list of settings; what changed is used by this chat at once
/// where it can be.
fn settings_command(s: &mut Session) {
    let color = s.ui.borrow().out_color;
    for name in super::settings_command::menu(color) {
        match name {
            "RAK_SUGGEST" => s.o.no_suggest = super::settings_command::is_off(key("RAK_SUGGEST").as_deref()),
            "RAK_VISION_MODEL" => s.o.vision_model = key("RAK_VISION_MODEL"),
            "RAK_VISION_PROVIDER" => s.o.vision_provider = key("RAK_VISION_PROVIDER"),
            "RAK_HELPER_MODEL" | "RAK_HELPER_PROVIDER" => {
                s.o.helper_model = key("RAK_HELPER_MODEL").filter(|m| !m.trim().is_empty());
                s.o.helper_provider = key("RAK_HELPER_PROVIDER").filter(|p| !p.trim().is_empty());
                s.helper_fixed = match make_helper_backend(&s.o, &s.stop) {
                    Ok(fixed) => fixed,
                    Err(why) => {
                        println!(
                            "{}",
                            paint(color, Style::Yellow, &format!("The helper model can't be used: {why}; helpers use the chat's model."))
                        );
                        None
                    }
                };
                sync_helper_model(s);
            }
            _ => {}
        }
    }
}

/// Runs a slash command. False means leave the chat.
/// /undo: puts back the files the last request changed.
fn undo(s: &mut Session) {
    let color = s.ui.borrow().out_color;
    let dim = |text: &str| paint(color, Style::Dim, text);
    let report = s.ctx.undo.lock().unwrap().undo();
    let Some(r) = report else {
        println!("{}", dim("Nothing to undo: no request has changed a file in this chat."));
        return;
    };
    let cwd = s.cwd.clone();
    let shown = |p: &std::path::PathBuf| p.strip_prefix(&cwd).unwrap_or(p).display().to_string();
    let list = |paths: &[std::path::PathBuf]| paths.iter().map(shown).collect::<Vec<_>>().join(", ");
    println!("Undid \"{}\":", r.label);
    if !r.restored.is_empty() {
        println!("  put back: {}", list(&r.restored));
    }
    if !r.removed.is_empty() {
        println!("  removed (the request made them): {}", list(&r.removed));
    }
    if !r.skipped.is_empty() {
        println!("{}", paint(color, Style::Yellow, &format!("  left alone, changed since: {}", list(&r.skipped))));
    }
    for (path, why) in &r.failed {
        println!("{}", paint(color, Style::Yellow, &format!("  not undone: {} ({why})", shown(path))));
    }
    if r.restored.is_empty() && r.removed.is_empty() && r.skipped.is_empty() && r.failed.is_empty() {
        println!("  {}", dim("no files were changed by rak's file tools"));
    }
    if r.commands > 0 {
        let git = if cwd.join(".git").exists() { " git status shows what changed." } else { "" };
        let s_ = if r.commands == 1 { "" } else { "s" };
        println!("{}", dim(&format!("  It also ran {} command{s_}: what they changed stays.{git}", r.commands)));
    }
    let mut note = format!("(The person ran /undo on the request \"{}\".", r.label);
    if !r.restored.is_empty() {
        note += &format!(" These files are back as they were before it: {}.", list(&r.restored));
    }
    if !r.removed.is_empty() {
        note += &format!(" These files it made were removed: {}.", list(&r.removed));
    }
    if !r.skipped.is_empty() {
        note += &format!(" Left as they are now: {}.", list(&r.skipped));
    }
    note += " Read files again before changing them.)";
    // Two /undo in a row: the model hears of both.
    s.undo_note = Some(match s.undo_note.take() {
        Some(earlier) => format!("{earlier}\n{note}"),
        None => note,
    });
}

pub fn run_command(s: &mut Session, line: &str) -> bool {
    let color = s.ui.borrow().out_color;
    let dim = |text: &str| paint(color, Style::Dim, text);
    let (name, args) = line[1..].split_once(' ').unwrap_or((&line[1..], ""));
    let args = args.trim();
    match name.to_lowercase().as_str() {
        "init" if s.o.read_only => {
            println!("{}", dim("Read-only mode: /init writes rak/project.md and rak/roadmap.md, so it can't run here."))
        }
        "init" => {
            let snapshot = rak::notes::read(&s.cwd);
            let doing = if snapshot.exists() { "Bringing the notes in rak/ up to date" } else { "Setting up the notes in rak/" };
            println!("{}", dim(&format!("{doing}: rak/project.md and rak/roadmap.md.")));
            run_one(s, &rak::notes::init_request(&snapshot));
            if rak::notes::read(&s.cwd).exists() && !s.has_notes {
                s.has_notes = true;
                println!("{}", dim("Every session here now starts with these notes, and the journal is kept after each change."));
            }
        }
        "me" => super::me::command(s, args),
        "undo" => undo(s),
        "mic" => super::mic::command(s),
        "engines" if args.is_empty() && pick_engine(s, color) => {}
        "engines" => {
            // Ctrl-C or Esc stops a download, as it stops a request.
            s.ctx.stop.clear();
            super::signals::set_running(true);
            super::engines_command::command(args, s.ui.borrow().out_color, &s.ctx.stop);
            super::signals::set_running(false);
            s.ctx.stop.clear();
        }
        "help" | "?" => {
            let columns = super::term::size().0.saturating_sub(20).max(30);
            let wide = super::term::size().0.saturating_sub(3).max(30);
            for (usage, about) in commands::HELP {
                println!("  {} {about}", paint(color, Style::Cyan, &pad(usage, 16)));
                if let Some(more) = commands::more(usage.split(' ').next().unwrap_or(usage)) {
                    for line in menu::wrapped(more, columns, 9) {
                        println!("  {} {}", pad("", 16), dim(&line));
                    }
                }
            }
            let skills = skill_commands(s);
            if !skills.is_empty() {
                let names: Vec<&str> = skills.iter().map(|(command, _)| command.name.as_str()).collect();
                println!("\n  {} run a skill by its name:", paint(color, Style::Cyan, &pad("/SKILL [request]", 16)));
                // Broken between names, not inside one.
                for line in menu::wrapped(&names.join("   "), wide, 9) {
                    println!("  {}", dim(&line));
                }
            }
            println!();
            for text in [
                "Esc (or Ctrl-C) stops a running request · ↑/↓ history · Ctrl-R searches it · / opens the command menu",
                "Multi-line: end a line with \\ to continue it, or paste · Ctrl+V (or Alt+V) pastes an image",
            ] {
                for line in menu::wrapped(text, wide, 9) {
                    println!("  {}", dim(&line));
                }
            }
        }
        "model" | "m" if !args.is_empty() => switch_model(s, args),
        "provider" if !args.is_empty() => switch_provider(s, args),
        "key" | "keys" => key_command(s, args),
        "settings" => settings_command(s),
        "add-dir" => add_dir(s, args),
        "effort" if !args.is_empty() => match args.to_lowercase().as_str() {
            "default" | "off" | "none" => set_effort(s, None),
            typed => match super::args::effort_level(typed) {
                Some(level) => set_effort(s, Some(level)),
                None => println!("{}", dim("The levels are low, medium, high, xhigh and max, or default for the model's own.")),
            },
        },
        "effort" => {
            let now = effort_now(s);
            let why = match (&now, s.o.effort_auto) {
                (Some(_), true) => " (a chat starts there when none is set)",
                (None, true) => " (this model refused an effort)",
                _ => "",
            };
            println!("Effort: {}{}", paint(color, Style::Bold, &effort_label(now.as_deref())), dim(why));
            match pick_effort(now.as_deref(), color) {
                Some(level) if level == now && !s.o.effort_auto => println!("{}", dim("Kept it.")),
                Some(level) => set_effort(s, level),
                None => println!("{}", dim("Kept it.")),
            }
        }
        "provider" => {
            println!("Provider: {}", paint(color, Style::Bold, &provider_label(&s.backend)));
            match pick_provider(s, color) {
                Some(name) if Some(name.as_str()) == s.backend.provider.as_deref() => println!("{}", dim("Kept it.")),
                Some(name) => switch_provider(s, &name),
                None => println!("{}", dim("Kept it.")),
            }
        }
        "model" | "m" => {
            println!("Model: {} at {}", paint(color, Style::Bold, &s.model), provider_label(&s.backend));
            let provider = make_provider(&s.o, &s.backend, &s.model, &s.stop);
            match pick_model(provider.as_ref(), Some(&s.model), color) {
                Some(model) if model == s.model => println!("{}", dim("Kept it.")),
                Some(model) => switch_model(s, &model),
                None => println!("{}", dim("Kept it.")),
            }
        }
        "models" => {
            let provider = make_provider(&s.o, &s.backend, &s.model, &s.stop);
            if list_models(provider.as_ref(), Some(&s.model), color).is_none() {
                println!("{}", dim("You can still switch by name: /model <name>"));
            }
        }
        "tools" if args.starts_with("remove ") || args.starts_with("rm ") => {
            let name = args.split_once(' ').map(|(_, name)| name.trim()).unwrap_or("");
            match super::session::remove_own_tool(s, name) {
                Ok(file) => println!("{}", dim(&format!("Removed your tool {name} ({}).", file.display()))),
                Err(why) => println!("{}", paint(color, Style::Yellow, &why)),
            }
        }
        "tools" => {
            super::session::finish_mcp(s);
            let mut tools: Vec<_> = s.agent.tools().iter().collect();
            tools.sort_by_key(|t| t.name());
            for tool in tools {
                let gate = if tool.needs_approval() && !s.auto.get() { paint(color, Style::Yellow, " (asks)") } else { String::new() };
                let first = tool.description().split('.').next().unwrap_or("");
                println!("  {}{gate}  {}", paint(color, Style::Cyan, tool.name()), dim(&one_line(first, 80)));
            }
            let loaded = s.agent.loaded_groups().to_vec();
            for group in s.agent.groups() {
                let state = if loaded.contains(&group.id) { "loaded" } else { "loads when needed" };
                println!("  {}  {}", paint(color, Style::Cyan, &group.id), dim(&format!("{} ({state})", group.tools.join(", "))));
            }
            if s.o.read_only {
                println!("{}", dim("  read-only mode: no edit or shell tools"));
            }
            let folders: Vec<std::path::PathBuf> = std::iter::once(s.tool_folders.0.clone()).chain(s.tool_folders.1.clone()).collect();
            let yours: Vec<String> = rak::tools::user::load(&folders)
                .0
                .into_iter()
                .map(|t| t.name)
                .filter(|name| s.agent.tool_names().contains(&name.as_str()))
                .collect();
            if yours.is_empty() {
                println!("{}", dim("  Want one of your own? Ask for it in plain words, or type /make-tool."));
            } else {
                println!(
                    "{}",
                    dim(&format!("  Your own: {}. /tools remove NAME deletes one; /make-tool makes another.", yours.join(", ")))
                );
            }
        }
        "mcp" if args == "add" || args.starts_with("add ") => {
            super::session::add_mcp_in_chat(s, args.strip_prefix("add").unwrap_or(""), color);
        }
        "mcp" if args == "login" || args.starts_with("login ") => {
            super::session::login_mcp_in_chat(s, args.strip_prefix("login").unwrap_or(""), color);
        }
        "mcp" => {
            super::session::finish_mcp(s);
            super::session::join_signed_in(s);
            if s.mcp_servers.is_empty() && s.mcp_problems.is_empty() {
                println!("{}", dim("No MCP servers. Add one here:"));
                println!("{}", dim("  /mcp add            paste the JSON from the server's page, or its address"));
                println!("{}", dim("  /mcp add https://github.com/ChromeDevTools/chrome-devtools-mcp"));
                println!("{}", dim(&format!("  /mcp add canva       by name: {}", rak::mcp::known::names().join(", "))));
            }
            for (server, count) in &s.mcp_servers {
                println!(
                    "  {}  {}",
                    paint(color, Style::Bold, server),
                    dim(&format!("{count} tool{}", if *count == 1 { "" } else { "s" }))
                );
                for tool in s.agent.tools().iter().filter(|t| s.server_of.borrow().get(t.name()) == Some(server)) {
                    let gate = if tool.needs_approval() && !s.auto.get() { paint(color, Style::Yellow, " (asks)") } else { String::new() };
                    println!("    {}{gate}  {}", paint(color, Style::Cyan, tool.name()), dim(&cut(&one_line(tool.description(), 200), 70)));
                }
            }
            for problem in &s.mcp_problems {
                println!("  {}", paint(color, Style::Yellow, problem));
            }
        }
        "skills" => match args.split_once(' ').unwrap_or((args, "")) {
            ("add", source) if !source.trim().is_empty() => {
                if s.o.no_skills {
                    println!("{}", dim("Skills are off for this run (--no-skills)."));
                } else {
                    match skills_command::add_all(source.trim(), &s.skill_folder, false, color) {
                        Ok(saved) => {
                            for skill in saved {
                                println!("{}", dim(&format!("The agent can load \"{}\" now.", skill.name)));
                                rak::skills::save::share(&s.skills, skill);
                            }
                        }
                        Err(why) => println!("{}", paint(color, Style::Yellow, &why)),
                    }
                }
            }
            ("add", _) => println!("{}", dim("usage: /skills add URL-or-FILE")),
            ("remove" | "rm", name) if !name.trim().is_empty() => {
                let all = s.skills.read().unwrap().clone();
                match skills_command::remove_in_chat(name.trim(), &all) {
                    Ok(true) => rak::skills::save::unshare(&s.skills, name.trim(), std::env::consts::OS),
                    Ok(false) => {}
                    Err(why) => println!("{}", paint(color, Style::Yellow, &why)),
                }
            }
            ("remove" | "rm", _) => println!("{}", dim("usage: /skills remove NAME")),
            ("list" | "ls", _) => skills_command::print_list(&s.skills.read().unwrap(), &s.skills_off.read().unwrap(), color),
            ("off" | "disable", name) if !name.trim().is_empty() => set_skill(s, name.trim(), false, color),
            ("on" | "enable", name) if !name.trim().is_empty() => set_skill(s, name.trim(), true, color),
            ("off" | "disable" | "on" | "enable", _) => println!("{}", dim("usage: /skills off NAME, /skills on NAME")),
            _ => pick_skill(s, color),
        },
        "notes" => {
            let snapshot = rak::notes::read(&s.cwd);
            if let Some(rules) = snapshot.instructions_text() {
                println!("{}", rules.trim());
            }
            if let Some(project) = &snapshot.project {
                println!("\n### rak/project.md\n{}", project.trim());
            }
            if let Some(roadmap) = &snapshot.roadmap {
                println!("\n### rak/roadmap.md (without Done)\n{}", rak::notes::working_sections(roadmap, 5_000));
            }
            if let Some(journal) = &snapshot.journal {
                let lines: Vec<&str> = journal.lines().filter(|l| l.starts_with("- ")).collect();
                println!("\n### rak/journal.md (latest)\n{}", lines[lines.len().saturating_sub(5)..].join("\n"));
            }
            if snapshot.instructions.is_empty() && !snapshot.exists() {
                println!(
                    "{}",
                    dim("No project rules or notes here. Rules: rak/rules.md, AGENTS.md or CLAUDE.md. Notes: ask rak to set up rak/project.md and rak/roadmap.md.")
                );
            }
        }
        // Asking is off when auto-approve is on or the person answered A: either way /yes turns it back on,
        // and forgets the "always" answers with it.
        "yes" | "auto" if super::remote::live(s).is_some() && !(s.auto.get() || s.granted.borrow().everything) => {
            println!("{}", dim("Not while your phone follows this chat: it always asks first. /remote off, then /yes."));
        }
        "remote" => super::remote::command(s, args),
        "yes" | "auto" => {
            let was_on = s.auto.get() || s.granted.borrow().everything;
            s.auto.set(!was_on);
            if was_on {
                *s.granted.borrow_mut() = Default::default();
            }
            if s.auto.get() {
                println!("{}", paint(color, Style::Yellow, "Auto-approve ON: edits and shell commands run without asking."));
                let own = super::settings::own_key("RAK_FENCE");
                if (cfg!(target_os = "macos") || (cfg!(target_os = "linux") && rak::tools::fence::works())) && super::approval::fence_on(s.o.no_fence || s.o.any_path, own.as_deref()) {
                    println!("{}", dim("Commands can write only in the project and the folders you add (/add-dir)."));
                }
            } else {
                println!("Auto-approve off: rak asks before edits and shell commands.");
            }
        }
        "jobs" => jobs_command(s, args),
        "helpers" => helpers_command(s, args),
        "talk" => match &s.talk {
            Some(member) => {
                println!("{}", super::talk_command::room_line(member));
                println!("{}", paint(s.ui.borrow().out_color, Style::Dim, "In another terminal: rak talk log follows the conversation, rak talk say \"…\" adds a word of yours."));
            }
            None => println!("This chat is not in a room. Start rak with --talk (and --name NAME) to join this folder's room; rak talk --help says more."),
        },
        // It shows tokens, never money: the old name said otherwise.
        "cost" => println!("{}", paint(color, Style::Dim, "/cost is now /usage (it shows tokens, not money).")),
        "usage" => {
            println!("  model          {} ({})", s.model, welcome::server_name(&s.backend.base_url));
            println!("  requests       {}", s.requests);
            let cached = s.agent.usage.cached;
            let from_cache = if cached > 0 { format!(" ({} from cache)", grouped(cached)) } else { String::new() };
            println!("  input tokens   {}{from_cache}", grouped(s.agent.usage.input));
            println!("  output tokens  {}", grouped(s.agent.usage.output));
            println!("  tool calls     {}", output::calls(s.agent.tool_calls, s.helper_calls_total));
            println!("  context        ~{} tokens in the last request", grouped(s.agent.last_prompt_tokens));
            let window = s.agent.context_window();
            let fallback_source = s.chain.borrow().current.as_ref().map(|current| current.4);
            let source = s.agent.window_source.or(fallback_source).unwrap_or(s.window_source);
            println!("  window         {} tokens ({})", grouped(window as u64), source);
            if !s.agent.switches.is_empty() {
                println!("  fallbacks      {} this chat, last to {}", s.agent.switches.len(), s.agent.switches.last().unwrap());
            }
        }
        "clear" | "reset" | "new" => {
            s.agent.clear();
            s.chat_id = rak::sessions::new_id();
            println!("{}", dim("(new conversation — the last one is saved: /resume)"));
            brainstorm_off_for_new_chat(s);
            super::goal_command::off_for_new_chat(s);
            note_helpers_after_switch(s);
        }
        "resume" | "load" => {
            resume(s, args.trim(), color);
            brainstorm_off_for_new_chat(s);
            super::goal_command::off_for_new_chat(s);
        }
        "brainstorm" => brainstorm_command(s, args),
        "goal" => super::goal_command::command(s, args),
        "exit" | "quit" | "q" => return false,
        other => {
            // A skill's own command: "/sdd-plan add login" asks for that skill.
            let skill = skill_commands(s).into_iter().find(|(command, _)| command.name[1..] == *other).map(|(_, skill)| skill);
            match skill {
                Some(skill) => {
                    println!();
                    run_one(s, &menu::skill_request(&skill, args));
                }
                None => println!("{}", paint(color, Style::Yellow, &format!("Unknown command /{other}. Type /help."))),
            }
        }
    }
    true
}

/// `/resume`: the folder's saved chats; `/resume N` picks one up.
fn resume(s: &mut Session, args: &str, color: bool) {
    let dim = |t: &str| paint(color, Style::Dim, t);
    let Some(dir) = s.sessions_dir.clone() else {
        println!("{}", dim("No config folder, so no saved chats."));
        return;
    };
    let saved: Vec<_> = rak::sessions::list(&dir, &s.project_key)
        .into_iter()
        .filter(|c| c.path.file_stem().is_some_and(|id| id.to_string_lossy() != s.chat_id))
        .collect();
    if args.is_empty() {
        if saved.is_empty() {
            println!("{}", dim("No other saved chats in this folder. Chats are saved after every request."));
            return;
        }
        let now = rak::sessions::now_seconds();
        for (n, chat) in saved.iter().take(15).enumerate() {
            let when = format!("{}, {} messages", rak::sessions::age(chat.saved_at, now), chat.messages);
            println!("  {}  {}  {}", paint(color, Style::Cyan, &format!("{:>2}", n + 1)), cut(&chat.title, 70), dim(&when));
        }
        println!("{}", dim("Pick one: /resume N. The current chat stays saved."));
        return;
    }
    let Some(chat) = args.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).and_then(|i| saved.get(i)) else {
        println!("{}", paint(color, Style::Yellow, "usage: /resume N, with N from the list /resume shows"));
        return;
    };
    s.save_chat();
    match s.resume(&chat.path) {
        Ok(count) => {
            println!("Resumed {} ({count} messages).", paint(color, Style::Bold, &chat.title));
            if let Some(still) = s.continued_note.clone() {
                println!("{}", paint(color, Style::Yellow, &still));
            }
            note_helpers_after_switch(s);
        }
        Err(why) => println!("{}", paint(color, Style::Yellow, &why)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rak::tools::shell::JobInfo;
    use std::path::PathBuf;

    #[test]
    fn a_new_or_resumed_chat_says_where_helpers_answers_go() {
        assert_eq!(helpers_after_switch(0, 0), None);
        assert_eq!(
            helpers_after_switch(1, 0).as_deref(),
            Some("1 helper still working; its answer will arrive in this chat. /helpers stop all stops it.")
        );
        assert_eq!(
            helpers_after_switch(2, 1).as_deref(),
            Some("2 helpers still working; their answers will arrive in this chat. /helpers stop all stops them.")
        );
        assert_eq!(helpers_after_switch(0, 2).as_deref(), Some("Answers from background helpers will arrive in this chat."));
    }

    #[test]
    fn extra_text_carried_over_is_kept() {
        assert_eq!(join_extra(None, None), None);
        assert_eq!(join_extra(Some("a".into()), None), Some("a".into()));
        assert_eq!(join_extra(None, Some("b".into())), Some("b".into()));
        assert_eq!(join_extra(Some("a".into()), Some("b".into())), Some("a\n\nb".into()));
    }

    #[test]
    fn the_prompt_notes_each_ended_count_once_and_redraws_when_the_count_changes() {
        // Nothing yet: nothing to say.
        let (news, seen, count) = news_from(0, 1, 0, 1);
        assert!(!news.waiting && news.note.is_none() && !news.redraw);
        // One ended: noted once, the footer redrawn (1 running -> 0).
        let (news, seen, count) = news_from(seen, count, 1, 0);
        assert!(news.waiting && news.redraw);
        assert_eq!(
            news.note.as_deref(),
            Some("● a background helper finished; its answer goes with your next message, or by itself if you clear the line")
        );
        // Asked again: still waiting, no note again, no redraw.
        let (news, seen, count) = news_from(seen, count, 1, 0);
        assert!(news.waiting && news.note.is_none() && !news.redraw);
        // A second one ends while the first waits: a note for both.
        let (news, seen, count) = news_from(seen, count, 2, 0);
        assert_eq!(
            news.note.as_deref(),
            Some("● 2 background helpers ended; their answers go with your next message, or by themselves if you clear the line")
        );
        // Delivered: nothing waits, nothing to note.
        let (news, seen, _) = news_from(seen, count, 0, 0);
        assert!(!news.waiting && news.note.is_none() && !news.redraw);
        assert_eq!(seen, 0);
    }

    #[test]
    fn a_new_result_is_noted_after_an_earlier_one_was_taken() {
        // One noted: seen 1.
        let (news, seen, count) = news_from(0, 0, 1, 0);
        assert!(news.note.is_some());
        assert_eq!(seen, 1);
        // Its result is taken with a request (the chat resets seen to 0);
        // another ends during that request: noted, though the count is 1 again.
        let (news, _, _) = news_from(0, count, 1, 0);
        assert_eq!(
            news.note.as_deref(),
            Some("● a background helper finished; its answer goes with your next message, or by itself if you clear the line")
        );
    }

    #[test]
    fn helpers_are_listed_with_where_they_are() {
        use rak::helper_jobs::JobView;
        let view = |number, ended, delivered| JobView {
            number,
            label: "check every link".into(),
            seconds: 130,
            tool_calls: 14,
            last_step: "read_file docs/usage.md".into(),
            ended,
            delivered,
        };
        assert_eq!(helper_lines(&[]), vec!["No background helpers in this chat.".to_string()]);
        let lines = helper_lines(&[view(1, None, false), view(2, Some("done"), true), view(3, Some("failed"), false)]);
        assert_eq!(lines[0], "1  check every link  running 2m 10s · 14 tool calls · read_file docs/usage.md");
        assert_eq!(lines[1], "2  check every link  done, reported");
        assert_eq!(lines[2], "3  check every link  failed, not yet reported");
        assert_eq!(lines.last().unwrap(), "/helpers stop N · /helpers stop all");
    }

    #[test]
    fn a_picked_engine_starts_the_prompt_with_what_it_makes() {
        let typst = rak::engines::find("typst").unwrap();
        assert_eq!(engine_start(typst), "Use the Typst engine to make a PDF: ");
        let remotion = rak::engines::find("remotion").unwrap();
        assert_eq!(engine_start(remotion), "Use the Remotion engine to make a video: ");
    }

    #[test]
    fn a_picked_skill_starts_the_prompt_with_its_command() {
        let skills = vec![
            ("sdd-plan".to_string(), "Plans.".to_string()),
            ("Write a skill".to_string(), "Makes skills.".to_string()),
            ("Help".to_string(), "Named like a command.".to_string()),
        ];
        let commands = menu::skill_commands(&skills, commands::KNOWN);
        assert_eq!(skill_start("sdd-plan", &commands), "/sdd-plan ");
        assert_eq!(skill_start("Write a skill", &commands), "/write-a-skill ");
        // Its name is one of rak's own commands, so it has none: asked for in words.
        assert_eq!(skill_start("Help", &commands), "Use the skill \"Help\": ");
    }

    #[test]
    fn the_notes_tip_shows_a_few_times_in_a_project_that_has_none() {
        let fresh =
            || NotesTip { has_notes: false, writes_off: false, continuing: false, broad: false, empty: false, declined: false, shown: 0 };
        assert!(tips_notes(&fresh()));
        assert!(tips_notes(&NotesTip { shown: NOTES_TIP_TIMES - 1, ..fresh() }));
        assert!(!tips_notes(&NotesTip { shown: NOTES_TIP_TIMES, ..fresh() }), "a tip, not a standing notice");
        assert!(!tips_notes(&NotesTip { has_notes: true, ..fresh() }), "it has them");
        assert!(!tips_notes(&NotesTip { writes_off: true, ..fresh() }), "--read-only or --no-notes");
        assert!(!tips_notes(&NotesTip { continuing: true, ..fresh() }), "rak -c carries on");
        assert!(!tips_notes(&NotesTip { broad: true, ..fresh() }), "the home folder is not a project");
        assert!(!tips_notes(&NotesTip { empty: true, ..fresh() }), "nothing to look at");
        assert!(!tips_notes(&NotesTip { declined: true, ..fresh() }), "said no before");
    }

    #[test]
    fn no_effort_reads_as_the_model_s_own() {
        assert_eq!(effort_label(None), "default (the model's own)");
        assert_eq!(effort_label(Some("high")), "high");
    }

    #[test]
    fn jobs_are_listed_numbered_with_state_pid_command_and_log() {
        let jobs = [
            JobInfo {
                pid: 4182,
                command: "npx vite --port 5199".into(),
                log: PathBuf::from("/home/me/.cache/rak/run_shell-1-0.log"),
                running: true,
                minutes: 12,
            },
            JobInfo {
                pid: 4200,
                command: "python3 -m http.server".into(),
                log: PathBuf::from("/tmp/run_shell-1-1.log"),
                running: false,
                minutes: 3,
            },
        ];
        assert_eq!(
            job_lines(&jobs, "/home/me"),
            [
                "  1. running 12 min · pid 4182 · npx vite --port 5199",
                "     log: ~/.cache/rak/run_shell-1-0.log",
                "  2. ended · pid 4200 · python3 -m http.server",
                "     log: /tmp/run_shell-1-1.log",
            ]
        );
    }
}
