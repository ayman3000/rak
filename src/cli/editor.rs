//! The prompt's line editor: arrow keys, history saved between runs, pasted
//! text kept whole, and the "/" menu drawn under the line.
//!
//! The pure parts (reading a key from bytes, the line being edited, what to
//! draw) are separate from the part that touches the terminal, and tested.

use super::menu::{self, Command};
use super::style::{char_width, cut, paint, Style};
use super::term;
use std::io::Write;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Key {
    Char(char),
    Enter,
    Tab,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    WordLeft,
    WordRight,
    Esc,
    CtrlC,
    CtrlD,
    KillToStart,
    KillToEnd,
    KillWord,
    PasteStart,
    PasteEnd,
    /// Ctrl+V or Alt+V: an image from the clipboard.
    PasteImage,
    /// Ctrl-R: search the history.
    Search,
    /// Something this editor has no use for.
    Other,
    /// The keyboard is gone.
    Eof,
}

/// Pure — unit-tested. Reads one key. `next(None)` waits for a byte;
/// `next(Some(ms))` gives up after that long — an arrow key's bytes arrive
/// together, a person's next key doesn't come that fast.
pub fn read_key(next: &mut dyn FnMut(Option<i32>) -> Option<u8>) -> Key {
    let Some(first) = next(None) else { return Key::Eof };
    match first {
        b'\r' | b'\n' => Key::Enter,
        b'\t' => Key::Tab,
        127 | 8 => Key::Backspace,
        1 => Key::Home,
        2 => Key::Left,
        3 => Key::CtrlC,
        4 => Key::CtrlD,
        5 => Key::End,
        6 => Key::Right,
        11 => Key::KillToEnd,
        14 => Key::Down,
        16 => Key::Up,
        18 => Key::Search,
        21 => Key::KillToStart,
        22 => Key::PasteImage,
        23 => Key::KillWord,
        27 => after_escape(next),
        0..=31 => Key::Other,
        _ => {
            let extra = match first {
                b if b & 0xE0 == 0xC0 => 1,
                b if b & 0xF0 == 0xE0 => 2,
                b if b & 0xF8 == 0xF0 => 3,
                _ => 0,
            };
            let mut bytes = vec![first];
            for _ in 0..extra {
                match next(Some(50)) {
                    Some(b) => bytes.push(b),
                    None => return Key::Other,
                }
            }
            match std::str::from_utf8(&bytes).ok().and_then(|s| s.chars().next()) {
                Some(c) => Key::Char(c),
                None => Key::Other,
            }
        }
    }
}

fn after_escape(next: &mut dyn FnMut(Option<i32>) -> Option<u8>) -> Key {
    let Some(second) = next(Some(40)) else { return Key::Esc };
    let letter = |b: u8| match b {
        b'A' => Key::Up,
        b'B' => Key::Down,
        b'C' => Key::Right,
        b'D' => Key::Left,
        b'H' => Key::Home,
        b'F' => Key::End,
        _ => Key::Other,
    };
    match second {
        b'[' => {
            // ESC [ parameters final-byte
            let mut parameters = String::new();
            let last = loop {
                match next(Some(40)) {
                    Some(b @ 0x40..=0x7E) => break b,
                    Some(b) if parameters.len() < 16 => parameters.push(b as char),
                    _ => return Key::Other,
                }
            };
            match (parameters.as_str(), last) {
                ("", b) => letter(b),
                ("3", b'~') => Key::Delete,
                ("1" | "7", b'~') => Key::Home,
                ("4" | "8", b'~') => Key::End,
                ("200", b'~') => Key::PasteStart,
                ("201", b'~') => Key::PasteEnd,
                // Ctrl or Alt with an arrow: by word.
                (p, b'C') if p.starts_with("1;") => Key::WordRight,
                (p, b'D') if p.starts_with("1;") => Key::WordLeft,
                _ => Key::Other,
            }
        }
        b'O' => next(Some(40)).map(letter).unwrap_or(Key::Other),
        b'b' => Key::WordLeft,
        b'f' => Key::WordRight,
        b'v' => Key::PasteImage,
        127 => Key::KillWord,
        _ => Key::Other,
    }
}

/// Pure — unit-tested. The line as sent: each `[image N]` that stands for a
/// pasted image becomes `[image: PATH]`, which the request reads (vision.rs).
/// The line shows the short form; numbers with no pasted image stay as typed.
pub fn expand_pasted(text: &str, pasted: &[String]) -> String {
    let mut out = text.to_string();
    // Highest first, so "[image 1]" never matches inside "[image 12]".
    for (i, path) in pasted.iter().enumerate().rev() {
        out = out.replace(&format!("[image {}]", i + 1), &format!("[image: {path}]"));
    }
    out
}

