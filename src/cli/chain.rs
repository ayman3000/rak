//! Falling back to another provider: the chain, and the hook the agent asks
//! when the provider in use fails. The chain is built from the key file,
//! with no settings of its own:
//!
//! 1. the provider in use comes first (it is the one that failed);
//! 2. then each other provider whose key is set, in the order the key lines
//!    appear in the .env files, then the servers on this machine;
//! 3. each with the model last picked for it; a provider never used in rak
//!    (no model picked) is skipped: a key in the file is not consent to spend.

use super::args::Options;
use super::output::Ui;
use super::session::{backend, make_provider, window_for, Backend};
use super::style::{paint, Style};
use rak::delegate::Offer;
use rak::fallback::{Failure, Hook, Next, Switch};
use rak::interrupt::Stop;
use rak::providers::Provider;
use rak::text::one_line;
use std::cell::{Cell, RefCell};
use std::io::{BufRead, Write};
use std::rc::Rc;

/// One provider to try, and the model to try it with.
#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    pub provider: String,
    pub model: String,
}

/// Pure — unit-tested. The providers to fall back to after `current`, in order.
pub fn chain(
    all: &[Provider],
    current: Option<&str>,
    key_order: &[String],
    is_set: &dyn Fn(&str) -> bool,
    last_pick: &dyn Fn(&str) -> Option<String>,
) -> Vec<Link> {
    let mut keyed: Vec<(usize, usize, &Provider)> = Vec::new();
    let mut local: Vec<&Provider> = Vec::new();
    for (index, p) in all.iter().enumerate() {
        if current.is_some_and(|c| c.eq_ignore_ascii_case(&p.name)) {
            continue;
        }
        match &p.key {
            Some(key) if is_set(key) => {
                let position = key_order.iter().position(|k| k == key).unwrap_or(usize::MAX);
                keyed.push((position, index, p));
            }
            Some(_) => {}
            // A ChatGPT plan counts like a key: only when signed in.
            None if p.chatgpt => {
                if is_set(rak::providers::CHATGPT_SIGN_IN) {
                    keyed.push((usize::MAX, index, p));
                }
            }
            None => local.push(p),
        }
    }
    keyed.sort_by_key(|(position, index, _)| (*position, *index));
    keyed
        .into_iter()
        .map(|(_, _, p)| p)
        .chain(local)
        .filter_map(|p| last_pick(&p.name).map(|model| Link { provider: p.name.clone(), model }))
        .collect()
}

/// For people: "anthropic · claude-sonnet-5-5".
pub fn label(backend: &Backend, model: &str) -> String {
    let at = backend.provider.clone().unwrap_or_else(|| backend.base_url.clone());
    format!("{at} · {model}")
}

