//! The person's profile in the chat: the one-time offer to fill it in, the
//! five questions, and `/me`. The file itself is rak::profile.

use super::session::Session;
use super::settings::config_dir;
use super::style::{paint, Style};
use std::io::{IsTerminal, Write};

/// At a chat's start, once ever: offers the questions. Only in a chat at a
/// terminal, never with a request already given, with the phone following,
/// in talk mode, or when a profile exists or rak asked before.
pub fn offer(s: &mut Session) {
    if !std::io::stdin().is_terminal() || s.o.remote || s.o.talk || s.next_line.is_some() || s.run_line.is_some() {
        return;
    }
    let Some(dir) = config_dir() else { return };
    if !rak::profile::should_ask(&dir) {
        return;
    }
    let color = s.ui.borrow().out_color;
    rak::profile::mark_asked(&dir);
    println!();
    print!("{}", paint(color, Style::Bold, "Tell rak about yourself, so answers fit you? 5 short questions. [y/N] "));
    let _ = std::io::stdout().flush();
    let mut typed = String::new();
    let _ = std::io::stdin().read_line(&mut typed);
    match first_answer(&typed) {
        FirstAnswer::Yes => fill_in(s),
        FirstAnswer::No => println!("{}", paint(color, Style::Dim, "Fine: rak won't ask again. Type /me any time.")),
        FirstAnswer::Request(text) => {
            println!("{}", paint(color, Style::Dim, "Skipped: rak won't ask again (/me any time). Your request goes ahead."));
            s.run_line = Some(text);
        }
    }
}

/// What was typed at the one-time profile question.
pub enum FirstAnswer {
    Yes,
    No,
    /// Not an answer: the person typed their first request.
    Request(String),
}

/// Pure — unit-tested. A yes, a no (Enter included), or anything else,
/// which is the person's first request and must not be lost.
pub fn first_answer(typed: &str) -> FirstAnswer {
    let text = typed.trim();
    match text.to_lowercase().as_str() {
        "y" | "yes" | "sure" | "ok" | "okay" => FirstAnswer::Yes,
        "" | "n" | "no" | "nope" | "later" | "not now" | "skip" => FirstAnswer::No,
        _ => FirstAnswer::Request(text.to_string()),
    }
}

/// `/me`: shows the profile; `/me edit` asks the questions again; `/me forget` deletes it.
pub fn command(s: &mut Session, args: &str) {
    let color = s.ui.borrow().out_color;
    let dim = |text: &str| paint(color, Style::Dim, text);
    let Some(dir) = config_dir() else {
        println!("{}", dim("No config folder to keep a profile in."));
        return;
    };
    let file = rak::profile::file(&dir);
    match args {
        "" | "show" => match std::fs::read_to_string(&file).ok().map(|t| rak::profile::lines(&t)).filter(|l| !l.is_empty()) {
            Some(lines) => {
                for line in lines {
                    println!("  {line}");
                }
                println!("{}", dim(&format!("In {}. /me edit asks again · /me forget deletes it.", short(&file))));
            }
            None => println!("{}", dim("No profile yet. /me edit asks 5 short questions, so answers fit you.")),
        },
        "edit" => fill_in(s),
        "forget" => {
            if std::fs::remove_file(&file).is_ok() {
                let old = std::mem::take(&mut s.profile_block);
                s.agent.set_profile(&old, "");
                println!("Profile deleted. rak won't ask again; /me edit makes a new one.");
            } else {
                println!("{}", dim("There is no profile to delete."));
            }
        }
        _ => println!("{}", dim("/me shows your profile · /me edit asks the questions again · /me forget deletes it")),
    }
}

/// The questions, a look at the result, and a save that this chat uses at once.
fn fill_in(s: &mut Session) {
    let color = s.ui.borrow().out_color;
    let dim = |text: &str| paint(color, Style::Dim, text);
    let Some(dir) = config_dir() else { return };
    println!("{}", dim("Kept in ~/.config/rak/user.md, and sent to your model with each request."));
    println!("{}", dim("Press Enter to skip a question."));
    let mut answers = Vec::new();
    for (label, question, hint) in rak::profile::QUESTIONS {
        let hint = if hint.is_empty() { String::new() } else { format!(" {}", dim(&format!("({hint})"))) };
        print!("{}{hint} › ", paint(color, Style::Bold, question));
        let _ = std::io::stdout().flush();
        let mut typed = String::new();
        if std::io::stdin().read_line(&mut typed).unwrap_or(0) == 0 {
            println!();
            return;
        }
        answers.push((*label, typed.trim().to_string()));
    }
    let Some(text) = rak::profile::text(&answers) else {
        println!("{}", dim("Nothing to save. /me edit asks again any time."));
        return;
    };
    let lines = rak::profile::lines(&text);
    println!();
    for line in &lines {
        println!("  {line}");
    }
    if !yes(color, "Save this? [Y/n] ", true) {
        println!("{}", dim("Not saved. /me edit asks again any time."));
        return;
    }
    match rak::profile::save(&dir, &text) {
        Ok(file) => {
            let new = rak::profile::prompt_block(&lines);
            let old = std::mem::replace(&mut s.profile_block, new.clone());
            s.agent.set_profile(&old, &new);
            println!(
                "{} {}",
                paint(color, Style::Green, "✓ Saved."),
                dim(&format!("rak uses it from now on. /me shows it; edit {} any time.", short(&file)))
            );
        }
        Err(why) => println!("{}", paint(color, Style::Yellow, &why)),
    }
}

/// A yes/no answer; Enter gives `default`.
fn yes(color: bool, question: &str, default: bool) -> bool {
    print!("{}", paint(color, Style::Bold, question));
    let _ = std::io::stdout().flush();
    let mut typed = String::new();
    let _ = std::io::stdin().read_line(&mut typed);
    match typed.trim().to_lowercase().as_str() {
        "" => default,
        answer => matches!(answer, "y" | "yes"),
    }
}

fn short(file: &std::path::Path) -> String {
    super::welcome::short_path(&file.to_string_lossy(), &super::settings::home(), 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_request_typed_at_the_profile_question_is_kept() {
        assert!(matches!(first_answer("y"), FirstAnswer::Yes));
        assert!(matches!(first_answer(" Yes "), FirstAnswer::Yes));
        assert!(matches!(first_answer(""), FirstAnswer::No));
        assert!(matches!(first_answer("n"), FirstAnswer::No));
        assert!(matches!(first_answer("No"), FirstAnswer::No));
        assert!(matches!(first_answer("later"), FirstAnswer::No));
        match first_answer("Say hello in one word.\n") {
            FirstAnswer::Request(text) => assert_eq!(text, "Say hello in one word."),
            _ => panic!("a request must be kept"),
        }
    }
}