/// The line being edited.
#[derive(Default, Debug, PartialEq)]
pub struct Buffer {
    pub chars: Vec<char>,
    pub cursor: usize,
}

impl Buffer {
    pub fn text(&self) -> String {
        self.chars.iter().collect()
    }
    pub fn set(&mut self, text: &str) {
        self.chars = text.chars().collect();
        self.cursor = self.chars.len();
    }
    pub fn at_end(&self) -> bool {
        self.cursor == self.chars.len()
    }
    pub fn insert(&mut self, c: char) {
        self.chars.insert(self.cursor, c);
        self.cursor += 1;
    }
    pub fn backspace(&mut self) {
        if self.cursor > 0 {
            self.cursor -= 1;
            self.chars.remove(self.cursor);
        }
    }
    pub fn delete(&mut self) {
        if self.cursor < self.chars.len() {
            self.chars.remove(self.cursor);
        }
    }
    pub fn left(&mut self) {
        self.cursor = self.cursor.saturating_sub(1);
    }
    pub fn right(&mut self) {
        self.cursor = (self.cursor + 1).min(self.chars.len());
    }
    fn word_start(&self) -> usize {
        let mut i = self.cursor;
        while i > 0 && self.chars[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !self.chars[i - 1].is_whitespace() {
            i -= 1;
        }
        i
    }
    pub fn word_left(&mut self) {
        self.cursor = self.word_start();
    }
    pub fn word_right(&mut self) {
        let mut i = self.cursor;
        while i < self.chars.len() && self.chars[i].is_whitespace() {
            i += 1;
        }
        while i < self.chars.len() && !self.chars[i].is_whitespace() {
            i += 1;
        }
        self.cursor = i;
    }
    pub fn kill_word(&mut self) {
        let start = self.word_start();
        self.chars.drain(start..self.cursor);
        self.cursor = start;
    }
    pub fn kill_to_start(&mut self) {
        self.chars.drain(..self.cursor);
        self.cursor = 0;
    }
    pub fn kill_to_end(&mut self) {
        self.chars.truncate(self.cursor);
    }
}

/// How a character of the line looks on screen: a pasted line break is shown
/// as ⏎, so the line stays one line while it is edited.
fn shown(c: char) -> char {
    match c {
        '\n' => '⏎',
        '\t' => ' ',
        c if c.is_control() => ' ',
        c => c,
    }
}

/// Pure — unit-tested. The bytes that redraw the prompt line, the menu rows
/// under it, and put the cursor where it belongs. `previous_row` is the
/// screen row the cursor was left on by the last draw, counted from the
/// prompt's first row. Returns the bytes and the row the cursor is on now.
///
/// Everything from the prompt down is cleared and written again; moves are
/// relative, so it works wherever on the screen the prompt is, and when the
/// screen scrolls to make room.
pub fn frame(
    prompt: &str,
    prompt_width: usize,
    buffer: &Buffer,
    bold: bool,
    menu_rows: &[String],
    cols: usize,
    previous_row: usize,
) -> (String, usize) {
    let cols = cols.max(2);
    let mut out = String::new();
    if previous_row > 0 {
        out.push_str(&format!("\x1b[{previous_row}A"));
    }
    out.push_str("\r\x1b[J");
    out.push_str(prompt);
    let text: String = buffer.chars.iter().map(|c| shown(*c)).collect();
    out.push_str(&if bold { format!("\x1b[1m{text}\x1b[0m") } else { text });

    let columns = |chars: &[char]| -> usize { chars.iter().map(|c| char_width(shown(*c))).sum() };
    let total = prompt_width + columns(&buffer.chars);
    // A line that ends exactly at the edge leaves the cursor waiting there;
    // move it to the next row so the rows below are counted the same way.
    if total > 0 && total.is_multiple_of(cols) {
        out.push_str("\r\n");
    }
    let mut end_row = total / cols;
    for row in menu_rows {
        out.push_str("\r\n");
        out.push_str(row);
        end_row += 1;
    }
    let at = prompt_width + columns(&buffer.chars[..buffer.cursor]);
    let (row, column) = (at / cols, at % cols);
    if end_row > row {
        out.push_str(&format!("\x1b[{}A", end_row - row));
    }
    out.push('\r');
    if column > 0 {
        out.push_str(&format!("\x1b[{column}C"));
    }
    (out, row)
}

/// Pure — unit-tested. For Ctrl-R: the newest history entry before `before`
/// that contains `query` (any case) and isn't `skip` (the one shown now,
/// when Ctrl-R is pressed again for an older one).
pub fn find_in_history(history: &[String], query: &str, before: usize, skip: Option<&str>) -> Option<usize> {
    let query = query.to_lowercase();
    (0..before.min(history.len())).rev().find(|&i| history[i].to_lowercase().contains(&query) && Some(history[i].as_str()) != skip)
}

/// Ctrl-R's state while searching.
struct Search {
    query: String,
    /// The entry shown: the last one that matched.
    found: Option<usize>,
    /// Nothing matches what is typed now (the last match stays shown).
    missing: bool,
    /// The line as it was, for Esc.
    draft: String,
}

/// The history file's form: one entry per line, line breaks written as \n.
pub fn encode_entry(entry: &str) -> String {
    entry.replace('\\', "\\\\").replace('\n', "\\n")
}

pub fn decode_entry(line: &str) -> String {
    let mut out = String::new();
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some(other) => out.push(other),
            None => out.push(c),
        }
    }
    out
}

