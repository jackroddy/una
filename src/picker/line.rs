use crate::input::Key;

/// The shell's line.
#[derive(Debug)]
pub(crate) struct Line {
    pub text: String,

    /// The caret, as a byte offset into `text`.
    pub caret: usize,
}

impl Line {
    pub(crate) fn new() -> Line {
        Line {
            text: String::new(),
            caret: 0,
        }
    }

    /// Empties the line for the next command.
    pub(crate) fn clear(&mut self) {
        *self = Line::new();
    }

    /// Puts `text` in place of the line, with the caret at `caret`, as
    /// completion and the history do.
    pub(crate) fn set(&mut self, text: &str, caret: usize) {
        self.text = text.to_string();
        self.caret = caret.min(text.len());
    }

    /// Inserts `text` at the caret.
    pub(crate) fn insert(&mut self, text: &str) {
        self.text.insert_str(self.caret, text);
        self.caret += text.len();
    }

    /// A key that types no text. Ctrl+W and Ctrl+U delete the word and the
    /// text before the caret.
    pub(crate) fn key(&mut self, key: Key, ctrl: bool) {
        let caret = self.caret;
        match (key, ctrl) {
            (Key::Left, _) => self.caret = self.before(caret),
            (Key::Right, _) => self.caret = self.after(caret),
            (Key::Home, _) => self.caret = 0,
            (Key::End, _) => self.caret = self.text.len(),
            (Key::Backspace, false) => self.delete(self.before(caret), caret),
            (Key::Delete, _) => self.delete(caret, self.after(caret)),
            (Key::Char('w') | Key::Backspace, true) => {
                let start = self.text[..caret].trim_end().len();
                let start = self.text[..start]
                    .rfind(char::is_whitespace)
                    .map_or(0, |i| i + 1);
                self.delete(start, caret);
            }
            (Key::Char('u'), true) => self.delete(0, caret),
            _ => {}
        }
    }

    fn delete(&mut self, start: usize, end: usize) {
        self.text.replace_range(start..end, "");
        self.caret = start;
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ctrl_w_and_ctrl_u_delete_the_word_and_the_text_before_the_caret() {
        let mut line = Line::new();
        line.insert("cd my notes");
        line.key(Key::Char('w'), true);
        assert_eq!(line.text, "cd my ");
        line.key(Key::Char('u'), true);
        assert_eq!(line.text, "");
    }

    #[test]
    fn backspace_delete_and_the_arrows_edit_around_the_caret() {
        let mut line = Line::new();
        line.insert("lsx");
        line.key(Key::Left, false);
        line.key(Key::Backspace, false);
        assert_eq!((line.text.as_str(), line.caret), ("lx", 1));
        line.key(Key::Delete, false);
        assert_eq!(line.text, "l");
        line.key(Key::Home, false);
        line.insert("é");
        line.key(Key::Left, false);
        assert_eq!(line.caret, 0);
        line.key(Key::End, false);
        assert_eq!(line.caret, line.text.len());
    }
}