/// Where the chain stands during a request.
#[derive(Default)]
pub struct State {
    pub links: Vec<Link>,
    pub next: usize,
    /// What the agent is using now, when that is a fallback: its options,
    /// backend, model, window and where the window's number came from.
    pub current: Option<(Options, Backend, String, usize, &'static str)>,
    pub current_label: String,
    /// The provider chosen failed in a way that won't pass (a bad key, a
    /// missing model): the chat stays on the fallback.
    pub for_good: bool,
    /// The error that made it for good, to say what to fix.
    pub why: String,
}

/// Pure — unit-tested. Whether an error says the server has no such model.
pub fn missing_model(why: &str) -> bool {
    let lower = why.to_lowercase();
    lower.contains("model")
        && (lower.contains("not found")
            || lower.contains("does not exist")
            || lower.contains("no such model")
            || lower.contains("answered 404"))
}

/// Pure — unit-tested. What to fix when the chosen provider can't work:
/// a model the server doesn't have, or its key.
pub fn config_fix(chosen: &str, why: &str, chat: bool) -> String {
    match (missing_model(why), chat) {
        (true, true) => format!("{chosen}: the server has no model by that name."),
        (true, false) => {
            format!("{chosen}: the server has no model by that name; pick one of its models with -m (a chat's /model lists them).")
        }
        (false, _) => format!("{chosen} needs its key fixed (rak keys)."),
    }
}

/// What the hook needs besides the chain.
#[derive(Clone)]
pub struct Asker {
    pub o: Options,
    pub stop: Stop,
    pub ui: Rc<RefCell<Ui>>,
    /// Auto mode (-y, /yes): switch without asking.
    pub auto: Rc<Cell<bool>>,
    /// Someone at a terminal to ask; without, rak switches and says so.
    pub interactive: bool,
    pub color: bool,
}

/// Pure — unit-tested. A yes to the fallback question.
pub fn is_yes(typed: &str) -> bool {
    matches!(typed.trim(), "y" | "Y" | "yes" | "Yes")
}

/// Pure — unit-tested. The fallback question: what failed, and whether to
/// carry on with `to`.
/// When nothing answers at the address, or no connection is made, the whole message, naming where the
/// address came from; anything else cut to one line.
pub fn question(failed: &str, why: &str, o: &Options, to: &str) -> String {
    let at_an_address = rak::provider::nothing_answers_at(why).is_some() || rak::provider::cannot_connect_at(why).is_some();
    let why = if at_an_address { super::session::name_address(why, o) } else { one_line(why, 120) };
    format!("{failed} failed: {why}\n  Continue with {to}? [y/n] › ")
}

/// The hook for the agent: the next provider in the chain whose key is set,
/// asked about first in a chat.
pub fn hook(asker: Asker, state: Rc<RefCell<State>>) -> Hook {
    Box::new(move |why, failure| match offer(&asker, &mut state.borrow_mut(), why, failure) {
        Offer::Switch { model, context_window, label } => Next::Switch(Switch { model, context_window, label }),
        Offer::NoneLeft => Next::NoneLeft,
        Offer::Declined => Next::Declined,
    })
}

/// The next model in the chain, after asking when there is someone to ask.
/// Its model can go to another thread (a delegate helper's).
pub fn offer(asker: &Asker, st: &mut State, why: &str, failure: Failure) -> Offer {
    while st.next < st.links.len() {
        let link = st.links[st.next].clone();
        st.next += 1;
        let mut o = asker.o.clone();
        o.provider = Some(link.provider.clone());
        o.provider_flag = true;
        (o.base_url, o.base_url_flag, o.api_key_env) = (None, false, None);
        let Ok(backend) = backend(&o, Some(&link.model)) else { continue };
        let to = label(&backend, &link.model);
        if !asker.auto.get() && asker.interactive {
            asker.ui.borrow_mut().end_line();
            // A key pressed while the request ran does not answer this.
            let _paused = super::esc::pause();
            super::term::discard_typed_ahead();
            let from = st.current.as_ref().map_or(&asker.o, |current| &current.0);
            let question = question(&st.current_label, why, from, &to);
            eprint!("{}", paint(asker.color, Style::Yellow, &question));
            asker.ui.borrow_mut().asked = true;
            let _ = std::io::stderr().flush();
            let mut typed = String::new();
            let _ = std::io::stdin().lock().read_line(&mut typed);
            if asker.stop.requested() || !is_yes(&typed) {
                asker.ui.borrow_mut().asked = false;
                return Offer::Declined;
            }
        }
        let model = make_provider(&o, &backend, &link.model, &asker.stop);
        let (window, window_source) = window_for(&o, model.as_ref());
        if failure == Failure::Config {
            st.for_good = true;
            st.why = why.to_string();
        }
        st.current = Some((o, backend, link.model.clone(), window, window_source));
        st.current_label = to.clone();
        return Offer::Switch { model, context_window: window, label: to };
    }
    Offer::NoneLeft
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_missing_model_is_not_called_a_key_problem() {
        let chosen = "ollama-cloud · no-such-model:cloud";
        let missing = super::config_fix(chosen, "the model server answered 404: model 'no-such-model:cloud' not found", true);
        assert!(missing.contains("no model by that name"), "{missing}");
        assert!(!super::missing_model("the Anthropic API answered 401: invalid x-api-key"));
        let missing = super::config_fix(chosen, "the model server reported an error: model \"x\" not found, try pulling it first", false);
        assert!(missing.contains("-m"), "{missing}");
        let key = super::config_fix(chosen, "the Anthropic API answered 401: invalid x-api-key", true);
        assert_eq!(key, format!("{chosen} needs its key fixed (rak keys)."));
    }

    use super::*;

    #[test]
    fn the_fallback_question_says_where_the_address_came_from_when_nothing_answers() {
        let mut o = super::super::args::parse_args(Vec::new());
        (o.provider, o.provider_flag, o.base_url, o.base_url_flag) = (None, false, Some("http://gpu:8000/v1".into()), true);
        let down = rak::provider::nothing_answers("http://gpu:8000/v1");
        assert_eq!(
            question("local · qwen3", &down, &o, "openrouter · glm-5"),
            "local · qwen3 failed: nothing answers at http://gpu:8000/v1 (given with --base-url): is the model server running there? \
             Start it, or give the right address with --base-url.\n  Continue with openrouter · glm-5? [y/n] › "
        );
        let timed_out = rak::provider::cannot_connect("http://gpu:8000/v1", "connection timed out");
        assert_eq!(
            question("local · qwen3", &timed_out, &o, "openrouter · glm-5"),
            "local · qwen3 failed: could not reach http://gpu:8000/v1 (given with --base-url): connection timed out. \
             Is the model server running there, and reachable from here? Start it, or give the right address with --base-url.\
             \n  Continue with openrouter · glm-5? [y/n] › "
        );
        let busy = format!("the model server answered 503: {}", "x".repeat(200));
        assert!(question("a", &busy, &o, "b").starts_with(&format!("a failed: {}…", &busy[..120])), "others are cut to one line");
    }

    fn provider(name: &str, key: Option<&str>) -> Provider {
        Provider {
            name: name.into(),
            label: name.into(),
            base_url: format!("https://{name}"),
            key: key.map(str::to_string),
            anthropic: false,
            chatgpt: false,
            key_check: None,
        }
    }

    #[test]
    fn the_chain_follows_the_key_file_and_skips_what_was_never_used() {
        let all = [
            provider("ollama", None),
            provider("openai", Some("OPENAI_API_KEY")),
            provider("anthropic", Some("ANTHROPIC_API_KEY")),
            provider("groq", Some("GROQ_API_KEY")),
            provider("zai", Some("ZAI_API_KEY")),
            provider("lmstudio", None),
        ];
        // Keys set: anthropic, groq, openai (in this file order); zai's is not.
        let order: Vec<String> = ["GROQ_API_KEY", "ANTHROPIC_API_KEY", "OPENAI_API_KEY"].iter().map(|s| s.to_string()).collect();
        let is_set = |k: &str| order.iter().any(|o| o == k);
        // Models picked before: everywhere but openai and lmstudio.
        let last = |p: &str| (!["openai", "lmstudio"].contains(&p)).then(|| format!("{p}-model"));
        let links = chain(&all, Some("anthropic"), &order, &is_set, &last);
        let names: Vec<&str> = links.iter().map(|l| l.provider.as_str()).collect();
        assert_eq!(names, ["groq", "ollama"], "file order; the current one left out; never used and no key skipped; local last");
        assert_eq!(links[0].model, "groq-model");
        assert!(chain(&all, Some("groq"), &[], &|_| false, &|_| None).is_empty());
    }

    #[test]
    fn only_a_yes_switches() {
        assert!(is_yes("y\n") && is_yes(" yes "));
        assert!(!is_yes("") && !is_yes("n") && !is_yes("maybe"));
    }
}