const HISTORY_KEPT: usize = 1000;

/// What the chat's background helpers have to say at the prompt.
pub struct News {
    /// Ended helpers wait to be reported.
    pub waiting: bool,
    /// A line to show above the prompt, once ("● helper 1 finished, …").
    pub note: Option<String>,
    /// The footer changed (a helper started or ended).
    pub redraw: bool,
}

#[derive(Debug, PartialEq)]
enum NewsAction {
    Deliver,
    Note,
    Nothing,
}

/// Pure — unit-tested. Ended helpers are reported by themselves only on an
/// empty line nobody is busy in; otherwise they go with the next request.
fn on_news(waiting: bool, line_empty: bool, busy: bool) -> NewsAction {
    match (waiting, line_empty && !busy) {
        (true, true) => NewsAction::Deliver,
        (true, false) => NewsAction::Note,
        _ => NewsAction::Nothing,
    }
}

/// Pure — unit-tested. Clears the drawn prompt (the cursor is `row` rows
/// into it), writes `note` (already painted) on its own line; the prompt is
/// drawn under it next.
pub fn note_above(note: &str, row: usize) -> String {
    let up = if row > 0 { format!("\x1b[{row}A") } else { String::new() };
    format!("{up}\r\x1b[J{note}\r\n")
}

/// Rows under the line being typed, given the screen's width and whether a
/// guess is shown.
pub type Footer = Box<dyn Fn(usize, bool) -> Vec<String>>;

pub struct Editor {
    history: Vec<String>,
    history_file: Option<PathBuf>,
    commands: Vec<Command>,
    color: bool,
    /// Text the next line starts with (a skill picked from /skills), for the
    /// person to finish and send.
    starts_with: Option<String>,
    /// Asked while the prompt waits for a key: a line from elsewhere (the
    /// phone, with /remote) is taken as if typed.
    wake: Option<Box<dyn FnMut() -> Option<String>>>,
    /// Rows drawn under the line while it is typed (a rule and a hint), given
    /// the screen's width; gone once the line is entered.
    footer: Option<Footer>,
    /// The next request, guessed in the background: shown dim in the empty
    /// line, taken with Tab (or →).
    ghost: Option<Arc<Mutex<rak::suggest::Suggestion>>>,
    /// Asked while the prompt waits for a key: the chat's background helpers.
    news: Option<Box<dyn FnMut() -> News>>,
    /// read_line ended (with an empty line) so ended helpers are reported.
    deliver: bool,
}

