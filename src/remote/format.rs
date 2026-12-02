//! An answer for Telegram: its Markdown as Telegram's small HTML subset, in
//! messages under Telegram's 4,096-character limit.
//!
//! Only what reads well on a phone is kept: code blocks, inline code, bold
//! and links. Everything else is text, escaped. Splitting happens on the
//! Markdown, at blank lines or line ends, never inside a code block: a code
//! block too long for one message is closed and opened again.

/// Characters of Markdown per message: under 4,096 with room for the HTML
/// that escaping and tags add.
pub const PART: usize = 3_000;

/// Pure — unit-tested. `text` with `&`, `<` and `>` escaped.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Pure — unit-tested. HTML as plain text: tags dropped, escapes undone.
pub fn plain(html: &str) -> String {
    let mut out = String::new();
    let mut in_tag = false;
    for c in html.chars() {
        match c {
            '<' => in_tag = true,
            '>' if in_tag => in_tag = false,
            _ if !in_tag => out.push(c),
            _ => {}
        }
    }
    out.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&amp;", "&")
}

/// Pure — unit-tested. Markdown as Telegram HTML.
pub fn to_html(markdown: &str) -> String {
    let mut out = String::new();
    let mut code: Option<Vec<&str>> = None;
    for line in markdown.split('\n') {
        let fence = line.trim_start().starts_with("```");
        match (&mut code, fence) {
            (None, true) => code = Some(Vec::new()),
            (Some(lines), true) => {
                out.push_str(&format!("<pre>{}</pre>\n", escape(&lines.join("\n"))));
                code = None;
            }
            (Some(lines), false) => lines.push(line),
            (None, false) => {
                out.push_str(&inline(line.trim_start_matches('#').trim_start_matches(' ').trim_end()));
                out.push('\n');
            }
        }
    }
    // A block never closed is still shown as code.
    if let Some(lines) = code {
        out.push_str(&format!("<pre>{}</pre>\n", escape(&lines.join("\n"))));
    }
    out.trim_end().to_string()
}

