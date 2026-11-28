use std::ops::Range;

use super::editor::{self, Wrap};
use super::route::Typed;
use super::{Id, Length, Look, Signal, Spec, Ui};
use crate::grid::{Point, Rect};
use crate::input::{Cursor, Key, KeyEvent};
use crate::text::{char_columns, columns};
use crate::theme::Rgba;

/// What a `field` did in this frame.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct FieldSignal {
    pub signal: Signal,
    pub changed: bool,

    /// Enter was pressed.
    pub submitted: bool,

    /// Escape was pressed.
    pub cancelled: bool,
}

/// The caret and the other end of the selection, as byte offsets into
/// the text.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub(super) struct Selection {
    pub(super) anchor: usize,
    pub(super) caret: usize,
}

impl Selection {
    pub(super) fn at(caret: usize) -> Selection {
        Selection {
            anchor: caret,
            caret,
        }
    }

    pub(super) fn range(self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    fn is_empty(self) -> bool {
        self.anchor == self.caret
    }

    /// The selection moved onto `text`, which the app may have changed
    /// since the last frame.
    fn within(self, text: &str) -> Selection {
        let boundary = |mut i: usize| {
            i = i.min(text.len());
            while !text.is_char_boundary(i) {
                i -= 1;
            }
            i
        };
        Selection {
            anchor: boundary(self.anchor),
            caret: boundary(self.caret),
        }
    }
}

/// A field's or an editor's state from frame to frame.
#[derive(Clone, Copy, Default)]
pub(super) struct FieldState {
    pub(super) selection: Selection,

    /// The first column of a field's text in view.
    pub(super) scroll: usize,

    /// The left button was held on the box.
    pub(super) held: bool,

    /// The column Up and Down keep to in an editor, from the first of a
    /// run of them.
    pub(super) goal: Option<usize>,
}

/// What the keys pressed on a field did, besides moving its caret.
#[derive(Default)]
pub(super) struct Keyed {
    pub(super) changed: bool,

