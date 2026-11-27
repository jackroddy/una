use std::ops::Range;

use crate::input::Key;

/// The shell's line, edited as readline edits a line in vi mode.
#[derive(Debug)]
pub(crate) struct Line {
    pub text: String,

    /// The caret, as a byte offset into `text`.
    pub caret: usize,
    pub mode: Mode,

    /// `d` or `c`, typed in normal mode and waiting for its motion.
    pending: Option<char>,

    /// The text and caret before each change, oldest first.
    undo: Vec<(String, usize)>,

    /// A change in insert mode joins the undo step its insert started.
    grouped: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Mode {
    Insert,
    Normal,
}

/// What kind of character a vi word is made of.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Blank,
    Word,
    Other,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Blank
    } else if c.is_alphanumeric() || c == '_' {
        Class::Word
    } else {
        Class::Other
    }
}

impl Line {
    pub(crate) fn new() -> Line {
        Line {
            text: String::new(),
            caret: 0,
            mode: Mode::Insert,
            pending: None,
            undo: Vec::new(),
            grouped: false,
        }
    }

    /// Empties the line for the next command, in insert mode.
    pub(crate) fn clear(&mut self) {
        *self = Line::new();
    }

    /// Puts `text` in place of the line, with the caret at `caret`, as
    /// completion and the history do.
    pub(crate) fn set(&mut self, text: &str, caret: usize) {
        self.save();
        self.text = text.to_string();
        self.caret = caret.min(text.len());
        self.settle();
    }

    /// Text typed or pasted: inserted in insert mode, and read as
    /// commands in normal mode.
    pub(crate) fn typed(&mut self, text: &str) {
        for c in text.chars() {
            match self.mode {
                Mode::Insert => self.insert(c.encode_utf8(&mut [0; 4])),
                Mode::Normal => self.command(c),
            }
        }
    }

    /// Inserts `text` at the caret, whatever the mode.
    pub(crate) fn insert(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.save();
        self.text.insert_str(self.caret, text);
        self.caret += text.len();
    }

    /// A key that types no text. Ctrl+W and Ctrl+U delete the word and the
    /// text before the caret in insert mode.
    pub(crate) fn key(&mut self, key: Key, ctrl: bool) {
        let caret = self.caret;
        match (key, ctrl, self.mode) {
            (Key::Escape, _, Mode::Insert) => {
                self.mode = Mode::Normal;
                self.grouped = false;
                self.caret = self.before(caret);
                self.settle();
            }
            (Key::Escape, _, Mode::Normal) => self.pending = None,
            (Key::Left, _, _) => self.caret = self.before(caret),
            (Key::Right, _, _) => self.caret = self.after(caret),
            (Key::Home, _, _) => self.caret = 0,
            (Key::End, _, _) => self.caret = self.text.len(),
            (Key::Backspace, false, Mode::Insert) => self.delete(self.before(caret)..caret),
            (Key::Backspace, false, Mode::Normal) => self.caret = self.before(caret),
            (Key::Delete, _, _) => self.delete(caret..self.after(caret)),
            (Key::Char('w') | Key::Backspace, true, Mode::Insert) => {
                let start = self.text[..caret].trim_end().len();
                let start = self.text[..start]
                    .rfind(char::is_whitespace)
                    .map_or(0, |i| i + 1);
                self.delete(start..caret);
            }
            (Key::Char('u'), true, Mode::Insert) => self.delete(0..caret),
            _ => {}
        }
        self.settle();
    }

    /// One character typed in normal mode.
    fn command(&mut self, c: char) {
        let caret = self.caret;
        if let Some(operator) = self.pending.take() {
            let range = if c == operator {
                Some(0..self.text.len())
            } else {
                self.motion_range(operator, c)
            };
            if let Some(range) = range {
                self.delete(range);
                if operator == 'c' {
                    self.change(self.caret);
                }
            }
            self.settle();
            return;
        }
        match c {
            'h' | 'l' | 'w' | 'b' | 'e' | '0' | '^' | '$' => {
                self.caret = self.motion(c).unwrap_or(caret);
            }
            'x' => self.delete(caret..self.after(caret)),
            'X' => self.delete(self.before(caret)..caret),
            'i' => self.start_insert(caret),
            'a' => self.start_insert(self.after(caret)),
            'A' => self.start_insert(self.text.len()),
            'I' => self.start_insert(self.first_blank_end()),
            'D' => self.delete(caret..self.text.len()),
            'C' => {
                self.delete(caret..self.text.len());
                self.change(caret);
            }
            's' => {
                self.delete(caret..self.after(caret));
                self.change(caret);
            }
            'S' => {
                self.delete(0..self.text.len());
                self.change(0);
            }
            'd' | 'c' => self.pending = Some(c),
            'u' => {
                if let Some((text, caret)) = self.undo.pop() {
                    self.text = text;
                    self.caret = caret;
                }
            }
            _ => {}
        }
        self.settle();
    }

