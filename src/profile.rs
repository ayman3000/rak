//! The person's own profile: a few lines about them in `~/.config/rak/user.md`
//! (name, what they work on, experience, how they like answers, language),
//! put in every chat's instructions so answers fit them.
//!
//! - Written by the person: rak asks five questions once, only after a yes,
//!   and `/me` changes it later. The agent never writes it on its own.
//! - Read when a session builds its instructions, as `memory.md` is: one
//!   small file, nothing at start-up beyond that.
//! - Kept small ([`MAX`]), so it costs almost nothing per request.

use std::path::{Path, PathBuf};

pub const FILE: &str = "user.md";
/// Written once rak has asked, so it never asks again (the answer was no, or
/// the questions were skipped). `/me` still works any time.
pub const ASKED: &str = "user-asked";
/// Most of the profile put in the instructions, in characters.
const MAX: usize = 1_500;

/// (label in the file, the question, a hint shown after it).
pub const QUESTIONS: &[(&str, &str, &str)] = &[
    ("Name", "What should rak call you?", ""),
    ("Work", "What do you work on?", "e.g. web apps in TypeScript"),
    ("Experience", "How much coding experience do you have?", "new, some, or a lot"),
    ("Answers", "How do you like answers?", "short and simple, or detailed"),
    ("Language", "Which language should rak answer in?", "Enter: the one you write in"),
];

pub fn file(config_dir: &Path) -> PathBuf {
    config_dir.join(FILE)
}

/// Pure — unit-tested. The profile file for these answers (label, answer);
/// None when every answer was skipped.
pub fn text(answers: &[(&str, String)]) -> Option<String> {
    let lines: Vec<String> = answers
        .iter()
        .map(|(label, answer)| (label, crate::text::one_line(answer, 200)))
        .filter(|(_, answer)| !answer.is_empty())
        .map(|(label, answer)| format!("- {label}: {answer}"))
        .collect();
    if lines.is_empty() {
        return None;
    }
    Some(format!("# About me\n\nrak reads this in every chat so answers fit you. Edit it freely; /me shows it.\n\n{}\n", lines.join("\n")))
}

/// Pure — unit-tested. The profile's lines: its `- ` lines, cut at [`MAX`].
pub fn lines(text: &str) -> Vec<String> {
    let mut size = 0;
    crate::memory::notes(text)
        .into_iter()
        .take_while(|line| {
            size += line.len() + 3;
            size <= MAX
        })
        .collect()
}

/// Pure — unit-tested. The instructions' block for the profile; empty when
/// there is none.
pub fn prompt_block(lines: &[String]) -> String {
    if lines.is_empty() {
        return String::new();
    }
    format!(
        "\n\nAbout the person you're working with, in their own words (their profile). Fit your answers to it: \
         their experience, how they like answers, and the language to answer in. Don't mention the profile \
         unless they ask about it.\n{}",
        lines.iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n")
    )
}

/// The profile's lines from the file; none when there is no file.
pub fn load(config_dir: Option<&Path>) -> Vec<String> {
    config_dir.and_then(|dir| std::fs::read_to_string(file(dir)).ok()).map(|t| lines(&t)).unwrap_or_default()
}

/// Saves the profile, readable by the person only.
pub fn save(config_dir: &Path, text: &str) -> Result<PathBuf, String> {
    let path = file(config_dir);
    crate::private_file::write(&path, text).map_err(|e| format!("could not save {}: {e}", path.display()))?;
    Ok(path)
}

/// Whether to offer the questions: no profile yet, and never asked before.
pub fn should_ask(config_dir: &Path) -> bool {
    !file(config_dir).exists() && !config_dir.join(ASKED).exists()
}

/// Notes that rak asked, so it never asks again.
pub fn mark_asked(config_dir: &Path) {
    let _ = std::fs::create_dir_all(config_dir);
    let _ = std::fs::write(config_dir.join(ASKED), "rak asked about you once; /me changes your profile any time.\n");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_become_a_short_file_and_skipped_ones_are_left_out() {
        let answers = [("Name", "Sam".to_string()), ("Work", "  web apps \n in Go ".to_string()), ("Experience", String::new())];
        let file = text(&answers).unwrap();
        assert!(file.starts_with("# About me\n"));
        assert!(file.contains("- Name: Sam\n- Work: web apps in Go\n"));
        assert!(!file.contains("Experience"));
        assert_eq!(text(&[("Name", " ".to_string())]), None, "nothing answered: no file");
    }

    #[test]
    fn the_profile_goes_in_the_instructions_kept_small() {
        let file = text(&[("Name", "Sam".to_string()), ("Answers", "short".to_string())]).unwrap();
        let got = lines(&file);
        assert_eq!(got, ["Name: Sam", "Answers: short"]);
        let block = prompt_block(&got);
        assert!(block.contains("- Name: Sam\n- Answers: short"));
        assert_eq!(prompt_block(&[]), "");
        let long: String = (0..100).map(|i| format!("- Line {i}: {}\n", "x".repeat(40))).collect();
        assert!(lines(&long).iter().map(|l| l.len() + 3).sum::<usize>() <= MAX);
    }

    #[test]
    fn rak_asks_once_and_never_when_there_is_a_profile() {
        let dir = std::env::temp_dir().join(format!("rak-profile-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        assert!(should_ask(&dir));
        mark_asked(&dir);
        assert!(!should_ask(&dir));
        std::fs::remove_file(dir.join(ASKED)).unwrap();
        save(&dir, "- Name: Sam\n").unwrap();
        assert!(!should_ask(&dir));
        assert_eq!(load(Some(&dir)), ["Name: Sam"]);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
