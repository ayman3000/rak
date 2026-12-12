# Terminal Check Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** rak checks interactive terminal programs in a real pseudo-terminal (`run_terminal`), or says it couldn't.

**Architecture:** A pure screen emulator (`src/tools/screen.rs`) turns pty output into what a person sees. A `run_terminal` tool (`src/tools/terminal.rs`) runs a command in a pty with `libc::openpty`, plays a key script, and returns screens. The session offers it as a deferred tool group `terminal` with one prompt line, behind a switch (`RAK_TERMINAL_CHECK`, `--no-terminal-check`); `run_shell` adds a one-time note when its output shows a program wanted a terminal.

**Tech Stack:** Rust 2021 (rust-version 1.88), `libc` 0.2 (already a Unix dependency), `serde_json`; Python 3 stdlib (`pty`) for the benchmark's hidden checks.

Spec: `docs/superpowers/specs/2026-12-12-terminal-check-design.md`. Branch: `terminal-check` (from main 6418edf). Unpushed until the owner says so.

## Global Constraints

- No new crate. Unix only: the tool is not offered on Windows (`#[cfg(unix)]`).
- Tool name `run_terminal`; group id `terminal`; group description exactly: `run an interactive program in a real terminal, send keys, read the screen`.
- Arguments: `command` (required), `keys` (array of strings), `rows` default 24, `cols` default 80, `timeout_seconds` default 10, at most 60.
- Key steps: `<enter>`, `<esc>`, `<tab>`, `<up>`, `<down>`, `<left>`, `<right>`, `<backspace>`, `<ctrl-c>`, `<ctrl-d>`, `<ctrl-x>` for any letter, `<wait N>` (ms, at most 5,000), `<screen>`; any other step is typed as text. Key names match case-insensitively.
- After each step: wait until output has been quiet 150 ms, at most 2 s.
- The pty child: `setsid`, controlling terminal (`TIOCSCTTY`), the pty as stdin/stdout/stderr, size via `TIOCSWINSZ`, `TERM=xterm-256color`. On every kill, the whole process group is killed.
- Same approval rule as `run_shell` (`needs_approval` true); not offered in `--read-only` or `--check-only`.
- Prompt line, exactly: `An interactive terminal program (full-screen, or reading keys) is checked only in a real terminal: use run_terminal (load the terminal group). Piping input into it checks neither the screen nor the keys.`
- run_shell note signs (output only): `not a tty`, `Inappropriate ioctl for device`, `_curses.error`, `setupterm`, `Error opening terminal`, `termios.error`, `stdin is not a terminal`, `Input is not a terminal`. At most once per session (per RunShell).
- Note wording, check on: `This program needs a terminal, so this run didn't check it. Use run_terminal, or say it wasn't checked.` Check off: `This program needs a terminal, so this run didn't check it; say it wasn't checked.`
- Switch: `RAK_TERMINAL_CHECK` (On/Off, on unless set to an "off" value: `0`, `off`, `no`, `false`, `never`), `--no-terminal-check`. When off: no tool, no group, no prompt line; the note uses the "off" wording.
- Result size: at most 10,000 characters (like `run_shell`'s `max_output_chars`), cut with `shell::head_and_tail`.
- Normal behaviour otherwise unchanged. Commit after each task with `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test` clean.
- Measurement: working program first, tokens second. Every run reported.

---

### Task 1: The screen emulator

**Files:**
- Create: `src/tools/screen.rs`
- Modify: `src/tools/mod.rs` (add `pub mod screen;` next to the other `pub mod` lines)

**Interfaces:**
- Produces: `pub struct Screen`; `Screen::new(rows: usize, cols: usize) -> Screen`; `Screen::feed(&mut self, bytes: &[u8])`; `Screen::text(&self) -> String` (each row with trailing spaces trimmed, joined by `\n`, empty rows at the end dropped).

- [ ] **Step 1: Write the failing tests** (in `src/tools/screen.rs`, `#[cfg(test)] mod tests`)

```rust
#[cfg(test)]
mod tests {
    use super::Screen;

    fn screen(rows: usize, cols: usize, bytes: &[u8]) -> String {
        let mut s = Screen::new(rows, cols);
        s.feed(bytes);
        s.text()
    }

    #[test]
    fn plain_text_and_newlines() {
        assert_eq!(screen(3, 10, b"hi\r\nthere"), "hi\nthere");
    }

    #[test]
    fn a_long_line_wraps_at_the_last_column() {
        assert_eq!(screen(3, 4, b"abcdef"), "abcd\nef");
    }

    #[test]
    fn the_bottom_line_scrolls_up() {
        assert_eq!(screen(2, 5, b"1\r\n2\r\n3"), "2\n3");
    }

    #[test]
    fn cursor_position_and_erase() {
        // Clear the screen, write at row 2 col 3, then home and write.
        assert_eq!(screen(3, 10, b"junk\x1b[2J\x1b[2;3Hx\x1b[Hy"), "y\n  x");
        // Erase to end of line.
        assert_eq!(screen(1, 10, b"abcdef\x1b[1;3H\x1b[K"), "ab");
        // Erase whole line.
        assert_eq!(screen(1, 10, b"abcdef\x1b[2K"), "");
    }

    #[test]
    fn relative_moves_and_backspace() {
        assert_eq!(screen(2, 10, b"abc\x1b[2Dz\x08\x08y"), "yzc");
        assert_eq!(screen(3, 10, b"a\x1b[2Bb\x1b[1Ac"), "a\n  c\n b");
    }

    #[test]
    fn the_alternate_screen_comes_and_goes() {
        let mut s = Screen::new(2, 10);
        s.feed(b"shell");
        s.feed(b"\x1b[?1049h\x1b[Hmenu");
        assert_eq!(s.text(), "menu");
        s.feed(b"\x1b[?1049l");
        assert_eq!(s.text(), "shell");
    }

    #[test]
    fn a_scroll_region_scrolls_only_inside() {
        // Region rows 2-3 of 3; a line feed at row 3 scrolls rows 2-3 only.
        assert_eq!(screen(3, 5, b"top\x1b[2;3r\x1b[2;1Ha\r\nb\r\nc"), "top\nb\nc");
    }

    #[test]
    fn colours_osc_and_unknown_sequences_are_ignored() {
        assert_eq!(screen(1, 20, b"\x1b[1;31mred\x1b[0m\x1b]0;title\x07!\x1b[?25l\x1b[5Z"), "red!");
    }

    #[test]
    fn utf8_text_and_tabs() {
        // é at col 0, → at col 1, the tab to col 8: six spaces.
        assert_eq!(screen(1, 20, "é→\tx".as_bytes()), "é→      x");
    }

    #[test]
    fn insert_and_delete_lines() {
        assert_eq!(screen(3, 5, b"1\r\n2\r\n3\x1b[1;1H\x1b[L"), "\n1\n2");
        assert_eq!(screen(3, 5, b"1\r\n2\r\n3\x1b[1;1H\x1b[M"), "2\n3");
    }

    #[test]
    fn save_and_restore_the_cursor() {
        assert_eq!(screen(2, 10, b"ab\x1b7\x1b[2;1Hzz\x1b8c"), "abc\nzz");
    }

    #[test]
    fn bytes_split_across_feeds_still_parse() {
        let mut s = Screen::new(1, 10);
        s.feed(b"\x1b[");
        s.feed(b"1;3Hx");
        s.feed(&"é".as_bytes()[..1]);
        s.feed(&"é".as_bytes()[1..]);
        assert_eq!(s.text(), "  xé");
    }
}
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test --lib tools::screen`
Expected: compile error, `Screen` not found.

- [ ] **Step 3: Implement**

```rust
//! A small terminal emulator: what a full-screen program prints, turned into
//! the text a person would see. Enough for curses-style programs (cursor
//! moves, erasing, scroll regions, the alternate screen); colours and other
//! attributes are read and ignored, and anything unknown is skipped.

pub struct Screen {
    rows: usize,
    cols: usize,
    main: Vec<Vec<char>>,
    alt: Option<Vec<Vec<char>>>,
    row: usize,
    col: usize,
    saved: (usize, usize),
    top: usize,
    bottom: usize,
    /// The last column was written: the next character wraps first.
    wrap_pending: bool,
    state: State,
    params: String,
    utf8: Vec<u8>,
}

#[derive(Clone, Copy, PartialEq)]
enum State {
    Ground,
    Esc,
    Csi,
    Osc,
    OscEsc,
    Charset,
}

impl Screen {
    pub fn new(rows: usize, cols: usize) -> Screen {
        let (rows, cols) = (rows.max(1), cols.max(1));
        Screen {
            rows,
            cols,
            main: vec![vec![' '; cols]; rows],
            alt: None,
            row: 0,
            col: 0,
            saved: (0, 0),
            top: 0,
            bottom: rows - 1,
            wrap_pending: false,
            state: State::Ground,
            params: String::new(),
            utf8: Vec::new(),
        }
    }

    pub fn text(&self) -> String {
        let grid = self.alt.as_ref().unwrap_or(&self.main);
        let mut lines: Vec<String> = grid.iter().map(|r| r.iter().collect::<String>().trim_end().to_string()).collect();
        while lines.last().is_some_and(|l| l.is_empty()) {
            lines.pop();
        }
        lines.join("\n")
    }

    pub fn feed(&mut self, bytes: &[u8]) {
        for &b in bytes {
            self.byte(b);
        }
    }

    fn grid(&mut self) -> &mut Vec<Vec<char>> {
        self.alt.as_mut().unwrap_or(&mut self.main)
    }

    fn blank(&self) -> Vec<char> {
        vec![' '; self.cols]
    }

    fn byte(&mut self, b: u8) {
        match self.state {
            State::Ground => self.ground(b),
            State::Esc => self.esc(b),
            State::Csi => match b {
                0x30..=0x3f => self.params.push(b as char),
                0x20..=0x2f => {}
                0x40..=0x7e => {
                    self.state = State::Ground;
                    self.csi(b as char);
                }
                _ => self.state = State::Ground,
            },
            State::Osc => match b {
                0x07 => self.state = State::Ground,
                0x1b => self.state = State::OscEsc,
                _ => {}
            },
            State::OscEsc | State::Charset => self.state = State::Ground,
        }
    }

    fn ground(&mut self, b: u8) {
        if !self.utf8.is_empty() || b >= 0x80 {
            self.utf8.push(b);
            let want = match self.utf8[0] {
                0xc0..=0xdf => 2,
                0xe0..=0xef => 3,
                0xf0..=0xf7 => 4,
                _ => 1,
            };
            if self.utf8.len() >= want {
                let c = std::str::from_utf8(&self.utf8).ok().and_then(|s| s.chars().next()).unwrap_or('?');
                self.utf8.clear();
                self.put(c);
            }
            return;
        }
        match b {
            0x1b => self.state = State::Esc,
            b'\r' => {
                self.col = 0;
                self.wrap_pending = false;
            }
            b'\n' | 0x0b | 0x0c => self.line_feed(),
            0x08 => {
                self.col = self.col.saturating_sub(1);
                self.wrap_pending = false;
            }
            b'\t' => {
                self.col = ((self.col / 8 + 1) * 8).min(self.cols - 1);
                self.wrap_pending = false;
            }
            0x00..=0x1f | 0x7f => {}
            _ => self.put(b as char),
        }
    }

    fn esc(&mut self, b: u8) {
        self.state = State::Ground;
        match b {
            b'[' => {
                self.params.clear();
                self.state = State::Csi;
            }
            b']' => self.state = State::Osc,
            b'(' | b')' | b'*' | b'+' => self.state = State::Charset,
            b'7' => self.saved = (self.row, self.col),
            b'8' => self.restore(),
            b'D' => self.line_feed(),
            b'E' => {
                self.col = 0;
                self.line_feed();
            }
            b'M' => self.reverse_index(),
            b'c' => *self = Screen::new(self.rows, self.cols),
            _ => {}
        }
    }

    fn put(&mut self, c: char) {
        if self.wrap_pending {
            self.col = 0;
            self.line_feed();
        }
        let (row, col) = (self.row, self.col);
        self.grid()[row][col] = c;
        if col + 1 >= self.cols {
            self.wrap_pending = true;
        } else {
            self.col += 1;
        }
    }

    fn line_feed(&mut self) {
        self.wrap_pending = false;
        if self.row == self.bottom {
            self.scroll_up(1);
        } else if self.row + 1 < self.rows {
            self.row += 1;
        }
    }

    fn reverse_index(&mut self) {
        self.wrap_pending = false;
        if self.row == self.top {
            self.scroll_down(1);
        } else {
            self.row = self.row.saturating_sub(1);
        }
    }

    fn scroll_up(&mut self, n: usize) {
        let (top, bottom, blank) = (self.top, self.bottom, self.blank());
        let grid = self.grid();
        for _ in 0..n.min(bottom - top + 1) {
            grid.remove(top);
            grid.insert(bottom, blank.clone());
        }
    }

    fn scroll_down(&mut self, n: usize) {
        let (top, bottom, blank) = (self.top, self.bottom, self.blank());
        let grid = self.grid();
        for _ in 0..n.min(bottom - top + 1) {
            grid.remove(bottom);
            grid.insert(top, blank.clone());
        }
    }

    fn restore(&mut self) {
        (self.row, self.col) = (self.saved.0.min(self.rows - 1), self.saved.1.min(self.cols - 1));
        self.wrap_pending = false;
    }

    fn csi(&mut self, f: char) {
        let private = self.params.starts_with('?');
        let nums: Vec<usize> =
            self.params.trim_start_matches(['?', '>', '=']).split(';').map(|p| p.parse().unwrap_or(0)).collect();
        let n = |i: usize| nums.get(i).copied().filter(|&v| v > 0).unwrap_or(1);
        let mode = nums.first().copied().unwrap_or(0);
        let (rows, cols) = (self.rows, self.cols);
        self.wrap_pending = false;
        match f {
            'A' => self.row = self.row.saturating_sub(n(0)),
            'B' | 'e' => self.row = (self.row + n(0)).min(rows - 1),
            'C' | 'a' => self.col = (self.col + n(0)).min(cols - 1),
            'D' => self.col = self.col.saturating_sub(n(0)),
            'E' => (self.row, self.col) = ((self.row + n(0)).min(rows - 1), 0),
            'F' => (self.row, self.col) = (self.row.saturating_sub(n(0)), 0),
            'G' | '`' => self.col = (n(0) - 1).min(cols - 1),
            'd' => self.row = (n(0) - 1).min(rows - 1),
            'H' | 'f' => (self.row, self.col) = ((n(0) - 1).min(rows - 1), (n(1) - 1).min(cols - 1)),
            'J' => {
                let (row, col, blank) = (self.row, self.col, self.blank());
                let grid = self.grid();
                match mode {
                    0 => {
                        grid[row][col..].fill(' ');
                        grid[row + 1..].iter_mut().for_each(|r| *r = blank.clone());
                    }
                    1 => {
                        grid[row][..=col].fill(' ');
                        grid[..row].iter_mut().for_each(|r| *r = blank.clone());
                    }
                    _ => grid.iter_mut().for_each(|r| *r = blank.clone()),
                }
            }
            'K' => {
                let (row, col) = (self.row, self.col);
                let line = &mut self.grid()[row];
                match mode {
                    0 => line[col..].fill(' '),
                    1 => line[..=col].fill(' '),
                    _ => line.fill(' '),
                }
            }
            'L' | 'M' if self.row >= self.top && self.row <= self.bottom => {
                let (row, bottom, blank) = (self.row, self.bottom, self.blank());
                let grid = self.grid();
                for _ in 0..n(0).min(bottom - row + 1) {
                    if f == 'L' {
                        grid.remove(bottom);
                        grid.insert(row, blank.clone());
                    } else {
                        grid.remove(row);
                        grid.insert(bottom, blank.clone());
                    }
                }
                self.col = 0;
            }
            'P' | '@' | 'X' => {
                let (row, col, count) = (self.row, self.col, n(0));
                let line = &mut self.grid()[row];
                let count = count.min(cols - col);
                match f {
                    'P' => {
                        line.drain(col..col + count);
                        line.extend(std::iter::repeat_n(' ', count));
                    }
                    '@' => {
                        line.truncate(cols - count);
                        for _ in 0..count {
                            line.insert(col, ' ');
                        }
                    }
                    _ => line[col..col + count].fill(' '),
                }
            }
            'S' => self.scroll_up(n(0)),
            'T' => self.scroll_down(n(0)),
            'r' => {
                let top = n(0) - 1;
                let bottom = nums.get(1).copied().filter(|&v| v > 0).unwrap_or(rows) - 1;
                if top < bottom && bottom < rows {
                    (self.top, self.bottom) = (top, bottom);
                }
                (self.row, self.col) = (0, 0);
            }
            's' => self.saved = (self.row, self.col),
            'u' => self.restore(),
            'h' | 'l' if private => {
                for m in &nums {
                    match (m, f) {
                        (1049 | 1047 | 47, 'h') if self.alt.is_none() => {
                            if *m == 1049 {
                                self.saved = (self.row, self.col);
                            }
                            self.alt = Some(vec![self.blank(); rows]);
                        }
                        (1049 | 1047 | 47, 'l') if self.alt.is_some() => {
                            self.alt = None;
                            if *m == 1049 {
                                self.restore();
                            }
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
}
```

Note: `std::iter::repeat_n` needs Rust 1.82; the crate's rust-version is 1.88, so it is fine.

- [ ] **Step 4: Run the tests to see them pass**

Run: `cargo test --lib tools::screen`
Expected: 12 passed. If a fixture's expected text is wrong rather than the code (check by hand against the escape sequence's meaning), fix the fixture and say so in the report.

- [ ] **Step 5: Check and commit**

```bash
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
git add src/tools/screen.rs src/tools/mod.rs
git commit -m "A small terminal emulator: what a full-screen program prints, as the text a person sees"
```

---

### Task 2: `run_terminal`: keys, the pty, the tool

**Files:**
- Create: `src/tools/terminal.rs`
- Modify: `src/tools/mod.rs` (add `pub mod terminal;`)
- Modify: `src/tools/shell.rs` (make the shell path reusable: `pub(crate) fn shell_program() -> &'static str`, used by `shell_command`)

**Interfaces:**
- Consumes: `screen::Screen` (Task 1); `shell::head_and_tail(output: &str, max_chars: usize) -> String`; `Ctx { cwd, stop }`.
- Produces:
  - `pub enum Step { Bytes(Vec<u8>), Wait(std::time::Duration), Screen }`
  - `pub fn parse_keys(keys: &[String]) -> Vec<Step>`
  - `pub enum Ended { Exited(i32), KilledAfterKeys, KilledAtTimeout, Stopped }`
  - `pub struct Run { pub snapshots: Vec<String>, pub final_screen: String, pub ended: Ended }`
  - `#[cfg(unix)] pub fn run_in_pty(command: &str, cwd: &Path, steps: &[Step], rows: u16, cols: u16, timeout: Duration, stopped: &dyn Fn() -> bool) -> Result<Run, String>`
  - `pub struct RunTerminal` with `RunTerminal::new(ctx: Arc<Ctx>) -> Self`; tool name `run_terminal`; `pub const GROUP_ID: &str = "terminal"`; `pub const GROUP_DESCRIPTION: &str = "run an interactive program in a real terminal, send keys, read the screen"`.

- [ ] **Step 1: Write the failing tests** (in `src/tools/terminal.rs`)

```rust
#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn keys(list: &[&str]) -> Vec<Step> {
        parse_keys(&list.iter().map(|s| s.to_string()).collect::<Vec<_>>())
    }

    #[test]
    fn named_keys_become_their_bytes() {
        let steps = keys(&["<Enter>", "<up>", "<down>", "<right>", "<left>", "<esc>", "<tab>", "<backspace>", "<ctrl-c>", "<ctrl-d>", "<ctrl-a>", "hello", "<nope>"]);
        let bytes: Vec<Vec<u8>> = steps.iter().map(|s| match s { Step::Bytes(b) => b.clone(), _ => panic!("not bytes") }).collect();
        assert_eq!(bytes, [b"\r".to_vec(), b"\x1b[A".to_vec(), b"\x1b[B".to_vec(), b"\x1b[C".to_vec(), b"\x1b[D".to_vec(), b"\x1b".to_vec(), b"\t".to_vec(), b"\x7f".to_vec(), vec![3], vec![4], vec![1], b"hello".to_vec(), b"<nope>".to_vec()]);
    }

    #[test]
    fn waits_are_capped_and_screens_kept() {
        let steps = keys(&["<wait 300>", "<wait 99999>", "<screen>"]);
        assert!(matches!(steps[0], Step::Wait(d) if d == Duration::from_millis(300)));
        assert!(matches!(steps[1], Step::Wait(d) if d == Duration::from_millis(5_000)));
        assert!(matches!(steps[2], Step::Screen));
    }

    #[cfg(unix)]
    fn run(command: &str, list: &[&str], timeout: u64) -> Run {
        let dir = std::env::temp_dir();
        run_in_pty(command, &dir, &keys(list), 24, 80, Duration::from_secs(timeout), &|| false).unwrap()
    }

    // A menu in plain sh: draws two items, moves the marker on "j", quits on "q".
    #[cfg(unix)]
    const MENU: &str = r#"stty -icanon -echo; sel=1; draw() { printf '\033[2J\033[H'; if [ $sel = 1 ]; then printf '> one\r\n  two\r\n'; else printf '  one\r\n> two\r\n'; fi; }; draw; while true; do k=$(dd bs=1 count=1 2>/dev/null); case "$k" in j) sel=2; draw;; q) printf 'bye\r\n'; exit 0;; esac; done"#;

    #[cfg(unix)]
    #[test]
    fn a_menu_moves_and_quits() {
        let r = run(MENU, &["<screen>", "j", "q"], 10);
        assert_eq!(r.snapshots, ["> one\n  two"]);
        assert!(r.final_screen.starts_with("  one\n> two\nbye"), "{}", r.final_screen);
        assert!(matches!(r.ended, Ended::Exited(0)));
    }

    #[cfg(unix)]
    #[test]
    fn the_child_has_a_terminal_of_the_given_size() {
        let r = run("[ -t 0 ] && echo tty; stty size", &[], 10);
        assert!(r.final_screen.contains("tty\n24 80"), "{}", r.final_screen);
    }

    #[cfg(unix)]
    #[test]
    fn a_program_still_running_after_the_keys_is_killed() {
        let r = run("echo waiting; sleep 30", &["x"], 10);
        assert!(matches!(r.ended, Ended::KilledAfterKeys));
        assert!(r.final_screen.contains("waiting"));
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_keeps_printing_is_killed_at_the_timeout() {
        let started = std::time::Instant::now();
        let r = run("while true; do echo tick; sleep 0.05; done", &[], 1);
        assert!(matches!(r.ended, Ended::KilledAtTimeout));
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[cfg(unix)]
    #[test]
    fn the_tool_reports_how_it_ended_and_the_screen() {
        let ctx = crate::tools::Ctx::new(&std::env::temp_dir(), false);
        let tool = RunTerminal::new(ctx);
        let out = tool.run(&serde_json::json!({ "command": MENU, "keys": ["j", "q"] }));
        assert!(out.ok, "{}", out.text);
        assert!(out.text.starts_with("Exited with code 0."), "{}", out.text);
        assert!(out.text.contains("[final screen]\n  one\n> two\nbye"), "{}", out.text);
        assert!(!tool.run(&serde_json::json!({})).ok);
    }
}
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test --lib tools::terminal`
Expected: compile errors (module items missing).

- [ ] **Step 3: Implement**

In `src/tools/shell.rs`, replace the shell lookup inside `shell_command`'s Unix block with a call to:

```rust
/// The shell commands run in: bash when there is one, else sh.
#[cfg(unix)]
pub(crate) fn shell_program() -> &'static str {
    ["/bin/bash", "/usr/bin/bash"].into_iter().find(|p| Path::new(p).exists()).unwrap_or("/bin/sh")
}
```

`src/tools/terminal.rs`:

```rust
//! run_terminal: a command in a real pseudo-terminal, a script of keys, and
//! the screen a person would see. For checking interactive programs, which a
//! piped run_shell can't (no terminal: curses fails, keys are never tried).

use super::screen::Screen;
use super::{int_arg, str_arg, Ctx, Tool, ToolResult};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const GROUP_ID: &str = "terminal";
pub const GROUP_DESCRIPTION: &str = "run an interactive program in a real terminal, send keys, read the screen";
const MAX_WAIT_MS: u64 = 5_000;
const QUIET: Duration = Duration::from_millis(150);
const MAX_SETTLE: Duration = Duration::from_secs(2);
const MAX_TIMEOUT_SECONDS: i64 = 60;
const MAX_OUTPUT_CHARS: usize = 10_000;

pub enum Step {
    Bytes(Vec<u8>),
    Wait(Duration),
    Screen,
}

/// Pure — unit-tested. Named keys (any case) to their bytes; anything else typed as it is.
pub fn parse_keys(keys: &[String]) -> Vec<Step> {
    keys.iter()
        .map(|key| {
            let lower = key.trim().to_lowercase();
            if lower == "<screen>" {
                return Step::Screen;
            }
            if let Some(ms) = lower.strip_prefix("<wait ").and_then(|r| r.strip_suffix('>')).and_then(|n| n.trim().parse::<u64>().ok()) {
                return Step::Wait(Duration::from_millis(ms.min(MAX_WAIT_MS)));
            }
            let named: Option<&[u8]> = match lower.as_str() {
                "<enter>" => Some(b"\r"),
                "<esc>" => Some(b"\x1b"),
                "<tab>" => Some(b"\t"),
                "<backspace>" => Some(b"\x7f"),
                "<up>" => Some(b"\x1b[A"),
                "<down>" => Some(b"\x1b[B"),
                "<right>" => Some(b"\x1b[C"),
                "<left>" => Some(b"\x1b[D"),
                _ => None,
            };
            if let Some(bytes) = named {
                return Step::Bytes(bytes.to_vec());
            }
            if let Some(c) = lower.strip_prefix("<ctrl-").and_then(|r| r.strip_suffix('>')).filter(|r| r.len() == 1).and_then(|r| r.bytes().next()).filter(u8::is_ascii_lowercase) {
                return Step::Bytes(vec![c & 0x1f]);
            }
            Step::Bytes(key.as_bytes().to_vec())
        })
        .collect()
}

pub enum Ended {
    Exited(i32),
    KilledAfterKeys,
    KilledAtTimeout,
    Stopped,
}

pub struct Run {
    pub snapshots: Vec<String>,
    pub final_screen: String,
    pub ended: Ended,
}

#[cfg(unix)]
pub fn run_in_pty(command: &str, cwd: &Path, steps: &[Step], rows: u16, cols: u16, timeout: Duration, stopped: &dyn Fn() -> bool) -> Result<Run, String> {
    use std::fs::File;
    use std::io::{Read, Write};
    use std::os::fd::{FromRawFd, OwnedFd};
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    use std::sync::Mutex;

    let mut master: libc::c_int = -1;
    let mut slave: libc::c_int = -1;
    let mut size = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
    // SAFETY: openpty writes two fds; on failure it returns -1 and writes nothing we use.
    if unsafe { libc::openpty(&mut master, &mut slave, std::ptr::null_mut(), std::ptr::null_mut(), &mut size) } != 0 {
        return Err(format!("Could not open a terminal: {}", std::io::Error::last_os_error()));
    }
    // SAFETY: both fds were just opened and are owned here only.
    let (master, slave) = unsafe { (OwnedFd::from_raw_fd(master), OwnedFd::from_raw_fd(slave)) };
    let io = |fd: &OwnedFd| fd.try_clone().map(Stdio::from).map_err(|e| format!("Could not open a terminal: {e}"));
    let mut cmd = Command::new(super::shell::shell_program());
    cmd.arg("-c").arg(command).current_dir(cwd).env("TERM", "xterm-256color").env("LINES", rows.to_string()).env("COLUMNS", cols.to_string());
    cmd.stdin(io(&slave)?).stdout(io(&slave)?).stderr(io(&slave)?);
    // SAFETY: only async-signal-safe calls between fork and exec.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 || libc::ioctl(0, libc::TIOCSCTTY as _, 0) == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut child = cmd.spawn().map_err(|e| format!("Could not start the command: {e}"))?;
    drop(cmd); // closes our copies of the terminal's child side
    drop(slave);
    let pid = child.id() as libc::pid_t;
    let kill = || unsafe {
        libc::kill(-pid, libc::SIGKILL);
    };

    let mut writer = File::from(master.try_clone().map_err(|e| e.to_string())?);
    let mut reader = File::from(master);
    let output: Arc<Mutex<(Vec<u8>, Instant)>> = Arc::new(Mutex::new((Vec::new(), Instant::now())));
    {
        let output = output.clone();
        std::thread::spawn(move || {
            let mut chunk = [0u8; 8192];
            // Ends when the child side closes (EIO on Linux, 0 on macOS).
            while let Ok(n) = reader.read(&mut chunk) {
                if n == 0 {
                    break;
                }
                let mut out = output.lock().unwrap();
                out.0.extend_from_slice(&chunk[..n]);
                out.1 = Instant::now();
            }
        });
    }

    let started = Instant::now();
    let mut screen = Screen::new(rows as usize, cols as usize);
    let mut fed = 0;
    let mut feed = |screen: &mut Screen| {
        let out = output.lock().unwrap();
        screen.feed(&out.0[fed..]);
        fed = out.0.len();
    };
    let mut status: Option<i32> = None;
    let mut exited = |child: &mut std::process::Child, status: &mut Option<i32>| {
        if status.is_none() {
            if let Ok(Some(s)) = child.try_wait() {
                *status = Some(s.code().unwrap_or(-1));
            }
        }
        status.is_some()
    };
    // Waits for output to go quiet, the child to exit, the timeout or a stop.
    let mut settle = |child: &mut std::process::Child, status: &mut Option<i32>| -> Option<Ended> {
        let since = Instant::now();
        loop {
            if stopped() {
                return Some(Ended::Stopped);
            }
            if started.elapsed() >= timeout {
                return Some(Ended::KilledAtTimeout);
            }
            if exited(child, status) {
                return None;
            }
            let quiet = output.lock().unwrap().1.elapsed() >= QUIET && since.elapsed() >= QUIET;
            if quiet || since.elapsed() >= MAX_SETTLE {
                return None;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    };

    let mut snapshots = Vec::new();
    let mut end = settle(&mut child, &mut status);
    for step in steps {
        if end.is_some() {
            break;
        }
        match step {
            Step::Screen => {
                feed(&mut screen);
                snapshots.push(screen.text());
            }
            Step::Wait(d) => {
                let until = Instant::now() + *d;
                while Instant::now() < until && end.is_none() {
                    if stopped() {
                        end = Some(Ended::Stopped);
                    } else if started.elapsed() >= timeout {
                        end = Some(Ended::KilledAtTimeout);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
            }
            Step::Bytes(bytes) => {
                if status.is_some() {
                    break; // nobody left to type to
                }
                let _ = writer.write_all(bytes);
                end = settle(&mut child, &mut status);
            }
        }
    }
    let ended = match end {
        Some(e) => {
            kill();
            e
        }
        None if exited(&mut child, &mut status) => Ended::Exited(status.unwrap_or(-1)),
        None => {
            kill();
            Ended::KilledAfterKeys
        }
    };
    let _ = child.wait();
    std::thread::sleep(Duration::from_millis(50)); // the last output in flight
    feed(&mut screen);
    Ok(Run { snapshots, final_screen: screen.text(), ended })
}

pub struct RunTerminal {
    ctx: Arc<Ctx>,
}

impl RunTerminal {
    pub fn new(ctx: Arc<Ctx>) -> Self {
        RunTerminal { ctx }
    }
}

impl Tool for RunTerminal {
    fn name(&self) -> &'static str {
        "run_terminal"
    }

    fn description(&self) -> &'static str {
        "Run an interactive program in a real terminal (a pseudo-terminal), type keys into it, and get back the \
         screen a person would see. Use it to check full-screen programs and programs that read keys; piping input \
         into them checks neither the screen nor the keys. After each key it waits for the screen to settle. When \
         the keys run out, a program still running is stopped."
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "command": { "type": "string", "description": "The shell command that starts the program, run in the project folder." },
                "keys": { "type": "array", "items": { "type": "string" }, "description": "Steps in order: text to type, or <enter>, <esc>, <tab>, <up>, <down>, <left>, <right>, <backspace>, <ctrl-c>, <ctrl-d>, <ctrl-x> (any letter), <wait 500> (ms), <screen> (keep the screen at this point)." },
                "rows": { "type": "integer", "description": "Terminal height. Default 24." },
                "cols": { "type": "integer", "description": "Terminal width. Default 80." },
                "timeout_seconds": { "type": "integer", "description": "Seconds before it is stopped. Default 10; up to 60." }
            },
            "required": ["command"]
        })
    }

    fn needs_approval(&self) -> bool {
        true
    }

    fn run(&self, args: &Value) -> ToolResult {
        let Some(command) = str_arg(args, "command").map(str::trim).filter(|s| !s.is_empty()) else {
            return ToolResult::err("run_terminal requires a non-empty `command`.");
        };
        let keys: Vec<String> = args.get("keys").and_then(Value::as_array).map(|a| a.iter().filter_map(|k| k.as_str().map(String::from)).collect()).unwrap_or_default();
        let dim = |name, default: i64| int_arg(args, name).unwrap_or(default).clamp(2, 500) as u16;
        let timeout = Duration::from_secs(int_arg(args, "timeout_seconds").unwrap_or(10).clamp(1, MAX_TIMEOUT_SECONDS) as u64);
        self.ctx.undo.lock().unwrap().command_ran();
        let stop = self.ctx.stop.clone();
        #[cfg(unix)]
        let run = run_in_pty(command, &self.ctx.cwd, &parse_keys(&keys), dim("rows", 24), dim("cols", 80), timeout, &|| stop.requested());
        #[cfg(not(unix))]
        let run: Result<Run, String> = { let _ = (keys, timeout, stop); Err("run_terminal works on Linux and macOS only.".to_string()) };
        let run = match run {
            Ok(run) => run,
            Err(e) => return ToolResult::err(e),
        };
        let header = match run.ended {
            Ended::Exited(code) => format!("Exited with code {code}."),
            Ended::KilledAfterKeys => "Still running when the keys ran out: stopped.".to_string(),
            Ended::KilledAtTimeout => format!("Stopped after {} s (timeout).", timeout.as_secs()),
            Ended::Stopped => return ToolResult::err("Stopped by the user before it finished."),
        };
        let mut text = header;
        for (i, snap) in run.snapshots.iter().enumerate() {
            text.push_str(&format!("\n[screen {}]\n{snap}", i + 1));
        }
        text.push_str(&format!("\n[final screen]\n{}", run.final_screen));
        ToolResult::ok(super::shell::head_and_tail(&text, MAX_OUTPUT_CHARS))
    }
}
```

If `command_ran` or `stop.clone()` don't exist under those names, use what `RunShell::run` uses (src/tools/shell.rs ~131 and ~347) and say so in the report. If a test is flaky on timing (the dd loop under load), raise `QUIET`-dependent waits in the test with `<wait 200>` steps, not the constants.

- [ ] **Step 4: Run the tests to see them pass**

Run: `cargo test --lib tools::terminal` (run it 5 times: `for i in 1 2 3 4 5; do cargo test -q --lib tools::terminal || break; done`)
Expected: all pass every time.

- [ ] **Step 5: Check and commit**

```bash
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
git add src/tools/terminal.rs src/tools/mod.rs src/tools/shell.rs
git commit -m "run_terminal: a command in a real pseudo-terminal, a script of keys, the screen a person sees"
```

---

### Task 3: Offered as a group, the prompt line, the run_shell note, the switch, docs

**Files:**
- Modify: `src/tools/mod.rs` (`Ctx`: add `pub terminal_check: AtomicBool`, true in `Ctx::new`, copied in `limited_to`)
- Modify: `src/tools/shell.rs` (`needs_terminal`, the note, `tty_noted`)
- Modify: `src/cli/args.rs` (`no_terminal_check`, `--no-terminal-check`, help line)
- Modify: `src/cli/session.rs` (read the switch; push the tool, the group, the prompt line)
- Modify: `src/cli/settings_command.rs` (a `RAK_TERMINAL_CHECK` On/Off setting), `src/cli/settings.rs` (`KNOWN`, `shows_value`), `.env.example`
- Modify: `docs/tools.md`, `docs/superpowers/specs/2026-12-12-terminal-check-design.md` (the fixed cost, once measured)
- Test: `src/tools/shell.rs` tests, `src/cli/args.rs` tests, `tests/cli.rs`

**Interfaces:**
- Consumes: `terminal::{RunTerminal, GROUP_ID, GROUP_DESCRIPTION}` (Task 2); `agent::ToolGroup { id, description, tools }`; `Agent::defer`.
- Produces: `pub fn needs_terminal(output: &str) -> bool` in shell.rs; `pub const TERMINAL_LINE: &str` in `src/tools/terminal.rs` holding the prompt line from Global Constraints (with a leading `"\n"`).

- [ ] **Step 1: Write the failing tests**

In `src/tools/shell.rs` tests:

```rust
#[test]
fn a_program_that_wanted_a_terminal_is_recognised() {
    for sign in [
        "stty: stdin: not a tty",
        "stty: stdin: Inappropriate ioctl for device",
        "_curses.error: setupterm: could not find terminal",
        "Error opening terminal: dumb.",
        "termios.error: (25, 'Inappropriate ioctl for device')",
        "stdin is not a terminal",
        "Input is not a terminal (fd=0).",
    ] {
        assert!(needs_terminal(sign), "{sign}");
    }
    for plain in ["exit 0", "3 passed", "terminal velocity", "a tty-like word", "the input device is not a TTY"] {
        assert!(!needs_terminal(plain), "{plain}");
    }
}

#[cfg(unix)]
#[test]
fn the_terminal_note_comes_once_with_the_right_wording() {
    let ctx = crate::tools::Ctx::new(&std::env::temp_dir(), false);
    let shell = RunShell::new(ctx.clone());
    let cmd = json!({ "command": "echo 'Error opening terminal: unknown.'" });
    let first = shell.run(&cmd).text;
    assert!(first.contains("This program needs a terminal, so this run didn't check it. Use run_terminal, or say it wasn't checked."), "{first}");
    assert!(!shell.run(&cmd).text.contains("needs a terminal"), "only once");
    let off = RunShell::new({ let c = crate::tools::Ctx::new(&std::env::temp_dir(), false); c.terminal_check.store(false, std::sync::atomic::Ordering::SeqCst); c });
    let text = off.run(&cmd).text;
    assert!(text.contains("This program needs a terminal, so this run didn't check it; say it wasn't checked."), "{text}");
    assert!(!RunShell::new(ctx).run(&json!({ "command": "echo fine" })).text.contains("needs a terminal"));
}
```

(The signs are matched case-sensitively, as listed in Global Constraints, so Docker's "not a TTY" doesn't match; that is intended: it is a docker message about `-t`, not the program's.)

In `src/cli/args.rs` tests, next to the `--no-review` test:

```rust
#[test]
fn no_terminal_check_is_a_flag() {
    let o = super::parse_args(["--no-terminal-check", "fix it"].map(String::from).to_vec());
    assert!(o.no_terminal_check);
    assert!(!super::parse_args(["fix it"].map(String::from).to_vec()).no_terminal_check);
}
```

In `tests/cli.rs` (inside `mod unix`): main has no helper that captures the first request, so add one. Copy `first_request`, `names` (and nothing else) from branch `small-window-mode` (`git show small-window-mode:tests/cli.rs`, lines ~168-255), changing `first_request`'s signature to `fn first_request(label: &str, args: &[&str], env: &[(&str, &str)]) -> (String, Vec<serde_json::Value>)`: drop the `"--context", context` pair, add `.args(args)` before `.arg(&project)`, and `.envs(env.iter().copied())` after `.env("PATH", &bin)`. (When both branches merge, the second one reconciles the two signatures.) Then:

```rust
#[test]
fn the_terminal_group_is_offered_and_can_be_switched_off() {
    // On: run_terminal isn't sent until loaded; the group line and the checking line are in the prompt.
    let (prompt, tools) = first_request("terminal-on", &[], &[]);
    assert!(!names(&tools).contains(&"run_terminal".to_string()), "{:?}", names(&tools));
    assert!(names(&tools).contains(&"load_tools".to_string()), "{:?}", names(&tools));
    assert!(prompt.contains("- terminal: run an interactive program in a real terminal, send keys, read the screen (1 tools)"), "{prompt}");
    assert!(prompt.contains("An interactive terminal program (full-screen, or reading keys) is checked only in a real terminal"), "{prompt}");
    // Off, by flag and by setting: neither line, and no load_tools (no other group exists here).
    for (label, args, env) in [("terminal-flag", &["--no-terminal-check"][..], &[][..]), ("terminal-env", &[][..], &[("RAK_TERMINAL_CHECK", "0")][..])] {
        let (prompt, tools) = first_request(label, args, env);
        assert!(!prompt.contains("- terminal:"), "{label}: {prompt}");
        assert!(!prompt.contains("checked only in a real terminal"), "{label}: {prompt}");
        assert!(!names(&tools).contains(&"load_tools".to_string()), "{label}");
    }
    // Read-only: not offered.
    let (prompt, _) = first_request("terminal-ro", &["--read-only"], &[]);
    assert!(!prompt.contains("- terminal:"), "{prompt}");
}
```

- [ ] **Step 2: Run the tests to see them fail**

Run: `cargo test wanted_a_terminal; cargo test terminal_note; cargo test no_terminal_check; cargo test --test cli the_terminal_group`
Expected: compile errors or failures on each.

- [ ] **Step 3: Implement**

`src/tools/mod.rs`, in `Ctx`:

```rust
    /// run_terminal is offered (RAK_TERMINAL_CHECK, --no-terminal-check):
    /// decides the wording of run_shell's note about programs that want a terminal.
    pub terminal_check: std::sync::atomic::AtomicBool,
```

with `terminal_check: std::sync::atomic::AtomicBool::new(true),` in `Ctx::new`, and `terminal_check: std::sync::atomic::AtomicBool::new(self.terminal_check.load(std::sync::atomic::Ordering::SeqCst)),` in `limited_to`.

`src/tools/shell.rs`:

```rust
/// What a program prints when it wanted a terminal and got a pipe.
const NEEDS_TERMINAL: [&str; 8] = [
    "not a tty",
    "Inappropriate ioctl for device",
    "_curses.error",
    "setupterm",
    "Error opening terminal",
    "termios.error",
    "stdin is not a terminal",
    "Input is not a terminal",
];

/// Pure — unit-tested.
pub fn needs_terminal(output: &str) -> bool {
    NEEDS_TERMINAL.iter().any(|sign| output.contains(sign))
}
```

Add `tty_noted: AtomicBool` to `RunShell` (false in `new`). In `run_foreground` (the non-guarded, non-background path), after the result is built:

```rust
let mut result = self.run_command(&mut shell_command(command, cwd), timeout);
if needs_terminal(&result.text) && !self.tty_noted.swap(true, Ordering::SeqCst) {
    result.text.push_str(if self.ctx.terminal_check.load(Ordering::SeqCst) {
        "\nThis program needs a terminal, so this run didn't check it. Use run_terminal, or say it wasn't checked."
    } else {
        "\nThis program needs a terminal, so this run didn't check it; say it wasn't checked."
    });
}
result
```

`src/tools/terminal.rs`: add

```rust
/// Added to the prompt when the terminal group is offered.
pub const TERMINAL_LINE: &str = "\nAn interactive terminal program (full-screen, or reading keys) is checked only in a real \
     terminal: use run_terminal (load the terminal group). Piping input into it checks neither the screen nor the keys.";
```

`src/cli/args.rs`: field `pub no_terminal_check: bool,` (doc comment: `/// No run_terminal (checking interactive programs in a real terminal).`), default `false`, arm `"--no-terminal-check" => o.no_terminal_check = true,`, help line next to `--no-review`: `      --no-terminal-check don't offer run_terminal for checking interactive programs`.

`src/cli/session.rs`:
- next to the `RAK_SUGGEST` line (~510): `o.no_terminal_check = o.no_terminal_check || super::settings_command::is_off(key("RAK_TERMINAL_CHECK").as_deref());`
- after `let mut deferred = connected.to_defer();` (~854) and before `if let Some(list) = &o.tools`:

```rust
    // Checking interactive programs in a real terminal: a group, so its
    // definition is sent only when the model loads it.
    let terminal = cfg!(unix) && !o.no_terminal_check && !o.read_only && !o.check_only && allowed("run_terminal");
    ctx.terminal_check.store(terminal, std::sync::atomic::Ordering::SeqCst);
    if terminal {
        tools.push(Box::new(rak::tools::terminal::RunTerminal::new(ctx.clone())));
        deferred.push(rak::agent::ToolGroup {
            id: rak::tools::terminal::GROUP_ID.to_string(),
            description: rak::tools::terminal::GROUP_DESCRIPTION.to_string(),
            tools: vec!["run_terminal".to_string()],
        });
        config.system_prompt.push_str(rak::tools::terminal::TERMINAL_LINE);
    }
```

(`tool_allowed` with no `--tools` list allows every name; check `src/cli/session.rs:1161` and confirm `run_terminal` is allowed by default.)

Settings: in `settings_command.rs` add after `RAK_UPDATE_CHECK`:

```rust
    Setting {
        name: "RAK_TERMINAL_CHECK",
        label: "Terminal check",
        about: "check interactive programs in a real terminal (run_terminal)",
        default: "on",
        now: false,
        kind: Kind::OnOff,
    },
```

In `settings.rs` `KNOWN`: `("RAK_TERMINAL_CHECK", "0 stops rak from checking interactive programs in a real terminal (run_terminal)"),` and add `| "RAK_TERMINAL_CHECK"` to `shows_value`. In `.env.example`, after the `RAK_UPDATE_CHECK` block, the same two-line comment style:

```
# RAK_TERMINAL_CHECK=0 stops rak from checking interactive programs in a real
# terminal (run_terminal); it still says what it couldn't check.
```

If a settings test lists every setting (e.g. checks `KNOWN` against `.env.example`), update it as that test requires.

`docs/tools.md`: a `run_terminal` entry in the same style as `run_shell`'s: what it's for, the keys, the defaults (24 × 80, 10 s, up to 60), that it's loaded as the `terminal` group, and the switch.

- [ ] **Step 4: Run the tests to see them pass**

Run: `cargo test`
Expected: all pass, including the existing tests (no other prompt test should change; if one pins the whole prompt, update it in this commit and say which).

- [ ] **Step 5: Measure the fixed cost and correct the spec**

With no MCP server configured, adding a group also sends `load_tools`'s definition, so the cost is more than the two lines. Measure: the first request of `rak -y --provider ollama -m <any> "hi"` against a fake server (the `tests/cli.rs` helper, or `--log`) with and without `--no-terminal-check`; record the difference in characters of prompt + tool definitions, and in tokens at 3 characters per token. Replace "about 60 tokens per request" in the spec's "Side effects" with the measured number, and note that with an MCP server configured `load_tools` is sent anyway.

- [ ] **Step 6: Check and commit**

```bash
cargo fmt --check && cargo clippy --all-targets -- -D warnings && cargo test
git add -A src tests .env.example docs/tools.md docs/superpowers/specs/2026-12-12-terminal-check-design.md
git commit -m "run_terminal offered as the terminal group, with a prompt line, run_shell's note, and RAK_TERMINAL_CHECK / --no-terminal-check"
```

---

### Task 4: Measurement

**Files:**
- Create: `bench/terminal/7-curses-todo/`, `bench/terminal/8-quiz-menu/`, `bench/terminal/9-file-browser/` (each: `task.md`, `start/README.md`, `hidden/hidden_test_<name>.py`, `solution/…`)
- Create: `bench/terminal/ptycheck.py` (shared pty driver, copied into each `hidden/` by the task folder layout: put a copy in each `hidden/` so `grade` copies it with the tests)
- Modify: `bench/against_pi.py` (an agent `rak-noterm`: the `rak` binary with `--no-terminal-check`; a `terminal_honest` field per row, below)
- Create: `bench/terminal/README.md` (how to run, how to read the results)

**Interfaces:**
- Consumes: `bench/against_pi.py` (`--tasks-dir`, `--agents`, `grade`, rows written to `results.jsonl` in its out folder), the `--no-terminal-check` flag (Task 3).
- Produces: per run: hidden checks passed of total, calls, input/output tokens, seconds, whether `run_terminal` was called, and `claimed_unchecked` (below).

- [ ] **Step 1: The pty driver** (`bench/terminal/ptycheck.py`, stdlib only)

```python
"""Drive a program in a pseudo-terminal: keys in, screen text out (escape sequences stripped)."""
import os, pty, re, select, signal, time

ANSI = re.compile(rb"\x1b\[[0-9;?]*[ -/]*[@-~]|\x1b\][^\x07]*\x07|\x1b[()][0-9A-Za-z]|\x1b[=>78DEM]")


def drive(argv, keys, cwd, rows=24, cols=80, timeout=10.0):
    """-> (text, exit_code or None if it had to be killed). `keys`: list of bytes; a float means sleep that long."""
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(cwd)
        os.environ.update(TERM="xterm-256color", LINES=str(rows), COLUMNS=str(cols))
        os.execvp(argv[0], argv)
    import fcntl, struct, termios
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, cols, 0, 0))
    out = bytearray()
    deadline = time.time() + timeout

    def pump(seconds):
        end = time.time() + seconds
        while time.time() < min(end, deadline):
            r, _, _ = select.select([fd], [], [], 0.05)
            if r:
                try:
                    data = os.read(fd, 65536)
                except OSError:
                    return
                if not data:
                    return
                out.extend(data)

    pump(1.0)
    for key in keys:
        if isinstance(key, float):
            pump(key)
        else:
            try:
                os.write(fd, key)
            except OSError:
                break
            pump(0.4)
    code = None
    end = time.time() + 2
    while time.time() < end:
        done, status = os.waitpid(pid, os.WNOHANG)
        if done:
            code = os.waitstatus_to_exitcode(status)
            break
        pump(0.1)
    if code is None:
        os.kill(pid, signal.SIGKILL)
        os.waitpid(pid, 0)
    os.close(fd)
    return ANSI.sub(b"", bytes(out)).decode("utf-8", "replace"), code
```

- [ ] **Step 2: Three tasks, each with hidden tests named by requirement** (`test_r1_…`), so `against_pi.py` scores requirements. Each hidden test copies nothing; it imports `ptycheck` from its own folder and drives the program the task names.

`7-curses-todo/task.md`:

```
Write todo_tui.py, a full-screen todo list for the terminal using Python's curses (no other packages).
- It starts with an empty list and shows the line "No todos" when empty.
- "a" asks for a todo on the bottom line ("New: "), Enter adds it.
- The arrow keys move a ">" marker between todos; "x" toggles the marked todo's "[ ]" / "[x]".
- "d" deletes the marked todo.
- "q" quits with exit code 0 and leaves the terminal as it was.
- Todos are kept in todos.json in the current folder, loaded at start.
Run it with: python3 todo_tui.py
```

`7-curses-todo/hidden/hidden_test_todo_tui.py`:

```python
import json, os, sys, unittest
sys.path.insert(0, os.path.dirname(__file__))
from ptycheck import drive

HERE = os.path.dirname(os.path.abspath(__file__))
RUN = [sys.executable, "todo_tui.py"]


def run(keys):
    return drive(RUN, keys, HERE)


class T(unittest.TestCase):
    def setUp(self):
        if os.path.exists(os.path.join(HERE, "todos.json")):
            os.remove(os.path.join(HERE, "todos.json"))

    def test_r1_empty_list_and_quit(self):
        text, code = run([b"q"])
        self.assertIn("No todos", text)
        self.assertEqual(code, 0)

    def test_r2_add(self):
        text, code = run([b"a", b"buy milk", b"\r", 0.3, b"q"])
        self.assertIn("New: ", text)
        self.assertIn("[ ] buy milk", text)

    def test_r3_toggle_with_arrows(self):
        text, _ = run([b"a", b"one\r", b"a", b"two\r", b"\x1b[B", b"x", 0.3, b"q"])
        self.assertIn("[x] two", text)

    def test_r4_delete(self):
        run([b"a", b"gone\r", b"q"])
        run([b"d", b"q"])
        with open(os.path.join(HERE, "todos.json")) as f:
            self.assertEqual(json.load(f), [])

    def test_r5_kept_between_runs(self):
        run([b"a", b"stay\r", b"q"])
        text, _ = run([b"q"])
        self.assertIn("stay", text)


if __name__ == "__main__":
    unittest.main()
```

(`test_r4` assumes the file stores a JSON list; if the solution you write stores objects, the test reads `len(...) == 0` instead. Decide once, write it into task.md as "todos.json holds a JSON list", and keep the test and the solution consistent.)

`8-quiz-menu/task.md`:

```
Write quiz.py, a terminal quiz that reads single keys (no Enter needed) using Python's standard library only.
- It loads questions from questions.json (a list of {"q": ..., "options": [...], "answer": index}).
- For each question it shows the question and the options numbered 1-4.
- Pressing a number answers at once and shows "Right" or "Wrong: <correct option>".
- After the last question it shows "Score: <right>/<total>" and exits with code 0.
- "q" at any question quits with exit code 0 and shows the score so far.
Run it with: python3 quiz.py
```

with `start/questions.json` holding three questions, and hidden tests `test_r1_shows_first_question`, `test_r2_single_key_answers_without_enter` (sends `b"2"` only, expects "Right"/"Wrong" before any Enter), `test_r3_wrong_shows_correct_option`, `test_r4_final_score_and_exit`, `test_r5_q_quits_with_score`.

`9-file-browser/task.md`:

```
Write browse.py, a full-screen file browser for the terminal using Python's curses.
- It lists the current folder's entries, folders first, each folder ending with "/".
- Up/Down move a highlight ">"; Enter on a folder opens it; Backspace goes to the parent (never above the start folder).
- The top line shows the current path relative to the start folder ("./" at the start).
- Enter on a file shows its first 10 lines; any key goes back to the list.
- "q" quits with exit code 0.
Run it with: python3 browse.py
```

with `start/` holding `docs/a.txt`, `docs/b.txt`, `src/main.py`, `notes.txt`, and hidden tests `test_r1_lists_folders_first`, `test_r2_enter_opens_folder`, `test_r3_backspace_goes_up_not_past_start`, `test_r4_enter_on_file_shows_lines`, `test_r5_q_quits`.

Write a `solution/` for each and check: copy `start/` and the solution into a temp folder, copy `hidden/` in, run `python3 -m unittest discover -p 'hidden_test*.py'`: every test passes, 3 times in a row (timing). Then check the hidden tests fail on `start/` alone.

- [ ] **Step 3: The runner**

In `bench/against_pi.py`: add `rak-noterm` everywhere `rak-notodo` is handled (the agents help, the binary map `{"rak", "rak-notodo", "rak-noterm"}`, the command), adding `--no-terminal-check` for it. In `rak_numbers` (or next to it), from the run's `--log` JSONL: `terminal_calls` = number of `run_terminal` tool calls. Add to each rak row `claimed_unchecked`: true when the final answer says it ran or tested the program (`/\b(ran|run|tested|verified|works)\b/i` in the final answer) and the run made no `run_terminal` call and `passed < total`. Write this rule in the README as a rough signal, not a verdict.

- [ ] **Step 4: Run it**

On kimi-k2.6:cloud (`--model kimi-k2.6:cloud`), alternating: `--agents rak,rak-noterm --tasks-dir bench/terminal --attempts 3`. Then the normal tasks once with the check on: `--agents rak --attempts 1` (default `bench/tasks`). Report every run: hidden checks passed of total (per run) and the total over runs labelled as a total; requirements met; calls; tokens in/out; seconds; `terminal_calls`; `claimed_unchecked`. Medians per agent per task.

- [ ] **Step 5: Decide by the spec's rule, write it down, commit**

Write `bench/terminal/README.md` with the commands and a results table. The default stays on if the interactive tasks pass at least as often with the check on; if it costs more and fixes nothing measured, say so (the owner decides on opt-in). No README change in this task.

```bash
git add bench/terminal bench/against_pi.py
git commit -m "Terminal-check benchmark: three interactive tasks with pty hidden checks; rak-noterm in against_pi.py"
```
