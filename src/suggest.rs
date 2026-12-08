//! The next request, guessed after each one in a chat and shown dim in the
//! empty prompt: Tab takes it, Enter then sends it. A small model call made
//! in the background, so the prompt never waits for it.

use crate::provider::Usage;

/// What the background call left for the prompt.
#[derive(Debug, Default)]
pub struct Suggestion {
    /// The guess; None while it is being made, or when nothing fits.
    pub text: Option<String>,
    /// Still being made: the prompt redraws when it comes.
    pub pending: bool,
    /// What the call spent, added to the chat's usage with the next request.
    pub usage: Usage,
}

/// Longest guess shown, in characters.
pub const MAX_CHARS: usize = 100;

/// Pure — unit-tested. The prompt for the guess: the request and the end of
/// the answer, each cut short.
pub fn prompt(request: &str, answer: &str) -> String {
    let request = head(request.trim(), 1_000);
    let answer = tail(answer.trim(), 2_000);
    format!(
        "A person is working with a coding agent in their terminal. Here is their last request and the end of the agent's answer.\n\n\
         <request>\n{request}\n</request>\n\n<answer>\n{answer}\n</answer>\n\n\
         Guess what the person types next, written as they would type it: a short request in their words and their language, \
         at most 12 words, no quotes, no explanation. If the answer asks them a question or offers a choice, write the likely reply. \
         If nothing natural follows, reply NONE."
    )
}

/// Pure — unit-tested. The guess from the reply: its first line, without
/// quotes or a label; None for NONE, an empty reply or one too long to be a
/// request.
pub fn parse(reply: &str) -> Option<String> {
    let line = reply.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut text = line.to_string();
    for label in ["Next request:", "Next:", "Suggestion:", "Request:", "You:", "User:"] {
        // By bytes, but only where a character starts (an Arabic guess has none here).
        if text.get(..label.len()).is_some_and(|start| start.eq_ignore_ascii_case(label)) {
            text = text[label.len()..].trim().to_string();
        }
    }
    let text = text.trim_matches(|c: char| matches!(c, '"' | '\'' | '`' | '“' | '”' | '*')).trim().to_string();
    let bare = text.trim_end_matches('.').trim();
    if text.is_empty() || bare.eq_ignore_ascii_case("none") || text.chars().count() > MAX_CHARS {
        return None;
    }
    Some(text)
}

fn head(text: &str, max: usize) -> String {
    if text.chars().count() <= max {
        return text.to_string();
    }
    format!("{}…", text.chars().take(max).collect::<String>())
}

fn tail(text: &str, max: usize) -> String {
    let count = text.chars().count();
    if count <= max {
        return text.to_string();
    }
    format!("…{}", text.chars().skip(count - max).collect::<String>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_guess_is_the_first_line_without_labels_or_quotes() {
        assert_eq!(parse("Open the History section\n\nbecause…").as_deref(), Some("Open the History section"));
        assert_eq!(parse("Next: \"run the tests\"").as_deref(), Some("run the tests"));
        assert_eq!(parse("  `yes, commit it`  ").as_deref(), Some("yes, commit it"));
        assert_eq!(parse("افتح قسم التاريخ").as_deref(), Some("افتح قسم التاريخ"));
    }

    #[test]
    fn none_empty_or_too_long_gives_nothing() {
        assert_eq!(parse("NONE"), None);
        assert_eq!(parse("None."), None);
        assert_eq!(parse("\n  \n"), None);
        assert_eq!(parse(&"word ".repeat(40)), None);
    }

    #[test]
    fn the_prompt_keeps_the_request_s_start_and_the_answer_s_end() {
        let answer = format!("{}THE END", "x".repeat(5_000));
        let p = prompt("fix the bug", &answer);
        assert!(p.contains("<request>\nfix the bug\n</request>"));
        assert!(p.contains("THE END"));
        assert!(p.len() < 4_000);
    }
}
