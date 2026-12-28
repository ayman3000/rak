//! The menu under the prompt when a line starts with "/": the commands that
//! match what's typed so far, narrowing with every key. ↑ and ↓ choose, Tab
//! completes, Enter runs, Esc closes. This file is the pure part; the editor
//! draws it.

use super::style::{cut, fitted, rendered, span, text_width, width, Line, Style};

#[derive(Clone, PartialEq, Debug)]
pub struct Command {
    pub name: String,      // "/model"
    pub arguments: String, // "[name]"
    pub about: String,
}

/// Help rows ("/model [name]", "…") → menu commands.
pub fn commands(help: &[(&str, &str)]) -> Vec<Command> {
    help.iter()
        .map(|(usage, about)| {
            let (name, arguments) = usage.split_once(' ').unwrap_or((usage, ""));
            Command { name: name.to_string(), arguments: arguments.to_string(), about: about.to_string() }
        })
        .collect()
}

/// Pure — unit-tested. A command for each skill, after the chat's own:
/// "/sdd-plan [request]" for the skill "sdd-plan", "/ios-app" for "iOS app".
/// A skill whose command would be one of the chat's own (`known`), or
/// another skill's, gets none: it is still loaded by name.
pub fn skill_commands(skills: &[(String, String)], known: &[&str]) -> Vec<(Command, String)> {
    let mut out: Vec<(Command, String)> = Vec::new();
    for (name, description) in skills {
        let command = format!("/{}", rak::skills::save::slug(name));
        if known.contains(&command.as_str()) || out.iter().any(|(c, _)| c.name == command) {
            continue;
        }
        let about = format!("skill: {description}");
        out.push((Command { name: command, arguments: "[request]".to_string(), about }, name.clone()));
    }
    out
}

/// Pure — unit-tested. What the agent is asked when a skill's command is run.
pub fn skill_request(skill: &str, request: &str) -> String {
    let lead = format!("Use the skill \"{skill}\": load it with use_skill and follow it");
    match request.trim() {
        "" => format!("{lead}."),
        request => format!("{lead} for this request:\n\n{request}"),
    }
}

/// The commands to offer for what's typed. Empty unless the line is a "/word"
/// still being typed (no space yet). Names that start with the text come
/// first, then names that merely contain it.
pub fn matches(typed: &str, commands: &[Command]) -> Vec<Command> {
    if !typed.starts_with('/') || typed.contains(char::is_whitespace) {
        return Vec::new();
    }
    let needle = typed.to_lowercase();
    let mut out: Vec<Command> = commands.iter().filter(|c| c.name.starts_with(&needle)).cloned().collect();
    if needle.len() > 1 {
        let inner = &needle[1..];
        out.extend(commands.iter().filter(|c| !c.name.starts_with(&needle) && c.name[1..].contains(inner)).cloned());
    }
    out
}

/// What Enter runs: the line as typed when its command exists (`known` has
/// every name and alias), otherwise the first match's name in its place —
/// "/mo kimi" runs "/model kimi".
pub fn resolve(line: &str, commands: &[Command], known: &[&str]) -> String {
    if !line.starts_with('/') {
        return line.to_string();
    }
    let (name, rest) = match line.split_once(' ') {
        Some((name, rest)) => (name, Some(rest)),
        None => (line, None),
    };
    let lower = name.to_lowercase();
    if known.contains(&lower.as_str()) {
        return line.to_string();
    }
    match (matches(&lower, commands).first(), rest) {
        (Some(first), Some(rest)) => format!("{} {rest}", first.name),
        (Some(first), None) => first.name.clone(),
        (None, _) => line.to_string(),
    }
}

/// The most rows the menu takes on a tall terminal: every command at once,
/// the selected one's help under them and the keys, with room for a few more.
pub const MAX_ROWS: usize = 30;

/// What the last row says, after "… N more" when some aren't shown.
const KEYS: &str = "↑↓ choose · Tab completes · Enter runs · Esc closes";