impl Editor {
    pub fn new(history_file: Option<PathBuf>, commands: Vec<Command>, color: bool) -> Editor {
        let history = history_file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|text| text.lines().filter(|l| !l.is_empty()).map(decode_entry).collect())
            .unwrap_or_default();
        Editor {
            history,
            history_file,
            commands,
            color,
            starts_with: None,
            wake: None,
            footer: None,
            ghost: None,
            news: None,
            deliver: false,
        }
    }

    /// The next line read begins with this text, the cursor after it.
    pub fn start_with(&mut self, text: &str) {
        self.starts_with = Some(text.to_string());
    }

    /// What the prompt asks while it waits for a key (None: nothing).
    pub fn set_wake(&mut self, wake: Option<Box<dyn FnMut() -> Option<String>>>) {
        self.wake = wake;
    }

    /// The rows under the line being typed from here on (None: nothing),
    /// given the screen's width and whether a guess is shown.
    pub fn set_footer(&mut self, footer: Option<Footer>) {
        self.footer = footer;
    }

    /// The chat's background helpers (main prompt only).
    pub fn set_news(&mut self, news: Option<Box<dyn FnMut() -> News>>) {
        self.news = news;
    }

    /// True once after read_line ended to report ended helpers (it returned an empty line).
    pub fn take_deliver(&mut self) -> bool {
        std::mem::take(&mut self.deliver)
    }

    /// Where the guessed next request comes from (None: no guesses).
    pub fn set_ghost(&mut self, ghost: Option<Arc<Mutex<rak::suggest::Suggestion>>>) {
        self.ghost = ghost;
    }

    fn ghost_now(&self) -> (Option<String>, bool) {
        self.ghost.as_ref().and_then(|g| g.lock().ok().map(|g| (g.text.clone(), g.pending))).unwrap_or_default()
    }

    /// The "/" menu's commands from here on (the skills come and go in a chat).
    pub fn set_commands(&mut self, commands: Vec<Command>) {
        self.commands = commands;
    }

    fn remember(&mut self, line: &str) {
        if line.trim().is_empty() || self.history.last().map(String::as_str) == Some(line) {
            return;
        }
        self.history.push(line.to_string());
        if self.history.len() > HISTORY_KEPT {
            let extra = self.history.len() - HISTORY_KEPT;
            self.history.drain(..extra);
        }
        if let Some(file) = &self.history_file {
            if let Some(folder) = file.parent() {
                let _ = std::fs::create_dir_all(folder);
            }
            let text: String = self.history.iter().map(|e| encode_entry(e) + "\n").collect();
            let _ = std::fs::write(file, text);
        }
    }

    /// One line from the person. None at end of input (Ctrl-D on an empty
    /// line). `with_menu` shows the "/" menu; `plain_prompt` is the prompt's
    /// text, `styled_prompt` the same with colour.
    pub fn read_line(&mut self, plain_prompt: &str, style: Style, with_menu: bool) -> Option<String> {
        let prompt = paint(self.color, style, plain_prompt);
        self.deliver = false;
        let Some(raw) = term::Raw::enter() else {
            return self.read_plain(&prompt);
        };
        let prompt_width = plain_prompt.chars().map(char_width).sum();
        let mut out = std::io::stdout();
        let _ = out.write_all(b"\x1b[?2004h"); // pasted text arrives marked as a paste

        let mut buffer = Buffer::default();
        if let Some(text) = self.starts_with.take() {
            buffer.set(&text);
        }
        let mut row = 0;
        let mut selected = 0;
        let mut menu_for = String::new();
        // The line Esc closed the menu for; typing anything else brings it back.
        let mut dismissed: Option<String> = None;
        // ↑/↓ went into history: the line is a recalled one and the arrows
        // must keep going through history, so no menu until a key is typed.
        let mut browsing: Option<usize> = None;
        let mut draft = String::new();
        let mut pasting = false;
        // Images pasted into this line with Ctrl+V, shown as [image N].
        let mut pasted: Vec<String> = Vec::new();
        let mut searching: Option<Search> = None;

        let result = loop {
            let text = buffer.text();
            if text != menu_for {
                selected = 0;
                menu_for = text.clone();
            }
            if dismissed.as_deref() != Some(text.as_str()) {
                dismissed = None;
            }
            let matches = if with_menu && dismissed.is_none() && browsing.is_none() && searching.is_none() {
                menu::matches(&text, &self.commands)
            } else {
                Vec::new()
            };
            // While searching, the prompt says what is searched for.
            let (prompt, prompt_width) = match &searching {
                Some(search) => {
                    let missing = if search.missing { ", none found" } else { "" };
                    let plain = format!("(history: {}{missing}) ❯ ", search.query);
                    (paint(self.color, Style::Dim, &plain), plain.chars().map(char_width).sum())
                }
                None => (prompt.clone(), prompt_width),
            };
            selected = selected.min(matches.len().saturating_sub(1));

            // While more input is already waiting (a paste), don't draw every step.
            let (cols, rows) = term::size();
            let waiting = pasting && peek();
            // The guessed next request, in an empty line (in colour only, so
            // it never looks typed). Still coming: the wait below redraws.
            let (guess, guess_pending) =
                if with_menu && self.color && searching.is_none() && !pasting { self.ghost_now() } else { (None, false) };
            let ghost = guess.filter(|_| buffer.chars.is_empty());
            if !waiting {
                let mut under = self.footer.as_ref().map(|footer| footer(cols, ghost.is_some())).unwrap_or_default();
                let room = rows.saturating_sub(4 + under.len()).clamp(3, menu::MAX_ROWS);
                under.extend(menu::rows(&matches, selected, cols, room, self.color));
                // Written after the prompt but not counted in its width, so the
                // cursor stays at the start of the empty line, on the guess.
                let shown = match &ghost {
                    Some(text) => format!("{prompt}{}", paint(true, Style::Dim, &cut(text, cols.saturating_sub(prompt_width + 1)))),
                    None => prompt.clone(),
                };
                let (bytes, now) = frame(&shown, prompt_width, &buffer, false, &under, cols, row);
                row = now;
                let _ = out.write_all(bytes.as_bytes());
                let _ = out.flush();
            }

            // While nothing is typed, a line from the phone may come instead;
            // what was half typed here is kept for the next prompt.
            if self.wake.is_some() || guess_pending || (with_menu && self.news.is_some()) {
                let mut came = None;
                let mut guessed = false;
                let mut deliver = false;
                let mut note: Option<String> = None;
                let mut redraw = false;
                while !wait_for_key(250) {
                    if let Some(text) = self.wake.as_mut().and_then(|wake| wake()) {
                        came = Some(text);
                        break;
                    }
                    if let Some(news) = self.news.as_mut().filter(|_| with_menu) {
                        let news = news();
                        let busy = pasting || searching.is_some() || !matches.is_empty();
                        match on_news(news.waiting, buffer.chars.is_empty(), busy) {
                            NewsAction::Deliver => {
                                deliver = true;
                                break;
                            }
                            NewsAction::Note if news.note.is_some() => {
                                note = news.note;
                                break;
                            }
                            _ if news.redraw => {
                                redraw = true;
                                break;
                            }
                            _ => {}
                        }
                    }
                    if guess_pending && !self.ghost_now().1 {
                        guessed = true;
                        break;
                    }
                }
                if guessed {
                    continue; // drawn again, with the guess
                }
                if deliver {
                    // Left like any other line: the cleanup below runs.
                    self.deliver = true;
                    break Some(String::new());
                }
                if let Some(note) = note {
                    let painted = paint(self.color, Style::Dim, &note);
                    let _ = out.write_all(note_above(&painted, row).as_bytes());
                    row = 0;
                    continue;
                }
                if redraw {
                    continue; // drawn again, with the new footer
                }
                if let Some(text) = came {
                    if !buffer.chars.is_empty() {
                        self.starts_with = Some(buffer.text());
                    }
                    buffer.set(&text);
                    break Some(text);
                }
            }
            let key = read_key(&mut next_byte);
            if pasting {
                match key {
                    Key::PasteEnd => pasting = false,
                    Key::Enter => buffer.insert('\n'),
                    Key::Tab => (0..4).for_each(|_| buffer.insert(' ')),
                    Key::Char(c) => buffer.insert(c),
                    Key::Eof => break None,
                    _ => {}
                }
                continue;
            }
            if let Some(search) = searching.as_mut() {
                let history = &self.history;
                let from_newest = |q: &str| find_in_history(history, q, history.len(), None);
                let mut done = false;
                match key {
                    Key::Char(c) => {
                        search.query.push(c);
                        let hit = from_newest(&search.query);
                        search.missing = hit.is_none();
                        search.found = hit.or(search.found);
                    }
                    Key::Backspace => {
                        search.query.pop();
                        let hit = if search.query.is_empty() { None } else { from_newest(&search.query) };
                        search.missing = hit.is_none() && !search.query.is_empty();
                        search.found = if search.query.is_empty() { None } else { hit.or(search.found) };
                    }
                    Key::Search if !search.missing => {
                        if let Some(at) = search.found {
                            if let Some(older) = find_in_history(history, &search.query, at, Some(&history[at])) {
                                search.found = Some(older);
                            }
                        }
                    }
                    Key::Search => {}
                    Key::Esc | Key::CtrlC => {
                        buffer.set(&search.draft);
                        dismissed = Some(search.draft.clone());
                        searching = None;
                        continue;
                    }
                    Key::Eof => break None,
                    // Enter runs the line found; any other key keeps it to edit.
                    _ => done = true,
                }
                if !done {
                    let shown = search.found.map_or(search.draft.as_str(), |i| history[i].as_str());
                    buffer.set(shown);
                    continue;
                }
                if let Some(i) = search.found {
                    browsing = Some(i);
                    draft = search.draft.clone();
                }
                dismissed = Some(buffer.text());
                searching = None;
                if key == Key::Enter {
                    break Some(expand_pasted(&buffer.text(), &pasted));
                }
            }
            let typing = !matches!(key, Key::Up | Key::Down | Key::Enter | Key::Other);
            match key {
                Key::Search => {
                    searching = Some(Search { query: String::new(), found: None, missing: false, draft: text.clone() });
                }
                Key::Up if !matches.is_empty() => selected = menu::moved(selected, -1, matches.len()),
                Key::Down if !matches.is_empty() => selected = menu::moved(selected, 1, matches.len()),
                Key::Esc if !matches.is_empty() => dismissed = Some(text.clone()),
                Key::Up => {
                    let to = match browsing {
                        None if self.history.is_empty() => None,
                        None => {
                            draft = text.clone();
                            Some(self.history.len() - 1)
                        }
                        Some(i) => Some(i.saturating_sub(1)),
                    };
                    if let Some(i) = to {
                        browsing = Some(i);
                        buffer.set(&self.history[i]);
                    }
                }
                Key::Down => match browsing {
                    Some(i) if i + 1 < self.history.len() => {
                        browsing = Some(i + 1);
                        buffer.set(&self.history[i + 1]);
                    }
                    Some(_) => {
                        browsing = None;
                        buffer.set(&draft);
                        // Back on the person's own line: no menu jumps up at them.
                        dismissed = Some(draft.clone());
                    }
                    None => {}
                },
                Key::Tab | Key::Right if ghost.is_some() => buffer.set(ghost.as_deref().unwrap_or_default()),
                Key::Tab => {
                    // The "/word" becomes the selected command (and a space,
                    // when the command takes arguments).
                    if let Some(command) = matches.get(selected).filter(|_| buffer.at_end()) {
                        let space = if command.arguments.is_empty() { "" } else { " " };
                        buffer.set(&format!("{}{space}", command.name));
                    }
                }
                Key::Enter => {
                    if let Some(command) = matches.get(selected).filter(|_| buffer.at_end()) {
                        buffer.set(&command.name);
                    }
                    break Some(expand_pasted(&buffer.text(), &pasted));
                }
                Key::CtrlD if buffer.chars.is_empty() => break None,
                Key::CtrlD | Key::Delete => buffer.delete(),
                Key::CtrlC => {
                    if buffer.chars.is_empty() {
                        let (bytes, _) = frame(&prompt, prompt_width, &buffer, false, &[], cols, row);
                        let hint = paint(self.color, Style::Dim, "(Ctrl-D or /exit to quit)");
                        let _ = out.write_all(format!("{bytes}\r\n{hint}\r\n").as_bytes());
                        row = 0;
                    } else {
                        buffer.set("");
                    }
                }
                Key::Char(c) => buffer.insert(c),
                Key::Backspace => buffer.backspace(),
                Key::Left => buffer.left(),
                Key::Right => buffer.right(),
                Key::Home => buffer.cursor = 0,
                Key::End => buffer.cursor = buffer.chars.len(),
                Key::WordLeft => buffer.word_left(),
                Key::WordRight => buffer.word_right(),
                Key::KillWord => buffer.kill_word(),
                Key::KillToStart => buffer.kill_to_start(),
                Key::KillToEnd => buffer.kill_to_end(),
                Key::PasteStart => pasting = true,
                Key::PasteImage => match super::clipboard::save_image() {
                    Ok(path) => {
                        pasted.push(path.display().to_string());
                        format!("[image {}] ", pasted.len()).chars().for_each(|c| buffer.insert(c));
                    }
                    Err(why) => {
                        let (bytes, _) = frame(&prompt, prompt_width, &buffer, false, &[], cols, row);
                        let hint = paint(self.color, Style::Dim, &format!("(no image pasted: {why})"));
                        let _ = out.write_all(format!("{bytes}\r\n{hint}\r\n").as_bytes());
                        row = 0;
                    }
                },
                Key::Eof => break None,
                Key::Esc | Key::PasteEnd | Key::Other => {}
            }
            if typing
                && browsing.is_some()
                && !matches!(key, Key::Left | Key::Right | Key::Home | Key::End | Key::WordLeft | Key::WordRight)
            {
                browsing = None; // an edited line is the person's own again
                dismissed = Some(buffer.text());
            }
        };

        // Leave the line as entered, in bold so it stands apart from the
        // answer under it, with the menu gone and the cursor below it.
        buffer.cursor = buffer.chars.len();
        let (cols, _) = term::size();
        let (bytes, _) = frame(&prompt, prompt_width, &buffer, self.color && result.is_some(), &[], cols, row);
        let _ = out.write_all(format!("{bytes}\r\n\x1b[?2004l").as_bytes());
        let _ = out.flush();
        drop(raw);

        if let Some(line) = &result {
            self.remember(line);
        }
        result
    }

    /// Without a terminal to drive (or on a system this editor doesn't know
    /// yet): the prompt, then a line read the ordinary way.
    fn read_plain(&mut self, prompt: &str) -> Option<String> {
        print!("{prompt}");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        match std::io::stdin().read_line(&mut line) {
            Ok(n) if n > 0 => Some(line.trim_end_matches(['\n', '\r']).to_string()),
            _ => None,
        }
    }
}

