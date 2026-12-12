//! A small terminal emulator: what a full-screen program prints, turned into
//! the text a person would see. Enough for curses-style programs (cursor
//! moves, erasing, scroll regions, the alternate screen); colours and other
//! attributes are read and ignored, and anything unknown is skipped.

/// The longest CSI parameter string kept.
const MAX_PARAMS: usize = 64;

pub struct Screen {
    rows: usize,
    cols: usize,
    main: Vec<Vec<char>>,
    alt: Option<Vec<Vec<char>>>,
    /// DECCKM: the program asked for application cursor keys (curses' keypad mode).
    app_cursor: bool,
    /// What the alternate screen showed when the program last left it.
    left_full: Option<String>,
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
            app_cursor: false,
            left_full: None,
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

    /// Arrows should be sent as `ESC O x` (true) or `ESC [ x`.
    pub fn app_cursor_keys(&self) -> bool {
        self.app_cursor
    }

    /// The last full-screen view, once the program has left it (a curses
    /// program clears it on quit, so the final screen alone shows nothing).
    pub fn left_full_screen(&self) -> Option<&str> {
        self.left_full.as_deref()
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
                // Bounded: no real sequence needs more.
                0x30..=0x3f if self.params.len() < MAX_PARAMS => self.params.push(b as char),
                0x30..=0x3f => {}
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
        // A character cut short: shown as '?', and this byte read afresh.
        if !self.utf8.is_empty() && !(0x80..=0xbf).contains(&b) {
            self.utf8.clear();
            self.put('?');
        }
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
        let nums: Vec<usize> = self.params.trim_start_matches(['?', '>', '=']).split(';').map(|p| p.parse().unwrap_or(0)).collect();
        let n = |i: usize| nums.get(i).copied().filter(|&v| v > 0).unwrap_or(1);
        let mode = nums.first().copied().unwrap_or(0);
        let (rows, cols) = (self.rows, self.cols);
        self.wrap_pending = false;
        match f {
            'A' => self.row = self.row.saturating_sub(n(0)),
            'B' | 'e' => self.row = self.row.saturating_add(n(0)).min(rows - 1),
            'C' | 'a' => self.col = self.col.saturating_add(n(0)).min(cols - 1),
            'D' => self.col = self.col.saturating_sub(n(0)),
            'E' => (self.row, self.col) = (self.row.saturating_add(n(0)).min(rows - 1), 0),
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
                        (1, 'h') => self.app_cursor = true,
                        (1, 'l') => self.app_cursor = false,
                        (1049 | 1047 | 47, 'h') if self.alt.is_none() => {
                            if *m == 1049 {
                                self.saved = (self.row, self.col);
                            }
                            self.alt = Some(vec![self.blank(); rows]);
                        }
                        (1049 | 1047 | 47, 'l') if self.alt.is_some() => {
                            let view = self.text();
                            self.left_full = (!view.is_empty()).then_some(view);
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
    fn the_last_full_screen_view_is_kept_when_the_program_leaves_it() {
        let mut s = Screen::new(3, 10);
        assert_eq!(s.left_full_screen(), None);
        s.feed(b"$ \x1b[?1049h\x1b[Hmenu\r\n> item");
        assert_eq!(s.left_full_screen(), None, "still in it");
        s.feed(b"\x1b[?1049l");
        assert_eq!(s.text(), "$");
        assert_eq!(s.left_full_screen(), Some("menu\n> item"));
    }

    #[test]
    fn application_cursor_keys_are_tracked() {
        let mut s = Screen::new(1, 10);
        assert!(!s.app_cursor_keys());
        s.feed(b"\x1b[?1h");
        assert!(s.app_cursor_keys());
        s.feed(b"\x1b[?1l");
        assert!(!s.app_cursor_keys());
    }

    #[test]
    fn save_and_restore_the_cursor() {
        assert_eq!(screen(2, 10, b"ab\x1b7\x1b[2;1Hzz\x1b8c"), "abc\nzz");
    }

    #[test]
    fn huge_parameters_never_overflow() {
        for seq in [
            "\n\x1b[18446744073709551615B",
            "\x1b[18446744073709551615e",
            "\x1b[18446744073709551615E",
            "a\x1b[18446744073709551615C",
            "a\x1b[18446744073709551615a",
        ] {
            let mut s = Screen::new(3, 5);
            s.feed(seq.as_bytes());
            s.feed(b"z");
        }
        assert_eq!(screen(3, 5, b"a\x1b[18446744073709551615Cz"), "a   z");
    }

    #[test]
    fn invalid_utf8_does_not_eat_what_follows() {
        assert_eq!(screen(2, 10, b"x\xe2\x1b[2J\x1b[Hab"), "ab");
        assert_eq!(screen(1, 10, b"\xe2\x82z"), "?z");
    }

    #[test]
    fn a_very_long_parameter_list_is_bounded() {
        let mut bytes = b"\x1b[".to_vec();
        bytes.extend(std::iter::repeat_n(b'1', 100_000));
        bytes.extend(b"mok");
        assert_eq!(screen(1, 10, &bytes), "ok");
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