/// The menu's rows for a terminal `cols` wide, the `selected` match marked.
/// At most `max_rows`: the commands, then up to two lines more about the
/// selected one (its fuller help, or its whole hint when the row cut it),
/// then the keys. When not every match fits, the rows shown move to keep the
/// selected one in view and the last row says how many aren't shown.
pub fn rows(matches: &[Command], selected: usize, cols: usize, max_rows: usize, color: bool) -> Vec<String> {
    if matches.is_empty() || cols <= 20 {
        return Vec::new();
    }
    let label = |c: &Command| c.name.chars().count() + if c.arguments.is_empty() { 0 } else { c.arguments.chars().count() + 1 };
    let line_for = |command: &Command, marked: bool, name_width: usize| -> Line {
        let mut line: Line = vec![
            span(if marked { "❯ " } else { "  " }, &[Style::C45, Style::Bold]),
            span(command.name.as_str(), if marked { &[Style::C45, Style::Bold] } else { &[Style::C45] }),
        ];
        if !command.arguments.is_empty() {
            line.push(span(format!(" {}", command.arguments), &[Style::Dim]));
        }
        line.push(span(" ".repeat((2 + name_width).saturating_sub(width(&line) - 2)), &[]));
        line.push(span(command.about.as_str(), if marked { &[] } else { &[Style::Dim] }));
        line
    };

    // The selected command's help, worked out first: its lines take room.
    let chosen = &matches[selected.min(matches.len() - 1)];
    let cut_off = width(&line_for(chosen, true, label(chosen))) > cols - 1;
    let more = super::commands::more(&chosen.name);
    let detail = match (cut_off, more) {
        (true, Some(more)) => format!("{} · {more}", chosen.about),
        (true, None) => chosen.about.clone(),
        (false, Some(more)) => more.to_string(),
        (false, None) => String::new(),
    };
    let detail_rows = wrapped(&detail, cols - 1 - 4, 2.min(max_rows.saturating_sub(2)));

    let room = max_rows.saturating_sub(1 + detail_rows.len()).max(1);
    let size = matches.len().min(room);
    let start = (selected + 1).saturating_sub(size).min(matches.len() - size);
    let shown = &matches[start..start + size];
    let name_width = shown.iter().map(label).max().unwrap_or(0);
    let fit = |line: Line| if width(&line) > cols - 1 { fitted(&line, cols - 1) } else { line };
    let mut out: Vec<String> = shown
        .iter()
        .enumerate()
        // One column short of the edge, so a full row never wraps.
        .map(|(i, command)| rendered(&fit(line_for(command, start + i == selected, name_width)), color))
        .collect();
    for (i, text) in detail_rows.into_iter().enumerate() {
        let lead = if i == 0 { "  ↳ " } else { "    " };
        out.push(rendered(&fit(vec![span(lead, &[Style::C45]), span(text, &[])]), color));
    }
    let keys = match matches.len() - size {
        0 => format!("  {KEYS}"),
        hidden => format!("  … {hidden} more · {KEYS}"),
    };
    out.push(rendered(&fit(vec![span(keys, &[Style::Dim])]), color));
    out
}

