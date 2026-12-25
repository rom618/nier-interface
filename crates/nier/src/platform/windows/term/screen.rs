use std::num::NonZeroU16;

/// Lines kept above the screen, the tmux default.
const HISTORY: usize = 2000;

/// What the terminal must answer to the questions a console or a program asks.
struct Replies(Vec<u8>);

impl vt100::Callbacks for Replies {
    fn unhandled_csi(&mut self, screen: &mut vt100::Screen, i1: Option<u8>, _: Option<u8>, params: &[&[u16]], c: char) {
        if i1.is_some() {
            return;
        }
        match (c, params.first().and_then(|p| p.first()).copied().unwrap_or(0)) {
            ('c', 0) => self.0.extend_from_slice(b"\x1b[?62;22c"),
            ('n', 5) => self.0.extend_from_slice(b"\x1b[0n"),
            ('n', 6) => {
                let (row, col) = screen.cursor_position();
                let col = col.min(screen.size().1.get() - 1);
                self.0.extend_from_slice(format!("\x1b[{};{}R", row + 1, col + 1).as_bytes());
            }
            _ => {}
        }
    }
}

pub struct Screen {
    parser: vt100::Parser<Replies>,
}

impl Screen {
    pub fn new(cols: NonZeroU16, rows: NonZeroU16) -> Self {
        Self { parser: vt100::Parser::new_with_callbacks(rows, cols, HISTORY, Replies(Vec::new())) }
    }

    /// Draws `bytes` and returns what is to be typed back.
    pub fn feed(&mut self, bytes: &[u8]) -> Vec<u8> {
        self.parser.process(bytes);
        std::mem::take(&mut self.parser.callbacks_mut().0)
    }

    pub fn bracketed_paste(&self) -> bool {
        self.parser.screen().bracketed_paste()
    }

    /// One line per row, right-trimmed, `history` lines from above the screen first. Wrapped rows stay apart.
    pub fn capture(&mut self, history: u32) -> String {
        let screen = self.parser.screen_mut();
        let (rows, cols) = (usize::from(screen.size().0.get()), screen.size().1.get());
        let mut out = String::new();
        let mut push = |line: String| {
            out.push_str(line.trim_end_matches(' '));
            out.push('\n');
        };
        let mut above = screen.scrollback_len().min(history as usize);
        while above > 0 {
            screen.set_scrollback(above);
            let take = above.min(rows);
            screen.rows(0, cols).take(take).for_each(&mut push);
            above -= take;
        }
        screen.set_scrollback(0);
        screen.rows(0, cols).for_each(&mut push);
        out
    }
}