pub fn next_byte(wait_ms: Option<i32>) -> Option<u8> {
    PEEKED.with(|p| p.take()).or_else(|| term::read_byte(wait_ms))
}

thread_local! {
    /// A byte read while checking whether more input was waiting.
    static PEEKED: std::cell::Cell<Option<u8>> = const { std::cell::Cell::new(None) };
}

/// Whether a key comes within `ms`; it is kept for the next read.
/// The end of input counts as a key too, so the prompt reads it and ends.
fn wait_for_key(ms: i32) -> bool {
    wait_for_key_from(ms, term::input_waiting)
}

/// `wait_for_key`, with whether the terminal has input within `ms`.
fn wait_for_key_from(ms: i32, terminal_waiting: impl Fn(i32) -> bool) -> bool {
    PEEKED.with(|p| {
        if p.get().is_some() {
            return true;
        }
        // Keys typed while the last request ran are already read off the
        // terminal (esc.rs keeps them): they wait too.
        if let Some(key) = super::esc::typed_key() {
            p.set(Some(key));
            return true;
        }
        if !terminal_waiting(ms) {
            return false;
        }
        p.set(term::read_byte(Some(0)));
        true
    })
}

/// Whether another key is already waiting.
fn peek() -> bool {
    PEEKED.with(|p| {
        if p.get().is_none() {
            p.set(term::read_byte(Some(0)));
        }
        p.get().is_some()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_note_goes_above_the_prompt_and_the_prompt_is_drawn_again() {
        assert_eq!(note_above("● helper 1 finished", 0), "\r\x1b[J● helper 1 finished\r\n");
        assert_eq!(note_above("x", 2), "\x1b[2A\r\x1b[Jx\r\n");
    }

    #[cfg(unix)]
    #[test]
    fn keys_typed_while_a_request_ran_count_as_waiting_though_the_terminal_has_none() {
        // The prompt waits for a key between checks for helpers' news; keys
        // typed during the reply must not sit unread until another one comes.
        super::super::esc::push_typed(b"x");
        assert!(wait_for_key_from(0, |_| false));
        assert_eq!(next_byte(Some(0)), Some(b'x'));
    }

    #[test]
    fn ended_helpers_are_delivered_only_on_an_empty_quiet_line() {
        assert_eq!(on_news(true, true, false), NewsAction::Deliver);
        assert_eq!(on_news(true, false, false), NewsAction::Note);
        assert_eq!(on_news(true, true, true), NewsAction::Note, "a paste, history search or open menu");
        assert_eq!(on_news(false, true, false), NewsAction::Nothing);
    }

    /// Keys from a fixed list of bytes; a timed read past the end gives None.
    fn keys(bytes: &[u8]) -> Vec<Key> {
        let mut rest = bytes.to_vec();
        let mut next = move |_: Option<i32>| if rest.is_empty() { None } else { Some(rest.remove(0)) };
        let mut out = Vec::new();
        loop {
            match read_key(&mut next) {
                Key::Eof => return out,
                key => out.push(key),
            }
        }
    }

    #[test]
    fn letters_and_control_keys_are_read() {
        assert_eq!(keys(b"a/\r"), [Key::Char('a'), Key::Char('/'), Key::Enter]);
        assert_eq!(keys("é日🙂".as_bytes()), [Key::Char('é'), Key::Char('日'), Key::Char('🙂')]);
        assert_eq!(
            keys(&[127, 9, 3, 4, 21, 23, 11, 1, 5]),
            [Key::Backspace, Key::Tab, Key::CtrlC, Key::CtrlD, Key::KillToStart, Key::KillWord, Key::KillToEnd, Key::Home, Key::End]
        );
    }

    #[test]
    fn escape_sequences_become_keys_and_a_lone_escape_stays_one() {
        assert_eq!(keys(b"\x1b[A\x1b[B\x1b[C\x1b[D"), [Key::Up, Key::Down, Key::Right, Key::Left]);
        assert_eq!(keys(b"\x1bOA\x1b[H\x1b[F\x1b[3~"), [Key::Up, Key::Home, Key::End, Key::Delete]);
        assert_eq!(keys(b"\x1b[1;5C\x1b[1;3D\x1bb\x1bf"), [Key::WordRight, Key::WordLeft, Key::WordLeft, Key::WordRight]);
        assert_eq!(keys(b"\x1b[200~x\x1b[201~"), [Key::PasteStart, Key::Char('x'), Key::PasteEnd]);
        assert_eq!(keys(b"\x1b"), [Key::Esc]);
        // Ctrl+V, and Alt+V for terminals where Ctrl+V pastes text: an image.
        assert_eq!(keys(b"\x16\x1bv"), [Key::PasteImage, Key::PasteImage]);
    }

    #[test]
    fn pasted_images_show_short_and_go_out_with_their_paths() {
        let pasted = ["/tmp/rak-pasted/paste-1.png".to_string(), "/tmp/rak-pasted/paste-2.png".to_string()];
        assert_eq!(
            expand_pasted("[image 1] [image 2] what differs?", &pasted),
            "[image: /tmp/rak-pasted/paste-1.png] [image: /tmp/rak-pasted/paste-2.png] what differs?"
        );
        // Typed by hand, with nothing pasted: left alone.
        assert_eq!(expand_pasted("see [image 3]", &pasted), "see [image 3]");
        assert_eq!(expand_pasted("[image 1]", &[]), "[image 1]");
        // A sequence this editor doesn't use is swallowed whole, not typed.
        assert_eq!(keys(b"\x1b[15~a"), [Key::Other, Key::Char('a')]);
    }

    #[test]
    fn the_line_is_edited_at_the_cursor() {
        let mut b = Buffer::default();
        b.set("fix the test");
        b.word_left();
        b.insert('X');
        assert_eq!(b.text(), "fix the Xtest");
        b.backspace();
        b.kill_word();
        assert_eq!((b.text().as_str(), b.cursor), ("fix test", 4));
        b.kill_to_end();
        assert_eq!(b.text(), "fix ");
        b.left();
        b.left();
        b.delete();
        assert_eq!(b.text(), "fi ");
        b.cursor = 0;
        b.word_right();
        assert_eq!(b.cursor, 2);
        b.kill_to_start();
        assert_eq!(b.text(), " ");
        b.backspace(); // at the start: nothing to remove
        assert_eq!(b.text(), " ");
    }

    #[test]
    fn a_short_line_is_drawn_with_the_cursor_after_it() {
        let mut b = Buffer::default();
        b.set("hi");
        let (bytes, row) = frame("> ", 2, &b, false, &[], 80, 0);
        assert_eq!(bytes, "\r\x1b[J> hi\r\x1b[4C");
        assert_eq!(row, 0);
        b.cursor = 0;
        assert_eq!(frame("> ", 2, &b, false, &[], 80, 0).0, "\r\x1b[J> hi\r\x1b[2C");
    }

    #[test]
    fn the_menu_goes_under_the_line_and_the_cursor_comes_back_up() {
        let mut b = Buffer::default();
        b.set("/m");
        let rows = vec!["one".to_string(), "two".to_string()];
        let (bytes, row) = frame("> ", 2, &b, false, &rows, 80, 0);
        assert_eq!(bytes, "\r\x1b[J> /m\r\none\r\ntwo\x1b[2A\r\x1b[4C");
        assert_eq!(row, 0);
    }

    #[test]
    fn a_wrapped_line_counts_its_rows() {
        let mut b = Buffer::default();
        b.set(&"x".repeat(25)); // with the prompt: 27 columns on a 10-column screen
        let (bytes, row) = frame("> ", 2, &b, false, &[], 10, 0);
        assert_eq!(row, 2);
        assert!(bytes.ends_with("\r\x1b[7C"));
        // The next draw starts by going back up those rows.
        assert!(frame("> ", 2, &b, false, &[], 10, row).0.starts_with("\x1b[2A\r\x1b[J"));
        // Cursor at the start of the text: up two rows from the end.
        b.cursor = 0;
        assert!(frame("> ", 2, &b, false, &[], 10, 0).0.ends_with("\x1b[2A\r\x1b[2C"));
        // Exactly full rows: the cursor sits at the start of the next one.
        b.set(&"x".repeat(18));
        let (bytes, row) = frame("> ", 2, &b, false, &[], 10, 0);
        assert_eq!(row, 2);
        assert!(bytes.ends_with("x\r\n\r"));
    }

    #[test]
    fn pasted_line_breaks_show_as_one_line_and_wide_characters_take_two_columns() {
        let mut b = Buffer::default();
        b.set("a\nb");
        assert!(frame("> ", 2, &b, false, &[], 80, 0).0.contains("> a⏎b\r\x1b[5C"));
        b.set("日本");
        assert!(frame("> ", 2, &b, false, &[], 80, 0).0.ends_with("\r\x1b[6C"));
    }

    #[test]
    fn ctrl_r_finds_the_newest_entry_with_the_text_then_older_ones() {
        let history: Vec<String> =
            ["git status", "cargo test", "fix the Login page", "cargo build", "cargo build"].map(String::from).to_vec();
        assert_eq!(keys(&[18]), [Key::Search]);
        assert_eq!(find_in_history(&history, "cargo", history.len(), None), Some(4));
        // Ctrl-R again: older, and not the same line twice in a row.
        assert_eq!(find_in_history(&history, "cargo", 4, Some("cargo build")), Some(1));
        assert_eq!(find_in_history(&history, "login", history.len(), None), Some(2), "any case");
        assert_eq!(find_in_history(&history, "cargo", 1, Some("cargo test")), None);
        assert_eq!(find_in_history(&history, "nothing", history.len(), None), None);
    }

    #[test]
    fn history_entries_survive_the_file() {
        for entry in ["plain", "two\nlines", "a \\n that is not a line break", "back\\slash\n"] {
            let encoded = encode_entry(entry);
            assert!(!encoded.contains('\n'));
            assert_eq!(decode_entry(&encoded), entry);
        }
    }
}