/// Pure — unit-tested. `text` in at most `lines` lines of `columns`, broken
/// between words; what doesn't fit ends the last line with "…".
pub fn wrapped(text: &str, columns: usize, lines: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut words = text.split_whitespace().peekable();
    while out.len() < lines && words.peek().is_some() {
        let mut line = String::new();
        while let Some(word) = words.peek() {
            let needed = text_width(word) + if line.is_empty() { 0 } else { 1 };
            if !line.is_empty() && text_width(&line) + needed > columns {
                break;
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
            words.next();
        }
        out.push(line);
    }
    if words.peek().is_some() {
        if let Some(last) = out.last_mut() {
            *last = format!("{}…", cut(last, columns.saturating_sub(1)).trim_end_matches('…'));
        }
    }
    out
}

/// The selection after an arrow key: down is +1, up is −1, wrapping.
pub fn moved(selected: usize, step: isize, count: usize) -> usize {
    if count == 0 {
        return 0;
    }
    (selected as isize + step).rem_euclid(count as isize) as usize
}

#[cfg(test)]
mod tests {
    #[test]
    fn each_skill_is_a_command_unless_the_name_is_taken() {
        let skills = [
            ("sdd-plan".to_string(), "SDD step 3.".to_string()),
            ("iOS app".to_string(), "Build an app.".to_string()),
            ("Help".to_string(), "Clashes with /help.".to_string()),
            ("ios_app".to_string(), "Same command as iOS app.".to_string()),
        ];
        let commands = super::skill_commands(&skills, crate::cli::commands::KNOWN);
        let names: Vec<(&str, &str)> = commands.iter().map(|(c, skill)| (c.name.as_str(), skill.as_str())).collect();
        assert_eq!(names, [("/sdd-plan", "sdd-plan"), ("/ios-app", "iOS app")]);
        assert_eq!((commands[0].0.arguments.as_str(), commands[0].0.about.as_str()), ("[request]", "skill: SDD step 3."));
        // In the menu with the chat's own commands, and found as typed.
        let mut all = super::commands(crate::cli::commands::HELP);
        all.extend(commands.iter().map(|(c, _)| c.clone()));
        assert_eq!(super::matches("/sdd", &all)[0].name, "/sdd-plan");
        let mut known: Vec<&str> = crate::cli::commands::KNOWN.to_vec();
        known.extend(commands.iter().map(|(c, _)| c.name.as_str()));
        assert_eq!(super::resolve("/sdd add login", &all, &known), "/sdd-plan add login");
        assert_eq!(super::resolve("/sdd-plan add login", &all, &known), "/sdd-plan add login");
        assert_eq!(super::resolve("/skills", &all, &known), "/skills", "a chat command is never taken over");
    }

    #[test]
    fn a_skill_s_command_asks_for_the_skill_by_name() {
        assert_eq!(super::skill_request("sdd-plan", "  "), "Use the skill \"sdd-plan\": load it with use_skill and follow it.");
        assert_eq!(
            super::skill_request("iOS app", " a timer app "),
            "Use the skill \"iOS app\": load it with use_skill and follow it for this request:\n\na timer app"
        );
    }

    use super::*;
    use crate::cli::commands::{HELP, KNOWN};
    use crate::cli::style::text_width;

    fn all() -> Vec<Command> {
        commands(HELP)
    }

    fn names(list: &[Command]) -> Vec<&str> {
        list.iter().map(|c| c.name.as_str()).collect()
    }

    #[test]
    fn help_rows_become_commands() {
        let c = &all()[0];
        assert_eq!((c.name.as_str(), c.arguments.as_str()), ("/model", "[name]"));
        assert_eq!(all().iter().find(|c| c.name == "/tools").unwrap().arguments, "");
    }

    #[test]
    fn a_slash_offers_everything_and_typing_narrows_it() {
        assert_eq!(matches("/", &all()).len(), HELP.len());
        // "/remote" contains "mo": it comes after the names that start with it.
        assert_eq!(names(&matches("/mo", &all())), ["/model", "/models", "/remote"]);
        assert_eq!(names(&matches("/MO", &all())), ["/model", "/models", "/remote"]);
        // Names that start with the text come before names that contain it.
        assert_eq!(
            names(&matches("/e", &all())),
            [
                "/effort",
                "/engines",
                "/exit",
                "/model",
                "/models",
                "/provider",
                "/keys",
                "/settings",
                "/resume",
                "/notes",
                "/me",
                "/yes",
                "/usage",
                "/helpers",
                "/remote",
                "/clear",
                "/help"
            ]
        );
    }

    #[test]
    fn no_menu_for_ordinary_text_or_once_arguments_begin() {
        assert!(matches("hello", &all()).is_empty());
        assert!(matches("/model kimi", &all()).is_empty());
        assert!(matches("/zzz", &all()).is_empty());
        assert!(matches("", &all()).is_empty());
    }

    #[test]
    fn enter_runs_the_first_match_but_leaves_known_names_alone() {
        let c = all();
        assert_eq!(resolve("/mo", &c, KNOWN), "/model");
        assert_eq!(resolve("/mo kimi", &c, KNOWN), "/model kimi");
        assert_eq!(resolve("/m", &c, KNOWN), "/m"); // an alias
        assert_eq!(resolve("/q", &c, KNOWN), "/q");
        assert_eq!(resolve("/zzz", &c, KNOWN), "/zzz");
        assert_eq!(resolve("fix /mo", &c, KNOWN), "fix /mo");
    }

    #[test]
    fn rows_mark_the_selection_and_never_reach_the_edge() {
        let m = matches("/", &all());
        for cols in [30, 60, 80, 100] {
            let r = rows(&m, 1, cols, MAX_ROWS, false);
            assert!(r[1].starts_with("❯ /models"));
            assert!(r[0].starts_with("  /model"));
            assert!(r.iter().all(|row| text_width(row) < cols), "a row reached the edge at {cols}");
            assert!(r.last().unwrap().contains("↑↓ choose"), "the keys are always shown");
        }
        // At 80 columns every hint is whole, and every command fits.
        let r = rows(&m, 7, 80, MAX_ROWS, false);
        assert!(r.iter().all(|row| !row.contains('…') || row.contains("↳") || row.starts_with("    ")));
        assert!(r.iter().filter(|row| row.starts_with("  /") || row.starts_with("❯ /")).count() == m.len());
        assert!(rows(&m, 0, 10, 16, false).is_empty());
        assert!(rows(&[], 0, 80, 16, false).is_empty());
    }

    #[test]
    fn the_selected_command_shows_its_fuller_help_under_the_menu() {
        let m = matches("/mc", &all());
        let r = rows(&m, 0, 100, MAX_ROWS, false);
        assert_eq!(r.len(), 4, "the command, its help in two lines, the keys");
        assert!(r[1].starts_with("  ↳ /mcp add canva"));
        assert!(r[2].starts_with("    "));
        // Narrow: the hint is cut in the row, so it comes first in the help.
        let r = rows(&m, 0, 30, MAX_ROWS, false);
        assert!(r[0].ends_with('…'));
        assert!(r[1].starts_with("  ↳ the MCP servers and their") && r[2].contains("/mcp add"), "{r:?}");
        assert!(r.iter().all(|row| text_width(row) < 30));
        // Nothing more to say: no help line.
        let m = matches("/models", &all());
        assert_eq!(rows(&m, 0, 80, MAX_ROWS, false).len(), 2);
        // A skill's long description, cut in its row, is shown whole below.
        let skill = Command { name: "/write-docs".into(), arguments: "[request]".into(), about: format!("skill: {}", "word ".repeat(30)) };
        let r = rows(&[skill], 0, 80, MAX_ROWS, false);
        assert!(r[1].starts_with("  ↳ skill: word"));
        assert!(r[2].starts_with("    word"));
    }

    #[test]
    fn help_wraps_between_words_and_marks_what_is_left_out() {
        assert_eq!(wrapped("one two three", 7, 2), ["one two", "three"]);
        assert_eq!(wrapped("one two three four", 7, 2), ["one two", "three…"]);
        assert_eq!(wrapped("", 10, 2), Vec::<String>::new());
        assert_eq!(wrapped("anything", 10, 0), Vec::<String>::new());
    }

    #[test]
    fn a_long_list_scrolls_to_keep_the_selection_in_view() {
        let m = matches("/", &all());
        // /models has no more to say: three commands, then the keys.
        let r = rows(&m, 1, 80, 4, false);
        assert_eq!(r.len(), 4);
        assert!(r[3].contains(&format!("{} more", m.len() - 3)));
        let last = m.len() - 1;
        let r = rows(&m, last, 80, 6, false);
        assert_eq!(r.len(), 6);
        assert!(r[3].starts_with(&format!("❯ {}", m[last].name)), "{r:?}");
        assert!(r[4].starts_with("  ↳ Also /quit"));
    }

    #[test]
    fn arrows_wrap_around() {
        assert_eq!(moved(0, -1, 5), 4);
        assert_eq!(moved(4, 1, 5), 0);
        assert_eq!(moved(2, 1, 5), 3);
        assert_eq!(moved(0, 1, 0), 0);
    }
}