    /// The text `operator` takes with `motion`. `cw` on a word stops at
    /// the word's end, as in vi, and `e` takes the character it ends on.
    fn motion_range(&self, operator: char, motion: char) -> Option<Range<usize>> {
        let caret = self.caret;
        let on_word = self
            .class_at(caret)
            .is_some_and(|class| class != Class::Blank);
        let to = match motion {
            'w' if operator == 'c' && on_word => self.after(self.word_end_from(caret)),
            'e' => self.after(self.motion('e')?),
            _ => self.motion(motion)?,
        };
        Some(caret.min(to)..caret.max(to))
    }

    /// Where a motion puts the caret, or `None` for a key that is not one.
    fn motion(&self, c: char) -> Option<usize> {
        let caret = self.caret;
        Some(match c {
            'h' => self.before(caret),
            'l' => self.after(caret),
            '0' => 0,
            '^' => self.first_blank_end(),
            '$' => self.text.len(),
            'w' => self.word_start_after(caret),
            'b' => self.word_start_before(caret),
            'e' => self.word_end_from(self.after(caret)),
            _ => return None,
        })
    }

    fn start_insert(&mut self, at: usize) {
        self.mode = Mode::Insert;
        self.caret = at;
        self.grouped = false;
    }

    /// Insert mode after a deletion, with what is typed next joining the
    /// deletion's undo step.
    fn change(&mut self, at: usize) {
        self.start_insert(at);
        self.grouped = true;
    }

    fn delete(&mut self, range: Range<usize>) {
        if range.is_empty() {
            return;
        }
        self.save();
        self.text.replace_range(range.clone(), "");
        self.caret = range.start;
    }

    /// Records the line before a change, unless the change joins the
    /// insert that made the last one.
    fn save(&mut self) {
        if !self.grouped {
            self.undo.push((self.text.clone(), self.caret));
        }
        self.grouped = self.mode == Mode::Insert;
    }

    /// Keeps the caret on a character in normal mode, as vi does.
    fn settle(&mut self) {
        self.caret = self.caret.min(self.text.len());
        if self.mode == Mode::Normal && self.caret == self.text.len() {
            self.caret = self.before(self.caret);
        }
    }

    fn before(&self, i: usize) -> usize {
        self.text[..i].char_indices().last().map_or(0, |(j, _)| j)
    }

    fn after(&self, i: usize) -> usize {
        self.text[i..]
            .chars()
            .next()
            .map_or(i, |c| i + c.len_utf8())
    }

    fn first_blank_end(&self) -> usize {
        self.text.len() - self.text.trim_start().len()
    }

    fn class_at(&self, i: usize) -> Option<Class> {
        self.text[i..].chars().next().map(class)
    }

    /// `w`: past the run under `i`, then past blanks.
    fn word_start_after(&self, mut i: usize) -> usize {
        if let Some(start) = self.class_at(i).filter(|&class| class != Class::Blank) {
            while self.class_at(i) == Some(start) {
                i = self.after(i);
            }
        }
        while self.class_at(i) == Some(Class::Blank) {
            i = self.after(i);
        }
        i
    }

    /// `b`: back past blanks, then to the start of the run before them.
    fn word_start_before(&self, mut i: usize) -> usize {
        while i > 0 && self.class_at(self.before(i)) == Some(Class::Blank) {
            i = self.before(i);
        }
        let Some(run) = (i > 0).then(|| self.class_at(self.before(i))).flatten() else {
            return i;
        };
        while i > 0 && self.class_at(self.before(i)) == Some(run) {
            i = self.before(i);
        }
        i
    }