/// One line's inline Markdown: `code`, **bold** and [text](https://…).
fn inline(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('`') {
            if let Some(end) = after.find('`') {
                out.push_str(&format!("<code>{}</code>", escape(&after[..end])));
                rest = &after[end + 1..];
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix("**") {
            if let Some(end) = after.find("**").filter(|end| *end > 0) {
                out.push_str(&format!("<b>{}</b>", inline(&after[..end])));
                rest = &after[end + 2..];
                continue;
            }
        }
        if let Some(after) = rest.strip_prefix('[') {
            if let Some((text, tail)) = after.split_once("](") {
                if let Some((url, tail)) = tail.split_once(')') {
                    if (url.starts_with("https://") || url.starts_with("http://"))
                        && !url.contains(['"', ' ', '<', '>'])
                        && !text.contains('[')
                    {
                        out.push_str(&format!("<a href=\"{}\">{}</a>", escape(url), escape(text)));
                        rest = tail;
                        continue;
                    }
                }
            }
        }
        let next = rest.char_indices().skip(1).find(|(_, c)| matches!(c, '`' | '*' | '[')).map_or(rest.len(), |(i, _)| i);
        out.push_str(&escape(&rest[..next]));
        rest = &rest[next..];
    }
    out
}

/// Pure — unit-tested. Markdown in parts of at most about `limit`
/// characters, cut at blank lines, else at line ends; a code block cut in
/// two is closed and opened again, so each part reads on its own.
pub fn split(markdown: &str, limit: usize) -> Vec<String> {
    let mut parts: Vec<String> = Vec::new();
    let mut part = String::new();
    let mut fence: Option<String> = None;
    let flush = |part: &mut String, parts: &mut Vec<String>, fence: &Option<String>| {
        if let Some(open) = fence {
            part.push_str("```\n");
            let text = std::mem::take(part);
            parts.push(text.trim_end().to_string());
            part.push_str(open);
            part.push('\n');
        } else if !part.trim().is_empty() {
            parts.push(std::mem::take(part).trim_end().to_string());
        } else {
            part.clear();
        }
    };
    for line in markdown.split('\n') {
        // A line longer than a whole part is cut where it must be.
        let mut pieces: Vec<String> = Vec::new();
        let chars: Vec<char> = line.chars().collect();
        if chars.len() > limit {
            pieces.extend(chars.chunks(limit).map(|c| c.iter().collect()));
        } else {
            pieces.push(line.to_string());
        }
        for piece in pieces {
            if part.chars().count() + piece.chars().count() + 1 > limit && !part.trim().is_empty() {
                flush(&mut part, &mut parts, &fence);
            }
            if piece.trim_start().starts_with("```") {
                fence = if fence.is_some() { None } else { Some(piece.trim().to_string()) };
            }
            part.push_str(&piece);
            part.push('\n');
            // A blank line outside code, past half a part: a good place to stop.
            if piece.trim().is_empty() && fence.is_none() && part.chars().count() > limit / 2 {
                flush(&mut part, &mut parts, &fence);
            }
        }
    }
    if !part.trim().is_empty() && part.trim() != fence.as_deref().unwrap_or("\u{0}") {
        parts.push(part.trim_end().to_string());
    }
    parts
}

/// Pure — unit-tested. At most `max` lines; the rest counted.
pub fn cut_lines(lines: &[String], max: usize) -> Vec<String> {
    if lines.len() <= max {
        return lines.to_vec();
    }
    let mut kept = lines[..max].to_vec();
    kept.push(format!("… {} more lines: see the computer", lines.len() - max));
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markdown_becomes_the_html_telegram_reads_and_anything_else_is_escaped() {
        assert_eq!(to_html("## Done\nAll **3** tests pass in `calc.py`."), "Done\nAll <b>3</b> tests pass in <code>calc.py</code>.");
        assert_eq!(to_html("```python\nif a < b and c:\n    x = 1\n```"), "<pre>if a &lt; b and c:\n    x = 1</pre>");
        assert_eq!(
            to_html("See [the docs](https://example.com/a?b=1&c=2)."),
            "See <a href=\"https://example.com/a?b=1&amp;c=2\">the docs</a>."
        );
        // A link that isn't plain http(s) stays text.
        assert_eq!(to_html("[x](javascript:alert(1))"), "[x](javascript:alert(1))");
        assert_eq!(to_html("a < b & *c*"), "a &lt; b &amp; *c*");
        assert_eq!(to_html("<script>"), "&lt;script&gt;");
        assert_eq!(plain("<b>a</b> &lt;b&gt; &amp;"), "a <b> &");
    }

    #[test]
    fn a_long_answer_is_split_at_line_ends_and_code_blocks_stay_whole_or_are_reopened() {
        let text: String = (0..300).map(|i| format!("line {i}\n")).collect();
        let parts = split(&text, 500);
        assert!(
            parts.len() > 1 && parts.iter().all(|p| p.chars().count() <= 520),
            "{:?}",
            parts.iter().map(|p| p.len()).collect::<Vec<_>>()
        );
        assert_eq!(parts.join("\n").lines().filter(|l| l.starts_with("line")).count(), 300, "nothing lost");

        let code: String = format!("Intro\n\n```rust\n{}```\nAfter", (0..100).map(|i| format!("let x{i} = {i};\n")).collect::<String>());
        let parts = split(&code, 600);
        for part in &parts {
            assert_eq!(part.matches("```").count() % 2, 0, "every part closes its code block: {part}");
        }
        assert!(parts.iter().skip(1).any(|p| p.starts_with("```rust")), "the block is opened again with its language");
        assert_eq!(split("short", 600), vec!["short"]);
        assert!(split("", 600).is_empty());
        // One very long line is cut where it must be.
        assert!(split(&"x".repeat(1500), 600).iter().all(|p| p.chars().count() <= 600));
    }

    #[test]
    fn long_lists_are_cut_with_the_rest_counted() {
        let lines: Vec<String> = (0..50).map(|i| i.to_string()).collect();
        let cut = cut_lines(&lines, 30);
        assert_eq!((cut.len(), cut[30].as_str()), (31, "… 20 more lines: see the computer"));
        assert_eq!(cut_lines(&lines[..3], 30).len(), 3);
    }
}