    /// Text Ctrl+C or Ctrl+X took for the clipboard.
    pub(super) copied: Option<String>,
    pub(super) submitted: bool,
    pub(super) cancelled: bool,
}

/// The boundary one column step after `i`: past the next character and
/// the marks of no width that follow it.
fn next(text: &str, i: usize) -> usize {
    (text[i..].char_indices().skip(1))
        .find(|&(_, character)| char_columns(character) > 0)
        .map_or(text.len(), |(j, _)| i + j)
}

/// The boundary one column step before `i`.
pub(super) fn previous(text: &str, i: usize) -> usize {
    (text[..i].char_indices().rev())
        .find(|&(_, character)| char_columns(character) > 0)
        .map_or(0, |(j, _)| j)
}

/// A letter, digit or underscore, or a mark of no width that joins the
/// character before it.
fn is_word(character: char) -> bool {
    character.is_alphanumeric() || character == '_' || char_columns(character) == 0
}

/// The start of the word before `i`, past what lies between.
fn word_start(text: &str, i: usize) -> usize {
    let before = text[..i].trim_end_matches(|character| !is_word(character));
    before.trim_end_matches(is_word).len()
}

/// The end of the word after `i`, past what lies between.
fn word_end(text: &str, i: usize) -> usize {
    let after = text[i..].trim_start_matches(|character| !is_word(character));
    text.len() - after.trim_start_matches(is_word).len()
}

/// The run of word characters, or of other characters, that holds the
/// character starting at `i`.
fn run_around(text: &str, i: usize) -> Selection {
    let Some(first) = text[i..].chars().next() else {
        return Selection::at(i);
    };
    let same = |character: char| is_word(character) == is_word(first);
    Selection {
        anchor: text[..i].trim_end_matches(same).len(),
        caret: text.len() - text[i..].trim_start_matches(same).len(),
    }
}

/// The boundary nearest `column`, a distance in cells from the text's start.
pub(super) fn nearest(text: &str, column: f64) -> usize {
    let mut start = 0.0;
    for (i, character) in text.char_indices() {
        let width = char_columns(character) as f64;
        if width > 0.0 && column < start + width / 2.0 {
            return i;
        }
        start += width;
    }
    text.len()
}

/// The start of the character drawn over `column`, or the text's end
/// past its last.
pub(super) fn under(text: &str, column: f64) -> usize {
    let mut start = 0.0;
    for (i, character) in text.char_indices() {
        let width = char_columns(character) as f64;
        if width > 0.0 && column < start + width {
            return i;
        }
        start += width;
    }
    text.len()
}

/// The first column to show of a text `total` columns wide in `room`
/// columns: `scroll`, moved only as far as it takes to show the caret at
/// column `caret` with a free cell after it.
fn scrolled(scroll: usize, caret: usize, total: usize, room: usize) -> usize {
    if room == 0 {
        return 0;
    }
    let most = (total + 1).saturating_sub(room);
    (scroll.min(most).min(caret)).max((caret + 1).saturating_sub(room))
}

/// `text` on one line, with each line break and other control character
/// made a space.
pub(super) fn one_line(text: &str) -> String {
    (text.replace("\r\n", "\n").chars())
        .map(|character| {
            if character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

/// Puts `typed` in place of the selection, and returns whether the text changed.
pub(super) fn insert(text: &mut String, selection: &mut Selection, typed: &str) -> bool {
    let range = selection.range();
    let changed = !range.is_empty() || !typed.is_empty();
    text.replace_range(range.clone(), typed);
    *selection = Selection::at(range.start + typed.len());
    changed
}

/// Applies one key press to `text` and its selection. `clipboard` is what
/// Ctrl+V pastes.
pub(super) fn press(
    text: &mut String,
    selection: &mut Selection,
    key: &KeyEvent,
    clipboard: Option<&str>,
    keyed: &mut Keyed,
) {
    let mods = key.mods;
    if mods.alt || mods.logo {
        return;
    }
    let caret = selection.caret;
    let range = selection.range();
    let collapse = !mods.shift && !selection.is_empty();
    let to = match (key.key, mods.ctrl) {
        (Key::Enter, _) if mods.shift => return,
        (Key::Enter, _) => {
            keyed.submitted = true;
            return;
        }
        (Key::Escape, _) => {
            keyed.cancelled = true;
            return;
        }
        (Key::Left, false) if collapse => range.start,
        (Key::Right, false) if collapse => range.end,
        (Key::Left, false) => previous(text, caret),
        (Key::Right, false) => next(text, caret),
        (Key::Left, true) => word_start(text, caret),
        (Key::Right, true) => word_end(text, caret),
        (Key::Home, _) => 0,
        (Key::End, _) => text.len(),
        (Key::Backspace | Key::Delete, ctrl) => {
            let gone = match (key.key, ctrl) {
                _ if !selection.is_empty() => range,
                (Key::Backspace, false) => previous(text, caret)..caret,
                (Key::Backspace, true) => word_start(text, caret)..caret,
                (_, false) => caret..next(text, caret),
                (_, true) => caret..word_end(text, caret),
            };
            *selection = Selection {
                anchor: gone.start,
                caret: gone.end,
            };
            keyed.changed |= insert(text, selection, "");
            return;
        }
        (Key::Char('a'), true) => {
            *selection = Selection {
                anchor: 0,
                caret: text.len(),
            };
            return;
        }
        (Key::Char('c' | 'x'), true) => {
            if !selection.is_empty() {
                keyed.copied = Some(text[range].to_string());
                if key.key == Key::Char('x') {
                    keyed.changed |= insert(text, selection, "");
                }
            }
            return;
        }
        (Key::Char('v'), true) => {
            if let Some(clipboard) = clipboard {
                keyed.changed |= insert(text, selection, &one_line(clipboard));
            }
            return;
        }
        _ => return,
    };
    selection.caret = to;
    if !mods.shift {
        selection.anchor = to;
    }
}

/// What a field shows, in columns of its text from the first.
#[derive(PartialEq, Debug)]
struct View {
    /// The text with the composing text at the caret.
    shown: String,
    selected: Range<usize>,
    composing: Range<usize>,
    caret: usize,

    /// The first column in view.
    scroll: usize,
}

/// What a field holding `text` shows in `room` columns, with `composing`
/// at the caret, scrolled from `scroll` to keep the caret in view.
fn view(text: &str, selection: Selection, composing: &str, scroll: usize, room: usize) -> View {
    let caret = selection.caret;
    let composed = columns(composing);
    let column = |i: usize| columns(&text[..i]) + if i > caret { composed } else { 0 };
    let range = selection.range();
    let shown = [&text[..caret], composing, &text[caret..]].concat();
    let caret_column = column(caret) + composed;
    View {
        scroll: scrolled(scroll, caret_column, columns(&shown), room),
        shown,
        selected: column(range.start)..column(range.end),
        composing: column(caret)..column(caret) + composed,
        caret: caret_column,
    }
}

impl Ui {
    /// A one-line text field editing `text`, which shows `hint` greyed
    /// while it is empty.
    pub fn field(&mut self, id: Id, text: &mut String, hint: &str) -> FieldSignal {
        let id = if self.disabled { Id::NONE } else { id };
        let mut state = self.state::<FieldState>(id);
        let keyed = self.edit_field(id, text, &mut state, None);
        let side = self.style.px(self, self.style.padding);
        let cell = self.metrics.cell(self.style.face);
        let room = (self.rect(id)).map_or(0, |rect| {
            ((rect.width - 2 * side) / cell.width.max(1)).max(0) as usize
        });
        let composing = self.composing(id).unwrap_or_default();
        let view = view(text, state.selection, composing, state.scroll, room);
        state.scroll = view.scroll;
        state.held = self.signal(id).held;
        self.set_state(id, state);
        let signal = self.field_boxes(id, &view, hint);
        FieldSignal {
            signal,
            changed: keyed.changed,
            submitted: keyed.submitted,
            cancelled: keyed.cancelled,
        }
    }

    /// Applies what was typed and pressed on the box with this id to
    /// `text` and to the selection in `state`. `wrap` is how an editor's
    /// text is wrapped and scrolled, and `None` for a one-line field.
    pub(super) fn edit_field(
        &mut self,
        id: Id,
        text: &mut String,
        state: &mut FieldState,
        wrap: Option<Wrap>,
    ) -> Keyed {
        let shown_selection = state.selection.within(text);
        state.selection = shown_selection;
        let mut keyed = Keyed::default();
        if id == Id::NONE {
            return keyed;
        }
        let clean = if wrap.is_some() {
            editor::many_lines
        } else {
            one_line
        };
        for typed in self.take_typed(id) {
            match typed {
                Typed::Key(key) => {
                    let clipboard = self.clipboard.as_deref();
                    match wrap {
                        Some(wrap) => {
                            editor::press(text, state, &key, clipboard, &mut keyed, wrap.columns);
                        }
                        None => press(text, &mut state.selection, &key, clipboard, &mut keyed),
                    }
                }
                Typed::Text(typed) if !typed.is_empty() => {
                    state.goal = None;
                    keyed.changed |= insert(text, &mut state.selection, &clean(&typed));
                }
                Typed::Text(_) => {}
            }
        }

        let signal = self.signal(id);
        let pad = self.field_pad();
        let cell = self.metrics.cell(self.style.face);
        let scroll = state.scroll as f64;
        let place = |text: &str, at: (f64, f64), pick: fn(&str, f64) -> usize| {
            let column = (at.0 - pad[0] as f64) / cell.width.max(1) as f64;
            match wrap {
                None => pick(text, column + scroll),
                Some(wrap) => {
                    let row = (at.1 - pad[1] as f64) / cell.height.max(1) as f64;
                    editor::at_point(text, wrap, row, column, pick)
                }
            }
        };
        let keyed_selection = state.selection;
        let selection = &mut state.selection;
        if let Some(at) = signal.at {
            if signal.pressed {
                selection.caret = place(text, at, nearest);
                if !self.mods().shift {
                    selection.anchor = selection.caret;
                }
            }
            if (signal.held || state.held) && signal.dragged != (0.0, 0.0) {
                selection.caret = place(text, at, nearest);
            }
            if signal.double_clicked {
                *selection = run_around(text, place(text, at, under));
            }
            if signal.middle_clicked {
                *selection = Selection::at(place(text, at, nearest));
                if let Some(primary) = self.primary.as_deref() {
                    keyed.changed |= insert(text, selection, &clean(primary));
                }
                self.focus(id);
            }
        }
        if state.selection != keyed_selection {
            state.goal = None;
        }

        if let Some(copied) = &keyed.copied {
            self.set_clipboard(copied);
        }
        let selection = state.selection;
        let released = state.held && !signal.held;
        if !signal.held && !selection.is_empty() && (selection != shown_selection || released) {
            self.set_primary(&text[selection.range()]);
        }
        keyed
    }

    /// The padding inside a field: the style's padding at the sides, and
    /// the rest of a row above and below a line of text.
    pub(super) fn field_pad(&self) -> [i32; 4] {
        let style = self.style;
        let cell = self.metrics.cell(style.face);
        let side = style.px(self, style.padding);
        let spare = (style.px(self, style.row) - cell.height).max(0);
        [side, spare / 2, side, spare - spare / 2]
    }

    /// The look of a field's box, and the colour of its text.
    pub(super) fn field_look(&self) -> (Look, Rgba) {
        let plain = if self.disabled {
            self.style.disabled
        } else {
            self.style.plain
        };
        let look = Look {
            border: Some(self.palette.border),
            ..plain
        };
        (look, plain.text.unwrap_or(self.palette.foreground))
    }

    /// Builds the boxes of the field with this id showing `view`, and asks
    /// for an input method at its caret while it has focus.
    fn field_boxes(&mut self, id: Id, view: &View, hint: &str) -> Signal {
        let style = self.style;
        let cell = self.metrics.cell(style.face);
        let pad = self.field_pad();
        let spare = pad[1] + pad[3];
        let line = self.line();
        let x = |column: usize| (column as i32 - view.scroll as i32) * cell.width;
        let focused = id != Id::NONE && self.route.focus == id;
        if focused && let Some(rect) = self.rect(id) {
            self.requests.text_input = Some(Rect {
                x: rect.x + pad[0] + x(view.caret),
                y: rect.y + pad[1],
                width: line,
                height: cell.height,
            });
        }

        let (look, text_color) = self.field_look();
        let (shown, shown_color) = if view.shown.is_empty() {
            (hint, style.disabled.text.unwrap_or(self.palette.muted))
        } else {
            (view.shown.as_str(), text_color)
        };
        let fill = |color| Look {
            fill: Some(color),
            ..Look::default()
        };
        let cells = |columns: &Range<usize>| Spec {
            width: Length::Px(columns.len() as i32 * cell.width),
            height: Length::Px(cell.height),
            float: Some(Point {
                x: x(columns.start),
                y: 0,
            }),
            ..Spec::default()
        };
        let live = id != Id::NONE;
        let outer = Spec {
            id,
            width: Length::Fill(1),
            height: Length::Px(style.px(self, style.row) - spare),
            pad,
            face: style.face,
            radius: style.px(self, style.row_radius),
            look,
            focused: live.then_some(Look {
                border: style.focused.border.or(look.border),
                ..look
            }),
            click: live,
            focus: live,
            types: live,
            cursor: live.then_some(Cursor::Text),
            ..Spec::default()
        };
        let inner = Spec {
            width: Length::Fill(1),
            height: Length::Fill(1),
            clip: true,
            ..Spec::default()
        };
        let selection = self.palette.selection;
        let accent = self.palette.accent;
        self.group(outer, |ui| {
            ui.group(inner, |ui| {
                if !view.selected.is_empty() {
                    ui.leaf(Spec {
                        look: fill(selection),
                        ..cells(&view.selected)
                    });
                }
                let text = Spec {
                    width: Length::Text,
                    height: Length::Text,
                    face: style.face,
                    look: Look {
                        text: Some(shown_color),
                        ..Look::default()
                    },
                    ..cells(&(0..0))
                };
                ui.verbatim(text, shown);
                if !view.composing.is_empty() {
                    let mut underline = cells(&view.composing);
                    underline.height = Length::Px(line);
                    underline.float = underline.float.map(|at| Point {
                        y: cell.height - line,
                        ..at
                    });
                    ui.leaf(Spec {
                        look: fill(text_color),
                        ..underline
                    });
                }
                if focused {
                    ui.leaf(Spec {
                        width: Length::Px(line),
                        look: fill(accent),
                        ..cells(&(view.caret..view.caret))
                    });
                }
            });
        })
    }

    /// Selects all of `text` in the field with this id, from the next build.
    pub(super) fn select_all(&mut self, id: Id, text: &str) {
        let state = FieldState {
            selection: Selection {
                anchor: 0,
                caret: text.len(),
            },
            ..FieldState::default()
        };
        self.set_state(id, state);
    }

    /// A leaf showing all of `text`, a `##` mark included.
    pub(super) fn verbatim(&mut self, spec: Spec, text: &str) {
        let index = self.push(&spec);
        self.boxes[index].text = text.to_string();
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{
        self, click, frame, frames, frames_with_selections, move_to, press as press_at, release,
    };
    use super::super::*;
    use super::*;
    use crate::input::{Button, Event, Mods};
    use crate::scene::Shape;

    const WINDOW: Size = Size {
        width: 400,
        height: 300,
    };

    const PLAIN: Mods = Mods {
        ctrl: false,
        shift: false,
        alt: false,
        logo: false,
    };
    const CTRL: Mods = Mods {
        ctrl: true,
        ..PLAIN
    };
    const SHIFT: Mods = Mods {
        shift: true,
        ..PLAIN
    };
    const CTRL_SHIFT: Mods = Mods {
        ctrl: true,
        shift: true,
        ..PLAIN
    };

    fn key_with(key: Key, mods: Mods) -> KeyEvent {
        KeyEvent {
            mods,
            ..test::key(key)
        }
    }

    /// `text` with the caret at byte `caret` after `keys`, and what they did.
    fn edit(text: &str, caret: usize, keys: &[(Key, Mods)]) -> (String, Selection, Keyed) {
        let mut text = text.to_string();
        let mut selection = Selection::at(caret);
        let mut keyed = Keyed::default();
        for &(key, mods) in keys {
            let key = key_with(key, mods);
            press(
                &mut text,
                &mut selection,
                &key,
                Some("pasted\nline"),
                &mut keyed,
            );
        }
        (text, selection, keyed)
    }

    fn selected(anchor: usize, caret: usize) -> Selection {
        Selection { anchor, caret }
    }

    #[test]
    fn left_and_right_step_over_a_wide_character_in_one_move() {
        let text = "a日b";
        assert_eq!(next(text, 0), 1);
        assert_eq!(next(text, 1), 4);
        assert_eq!(next(text, 4), 5);
        assert_eq!(previous(text, 5), 4);
        assert_eq!(previous(text, 4), 1);
        assert_eq!(edit(text, 1, &[(Key::Right, PLAIN)]).1, Selection::at(4));
        assert_eq!(edit(text, 4, &[(Key::Backspace, PLAIN)]).0, "ab");
    }

    #[test]
    fn a_mark_of_no_width_moves_and_goes_with_the_character_before_it() {
        let text = "e\u{301}x";
        assert_eq!(next(text, 0), 3);
        assert_eq!(previous(text, 3), 0);
        assert_eq!(edit(text, 0, &[(Key::Delete, PLAIN)]).0, "x");
    }

    #[test]
    fn backspace_delete_left_right_home_and_end_do_what_they_do_in_any_field() {
        assert_eq!(edit("abc", 2, &[(Key::Backspace, PLAIN)]).0, "ac");
        assert_eq!(edit("abc", 0, &[(Key::Backspace, PLAIN)]).0, "abc");
        assert_eq!(edit("abc", 1, &[(Key::Delete, PLAIN)]).0, "ac");
        assert_eq!(edit("abc", 3, &[(Key::Delete, PLAIN)]).0, "abc");
        assert_eq!(edit("abc", 1, &[(Key::Left, PLAIN)]).1, Selection::at(0));
        assert_eq!(edit("abc", 0, &[(Key::Left, PLAIN)]).1, Selection::at(0));
        assert_eq!(edit("abc", 1, &[(Key::Right, PLAIN)]).1, Selection::at(2));
        assert_eq!(edit("abc", 3, &[(Key::Right, PLAIN)]).1, Selection::at(3));
        assert_eq!(edit("abc", 2, &[(Key::Home, PLAIN)]).1, Selection::at(0));
        assert_eq!(edit("abc", 1, &[(Key::End, PLAIN)]).1, Selection::at(3));
        let (_, _, keyed) = edit("abc", 2, &[(Key::Backspace, PLAIN)]);
        assert!(keyed.changed);
        let (_, _, keyed) = edit("abc", 2, &[(Key::Left, PLAIN)]);
        assert!(!keyed.changed);
    }

    #[test]
    fn ctrl_moves_and_deletes_by_words_of_letters_digits_and_underscores() {
        let text = "one two_3, four";
        assert_eq!(edit(text, 15, &[(Key::Left, CTRL)]).1, Selection::at(11));
        let twice = [(Key::Left, CTRL), (Key::Left, CTRL)];
        assert_eq!(edit(text, 15, &twice).1, Selection::at(4));
        assert_eq!(edit(text, 0, &[(Key::Right, CTRL)]).1, Selection::at(3));
        assert_eq!(edit(text, 3, &[(Key::Right, CTRL)]).1, Selection::at(9));
        assert_eq!(edit(text, 15, &[(Key::Backspace, CTRL)]).0, "one two_3, ");
        assert_eq!(edit(text, 9, &[(Key::Backspace, CTRL)]).0, "one , four");
        assert_eq!(edit(text, 3, &[(Key::Delete, CTRL)]).0, "one, four");
    }

    #[test]
    fn shift_with_a_movement_key_selects_and_ctrl_a_selects_all() {
        assert_eq!(edit("abcd", 1, &[(Key::Right, SHIFT)]).1, selected(1, 2));
        let keys = [(Key::Right, SHIFT), (Key::Right, SHIFT), (Key::Left, SHIFT)];
        assert_eq!(edit("abcd", 1, &keys).1, selected(1, 2));
        assert_eq!(edit("abcd", 2, &[(Key::Home, SHIFT)]).1, selected(2, 0));
        assert_eq!(
            edit("ab cd", 0, &[(Key::Right, CTRL_SHIFT)]).1,
            selected(0, 2)
        );
        assert_eq!(edit("abcd", 2, &[(Key::Char('a'), CTRL)]).1, selected(0, 4));
    }

    #[test]
    fn a_plain_move_ends_a_selection_at_its_near_side_and_an_edit_replaces_it() {
        let select = (Key::End, SHIFT);
        assert_eq!(
            edit("abcd", 1, &[select, (Key::Left, PLAIN)]).1,
            Selection::at(1)
        );
        assert_eq!(
            edit("abcd", 1, &[select, (Key::Right, PLAIN)]).1,
            Selection::at(4)
        );
        assert_eq!(edit("abcd", 1, &[select, (Key::Backspace, PLAIN)]).0, "a");
        assert_eq!(edit("abcd", 1, &[select, (Key::Delete, PLAIN)]).0, "a");
        let mut text = "abcd".to_string();
        let mut selection = selected(1, 3);
        assert!(insert(&mut text, &mut selection, "X"));
        assert_eq!((text.as_str(), selection), ("aXd", Selection::at(2)));
    }

    #[test]
    fn ctrl_c_copies_ctrl_x_cuts_and_ctrl_v_pastes_on_one_line() {
        let all = (Key::Char('a'), CTRL);
        let (text, _, keyed) = edit("abc", 0, &[all, (Key::Char('c'), CTRL)]);
        assert_eq!(
            (text.as_str(), keyed.copied.as_deref()),
            ("abc", Some("abc"))
        );
        assert!(!keyed.changed);
        let (text, _, keyed) = edit("abc", 0, &[all, (Key::Char('x'), CTRL)]);
        assert_eq!((text.as_str(), keyed.copied.as_deref()), ("", Some("abc")));
        assert!(keyed.changed);
        let (_, _, keyed) = edit("abc", 1, &[(Key::Char('c'), CTRL)]);
        assert_eq!(keyed.copied, None);
        let (text, selection, _) = edit("ab", 1, &[(Key::Char('v'), CTRL)]);
        assert_eq!(text, "apasted lineb");
        assert_eq!(selection, Selection::at(12));
        assert_eq!(one_line("a\r\nb\tc"), "a b c");
    }

    #[test]
    fn enter_submits_escape_cancels_and_alt_keys_do_nothing() {
        assert!(edit("a", 1, &[(Key::Enter, PLAIN)]).2.submitted);
        let (text, _, keyed) = edit("a", 1, &[(Key::Enter, SHIFT)]);
        assert!(text == "a" && !keyed.submitted && !keyed.changed);
        assert!(edit("a", 1, &[(Key::Escape, PLAIN)]).2.cancelled);
        let alt = Mods { alt: true, ..PLAIN };
        assert_eq!(edit("ab", 1, &[(Key::Backspace, alt)]).0, "ab");
    }

    #[test]
    fn a_column_maps_to_the_nearest_boundary_and_to_the_character_under_it() {
        let text = "a日b";
        assert_eq!(nearest(text, 0.4), 0);
        assert_eq!(nearest(text, 0.6), 1);
        assert_eq!(nearest(text, 1.9), 1);
        assert_eq!(nearest(text, 2.1), 4);
        assert_eq!(nearest(text, 9.0), 5);
        assert_eq!(under(text, 1.0), 1);
        assert_eq!(under(text, 2.9), 1);
        assert_eq!(under(text, 3.0), 4);
        assert_eq!(under(text, 9.0), 5);
    }

    #[test]
    fn a_word_is_the_run_of_word_characters_or_of_others_around_a_character() {
        let text = "ab_1  cd";
        assert_eq!(run_around(text, 2), selected(0, 4));
        assert_eq!(run_around(text, 4), selected(4, 6));
        assert_eq!(run_around(text, 8), Selection::at(8));
    }

    #[test]
    fn the_view_scrolls_only_as_far_as_it_takes_to_show_the_caret() {
        assert_eq!(scrolled(0, 5, 20, 10), 0);
        assert_eq!(scrolled(0, 12, 20, 10), 3);
        assert_eq!(scrolled(3, 8, 20, 10), 3);
        assert_eq!(scrolled(8, 4, 20, 10), 4);
        assert_eq!(scrolled(15, 3, 3, 10), 0);
        assert_eq!(scrolled(9, 20, 20, 10), 11);
    }

    #[test]
    fn composing_text_sits_at_the_caret_and_pushes_what_follows_it_along() {
        let shown = view("a日b", selected(4, 1), "かな", 0, 10);
        let expected = View {
            shown: "aかな日b".to_string(),
            selected: 1..7,
            composing: 1..5,
            caret: 5,
            scroll: 0,
        };
        assert_eq!(shown, expected);
        assert_eq!(view("abcdef", Selection::at(6), "", 0, 4).scroll, 3);
    }

    #[test]
    fn a_selection_moves_onto_text_the_app_shortened() {
        let selection = selected(2, 9).within("a日");
        assert_eq!(selection, selected(1, 4));
    }

    // ---

    /// Typing `text`, as a key that types it.
    fn typed(text: &str) -> Event {
        let character = text.chars().next().unwrap();
        Event::Key(KeyEvent {
            text: Some(text.to_string()),
            ..test::key(Key::Char(character))
        })
    }

    fn chord(key: Key, mods: Mods) -> Event {
        Event::Key(key_with(key, mods))
    }

    /// Where column `column` of the field's text is, in the window.
    fn column_at(column: f64) -> (f64, f64) {
        (7.0 + 10.0 * column, 10.0)
    }

    /// Runs `steps` on a field holding `text`, and returns its text and
    /// each frame with what the field signalled in it.
    fn run(
        text: &str,
        selections: [Option<&str>; 2],
        steps: Vec<(u64, Vec<Event>)>,
    ) -> (String, Vec<test::Frame>, Vec<FieldSignal>) {
        let mut text = text.to_string();
        let mut signals = Vec::new();
        let frames = frames_with_selections(WINDOW, selections, steps, |ui| {
            let id = ui.id("field");
            signals.push(ui.field(id, &mut text, "type here"));
        });
        (text, frames, signals)
    }

    /// The x and the text of each text drawn.
    fn texts(frame: &test::Frame) -> Vec<(i32, &str)> {
        (frame.scene.shapes.iter())
            .filter_map(|shape| match shape {
                Shape::Text { at, text, .. } => Some((at.x, text.as_str())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_click_puts_the_caret_at_the_nearest_character_and_typing_inserts_there() {
        let steps = vec![
            (0, vec![]),
            (10, click(column_at(2.2), 10)),
            (20, vec![typed("X"), typed("Y")]),
        ];
        let (text, frames, signals) = run("hello", [None, None], steps);
        assert_eq!(text, "heXYllo");
        assert!(signals[3].changed);
        assert!(!signals[1].changed);
        assert!(texts(&frames[2]).contains(&(7, "heXYllo")));
    }

    #[test]
    fn keys_and_typing_in_one_frame_apply_in_the_order_they_came() {
        let steps = vec![
            (0, vec![]),
            (10, click(column_at(0.0), 10)),
            (20, vec![typed("a"), chord(Key::Left, PLAIN), typed("b")]),
        ];
        let (text, _, _) = run("", [None, None], steps);
        assert_eq!(text, "ba");
    }

    #[test]
    fn a_drag_selects_and_sets_the_primary_selection_when_the_button_comes_up() {
        let steps = vec![
            (0, vec![]),
            (10, vec![press_at(column_at(1.0), 10)]),
            (20, vec![move_to(column_at(3.0))]),
            (30, vec![release(column_at(4.0), 30)]),
        ];
        let (_, frames, _) = run("abcdef", [None, None], steps);
        assert_eq!(frames[2].requests.primary, None);
        assert_eq!(frames[3].requests.primary.as_deref(), Some("bcd"));
    }

    #[test]
    fn a_double_click_selects_a_word() {
        let mut steps = vec![(0, vec![])];
        steps.push((10, click(column_at(5.5), 10)));
        steps.push((20, click(column_at(5.5), 20)));
        let (_, frames, _) = run("one two_2 three", [None, None], steps);
        assert_eq!(frames[2].requests.primary.as_deref(), Some("two_2"));
    }

    #[test]
    fn selecting_by_keys_sets_the_primary_selection_and_a_middle_click_pastes_it() {
        let middle = |pressed| Event::PointerButton {
            button: Button::Middle,
            pressed,
            at: column_at(1.0),
            time_ms: 30,
        };
        let steps = vec![
            (0, vec![]),
            (10, click(column_at(0.0), 10)),
            (20, vec![chord(Key::End, SHIFT)]),
            (30, vec![middle(true), middle(false)]),
        ];
        let (text, frames, signals) = run("ab", [None, Some("other")], steps);
        assert_eq!(frames[2].requests.primary.as_deref(), Some("ab"));
        assert_eq!(text, "aabb");
        assert!(signals[signals.len() - 2].changed);
    }

    #[test]
    fn a_middle_click_pastes_another_apps_primary_selection_at_the_pointer() {
        let middle = |pressed| Event::PointerButton {
            button: Button::Middle,
            pressed,
            at: column_at(1.0),
            time_ms: 10,
        };
        let steps = vec![(0, vec![]), (10, vec![middle(true), middle(false)])];
        let (text, _, _) = run("ab", [None, Some("x\ny")], steps);
        assert_eq!(text, "ax yb");
    }

    #[test]
    fn ctrl_c_puts_the_selection_on_the_clipboard_and_ctrl_v_pastes_it() {
        let steps = vec![
            (0, vec![]),
            (10, click(column_at(0.0), 10)),
            (
                20,
                vec![chord(Key::Right, SHIFT), chord(Key::Char('c'), CTRL)],
            ),
            (
                30,
                vec![chord(Key::End, PLAIN), chord(Key::Char('v'), CTRL)],
            ),
        ];
        let (text, frames, _) = run("ab", [Some("unused"), None], steps);
        assert_eq!(frames[2].requests.clipboard.as_deref(), Some("a"));
        assert_eq!(text, "aba");
    }

    #[test]
    fn ctrl_v_pastes_another_apps_clipboard() {
        let steps = vec![
            (0, vec![]),
            (10, click(column_at(1.0), 10)),
            (20, vec![chord(Key::Char('v'), CTRL)]),
        ];
        let (text, _, _) = run("ab", [Some("日本"), None], steps);
        assert_eq!(text, "a日本b");
    }

    #[test]
    fn the_caret_steps_over_a_wide_character_and_is_drawn_after_it() {
        let steps = vec![
            (0, vec![]),
            (10, click(column_at(0.0), 10)),
            (20, vec![chord(Key::Right, PLAIN), chord(Key::Right, PLAIN)]),
            (30, vec![typed("X")]),
        ];
        let (text, frames, _) = run("a日b", [None, None], steps);
        assert_eq!(text, "a日Xb");
        let accent = Palette::default().accent;
        let caret = (frames[2].scene.shapes.iter()).find_map(|shape| match shape {
            Shape::Rect { rect, color } if *color == accent => Some(*rect),
            _ => None,
        });
        assert_eq!(caret.map(|rect| (rect.x, rect.height)), Some((7 + 30, 20)));
    }

    #[test]
    fn composing_text_shows_underlined_at_the_caret_until_it_is_committed() {
        let steps = vec![
            (0, vec![]),
            (10, click(column_at(1.0), 10)),
            (20, vec![Event::Composing("かな".to_string())]),
            (
                30,
                vec![
                    Event::Text("仮名".to_string()),
                    Event::Composing(String::new()),
                ],
            ),
        ];
        let (text, frames, signals) = run("ab", [None, None], steps);
        assert_eq!(text, "a仮名b");
        // a frame with events is built twice, so frame 2's first build
        // is the fourth
        assert!(!signals[3].changed);
        assert!(signals[5].changed);
        assert!(texts(&frames[2]).contains(&(7, "aかなb")));
        let underline = (frames[2].scene.shapes.iter()).find_map(|shape| match shape {
            Shape::Rect { rect, .. } if rect.height == 1 && rect.width == 40 => Some(*rect),
            _ => None,
        });
        assert_eq!(underline.map(|rect| (rect.x, rect.y)), Some((17, 2 + 19)));
        assert!(texts(&frames[3]).contains(&(7, "a仮名b")));
    }

    #[test]
    fn text_longer_than_the_box_scrolls_sideways_to_keep_the_caret_in_view() {
        let long = "x".repeat(50);
        let steps = vec![
            (0, vec![]),
            (10, click(column_at(1.0), 10)),
            (20, vec![chord(Key::End, PLAIN)]),
            (30, vec![chord(Key::Home, PLAIN)]),
        ];
        let (_, frames, _) = run(&long, [None, None], steps);
        // 38 columns fit, and the caret at column 50 needs a cell
        assert_eq!(texts(&frames[2]), [(7 - 13 * 10, long.as_str())]);
        assert_eq!(texts(&frames[3]), [(7, long.as_str())]);
    }

    #[test]
    fn the_hint_shows_greyed_while_the_text_is_empty() {
        let mut text = String::new();
        let empty = frame(WINDOW, |ui| {
            let id = ui.id("field");
            ui.field(id, &mut text, "type here");
        });
        let muted = Palette::default().muted;
        assert!(empty.scene.shapes.iter().any(|shape| matches!(
            shape,
            Shape::Text { text, color, .. } if text == "type here" && *color == muted
        )));
        let mut text = "a##b".to_string();
        let full = frame(WINDOW, |ui| {
            let id = ui.id("field");
            ui.field(id, &mut text, "type here");
        });
        assert_eq!(texts(&full), [(7, "a##b")]);
    }

    #[test]
    fn an_input_method_is_asked_for_at_the_caret_only_while_the_field_has_focus() {
        let steps = vec![
            (0, vec![]),
            (10, click(column_at(1.0), 10)),
            (20, vec![]),
            (30, click((10.0, 34.0), 30)),
        ];
        let mut text = "ab".to_string();
        let frames = frames(WINDOW, steps, |ui| {
            let id = ui.id("field");
            ui.field(id, &mut text, "");
            ui.button("elsewhere");
        });
        assert_eq!(frames[0].requests.text_input, None);
        let caret = Rect {
            x: 17,
            y: 2,
            width: 1,
            height: 20,
        };
        assert_eq!(frames[1].requests.text_input, Some(caret));
        assert_eq!(frames[2].requests.text_input, Some(caret));
        assert_eq!(frames[3].requests.text_input, None);
    }

    #[test]
    fn enter_and_escape_are_signalled() {
        let steps = vec![
            (0, vec![]),
            (10, click(column_at(1.0), 10)),
            (20, vec![chord(Key::Enter, PLAIN)]),
            (30, vec![chord(Key::Escape, PLAIN)]),
        ];
        let (_, _, signals) = run("ab", [None, None], steps);
        assert!(signals[3].submitted && !signals[3].cancelled);
        assert!(signals[5].cancelled);
    }

    #[test]
    fn a_disabled_field_takes_no_input() {
        let mut text = "ab".to_string();
        let steps = vec![
            (0, vec![]),
            (10, click(column_at(1.0), 10)),
            (20, vec![typed("X")]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            let id = ui.id("field");
            ui.disabled(true, |ui| {
                ui.field(id, &mut text, "");
            });
        });
        assert_eq!(text, "ab");
        assert_eq!(frames[2].requests.text_input, None);
    }
}