    /// The last character of the run at or after `i`, past blanks.
    fn word_end_from(&self, mut i: usize) -> usize {
        while self.class_at(i) == Some(Class::Blank) {
            i = self.after(i);
        }
        let Some(run) = self.class_at(i) else {
            return self.before(i);
        };
        while self.class_at(self.after(i)) == Some(run) {
            i = self.after(i);
        }
        i
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A line holding `text` in normal mode, with the caret at `caret`.
    fn normal(text: &str, caret: usize) -> Line {
        let mut line = Line::new();
        line.typed(text);
        line.key(Key::Escape, false);
        line.caret = caret;
        line
    }

    fn after(line: &mut Line, keys: &str) -> (String, usize) {
        line.typed(keys);
        (line.text.clone(), line.caret)
    }

    #[test]
    fn escape_goes_to_normal_mode_with_the_caret_on_the_last_character() {
        let mut line = Line::new();
        line.typed("cd x");
        line.key(Key::Escape, false);
        assert_eq!(line.mode, Mode::Normal);
        assert_eq!(line.caret, 3);
    }

    #[test]
    fn h_l_0_and_dollar_move_the_caret_within_the_line() {
        let mut line = normal("cd notes", 3);
        assert_eq!(after(&mut line, "h").1, 2);
        assert_eq!(after(&mut line, "ll").1, 4);
        assert_eq!(after(&mut line, "$").1, 7);
        assert_eq!(after(&mut line, "l").1, 7);
        assert_eq!(after(&mut line, "0").1, 0);
    }

    #[test]
    fn w_and_b_move_by_vi_words_and_e_to_a_words_end() {
        let mut line = normal("cd ~/my-notes x", 0);
        let mut stops = Vec::new();
        for _ in 0..6 {
            stops.push(after(&mut line, "w").1);
        }
        assert_eq!(stops, [3, 5, 7, 8, 14, 14]);
        assert_eq!(after(&mut line, "b").1, 8);
        assert_eq!(after(&mut line, "b").1, 7);
        line.caret = 0;
        assert_eq!(after(&mut line, "e").1, 1);
        assert_eq!(after(&mut line, "e").1, 4);
    }

    #[test]
    fn x_deletes_under_the_caret_and_d_dollar_and_dd_delete_to_the_end_and_all() {
        let mut line = normal("cd notes", 3);
        assert_eq!(after(&mut line, "x"), ("cd otes".into(), 3));
        assert_eq!(after(&mut line, "D"), ("cd ".into(), 2));
        let mut line = normal("cd notes", 3);
        assert_eq!(after(&mut line, "d$"), ("cd ".into(), 2));
        assert_eq!(after(&mut line, "dd"), ("".into(), 0));
        let mut line = normal("cd a b", 0);
        assert_eq!(after(&mut line, "dw"), ("a b".into(), 0));
    }

    #[test]
    fn i_a_capital_a_and_capital_i_enter_insert_mode_at_their_places() {
        let mut line = normal("cd x", 3);
        line.typed("i");
        assert_eq!((line.mode, line.caret), (Mode::Insert, 3));
        assert_eq!(after(&mut line, "y").0, "cd yx");
        let mut line = normal("cd x", 0);
        assert_eq!(after(&mut line, "a!").0, "c!d x");
        let mut line = normal("cd x", 0);
        assert_eq!(after(&mut line, "A/").0, "cd x/");
        let mut line = normal("  cd x", 4);
        assert_eq!(after(&mut line, "I#").0, "  #cd x");
    }

    #[test]
    fn cw_changes_to_the_end_of_the_word_and_leaves_the_blank_after_it() {
        let mut line = normal("cd notes x", 3);
        line.typed("cw");
        assert_eq!(line.mode, Mode::Insert);
        assert_eq!(after(&mut line, "drafts").0, "cd drafts x");
        let mut line = normal("cd notes x", 0);
        assert_eq!(after(&mut line, "ccls").0, "ls");
        line.key(Key::Escape, false);
        assert_eq!(after(&mut line, "u").0, "cd notes x");
    }

    #[test]
    fn u_undoes_a_whole_insert_and_each_normal_mode_change() {
        let mut line = Line::new();
        line.typed("cd ");
        line.typed("notes");
        line.key(Key::Escape, false);
        line.typed("x");
        assert_eq!(line.text, "cd note");
        line.typed("u");
        assert_eq!(line.text, "cd notes");
        line.typed("u");
        assert_eq!(line.text, "");
        line.typed("u");
        assert_eq!(line.text, "");
    }

    #[test]
    fn ctrl_w_and_ctrl_u_delete_the_word_and_the_text_before_the_caret() {
        let mut line = Line::new();
        line.typed("cd my notes");
        line.key(Key::Char('w'), true);
        assert_eq!(line.text, "cd my ");
        line.key(Key::Char('u'), true);
        assert_eq!(line.text, "");
    }

    #[test]
    fn backspace_and_the_arrows_edit_in_insert_mode() {
        let mut line = Line::new();
        line.typed("lsx");
        line.key(Key::Left, false);
        line.key(Key::Backspace, false);
        assert_eq!((line.text.as_str(), line.caret), ("lx", 1));
        line.key(Key::Delete, false);
        assert_eq!(line.text, "l");
    }
}
