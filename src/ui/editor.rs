use std::ops::Range;

use super::field::{FieldSignal, FieldState, Keyed, insert, nearest, previous};
use super::scroll::NOTCH;
use super::{Flow, Id, Length, Look, Signal, Span, Spec, Ui, field, hash};
use crate::grid::{Point, Rect};
use crate::input::{Cursor, Key, KeyEvent};
use crate::panes::Axis;
use crate::text::{char_columns, columns};

/// How an editor's text is wrapped and scrolled.
#[derive(Clone, Copy)]
pub(super) struct Wrap {
    /// The columns a row holds.
    pub(super) columns: usize,

    /// The first row in view.
    pub(super) top: usize,
}

/// An editor's state from frame to frame.
#[derive(Clone, Copy, Default)]
struct EditorState {
    field: FieldState,

    /// The first row in view.
    top: usize,

    /// Wheel travel short of a whole row, kept for the next notch.
    carry: f64,

    /// The scroll bar took a column.
    bar: bool,
}

/// The rows of `text` wrapped at `width` columns, as byte ranges that
/// hold no line break. A row breaks after its last space, or inside a
/// word longer than a row. The spaces at a break stay at the end of the
/// row before it, past its width if they must.
pub(super) fn wrapped(text: &str, width: usize) -> Vec<Range<usize>> {
    let width = width.max(1);
    let mut rows = Vec::new();
    let mut line_start = 0;
    for line in text.split('\n') {
        let mut start = 0;
        let mut used = 0;

        // just past the last space of the row, and the columns up to it
        let mut space: Option<(usize, usize)> = None;
        for (i, character) in line.char_indices() {
            let cells = char_columns(character);
            if character == ' ' {
                used += cells;
                space = Some((i + 1, used));
                continue;
            }

            // a loop, for a wide character that still runs past the row
            // once the word before it has moved down
            while used > 0 && used + cells > width {
                let (end, before) = space.take().unwrap_or((i, used));
                rows.push(line_start + start..line_start + end);
                start = end;
                used -= before;
            }
            used += cells;
        }
        rows.push(line_start + start..line_start + line.len());
        line_start += line.len() + 1;
    }
    rows
}

/// The rows of `text` in an area `width` columns wide and `room` rows
/// high, and the columns they wrap at. When they overflow the area, they
/// wrap one column short, which the scroll bar takes.
fn lay_out(text: &str, width: usize, room: usize) -> (Vec<Range<usize>>, usize) {
    let rows = wrapped(text, width);
    if rows.len() <= room {
        return (rows, width);
    }
    let width = width.saturating_sub(1);
    (wrapped(text, width), width)
}

/// The row that shows the caret at byte `i`. At a break, it is the row
/// after the break.
fn row_of(rows: &[Range<usize>], i: usize) -> usize {
    rows.partition_point(|row| row.start <= i).saturating_sub(1)
}

/// The last place on `row` the caret can stand: the row's end, or before
/// its last character when the row runs on into the next.
fn last_caret(text: &str, row: &Range<usize>) -> usize {
    if row.end == text.len() || text[row.end..].starts_with('\n') {
        row.end
    } else {
        previous(text, row.end).max(row.start)
    }
}

/// The boundary `pick` finds on `row` at `column` cells from its start.
fn on_row(text: &str, row: &Range<usize>, column: f64, pick: fn(&str, f64) -> usize) -> usize {
    (row.start + pick(&text[row.clone()], column)).min(last_caret(text, row))
}

/// The boundary `pick` finds in an editor's text at `row` rows below the
/// top of its view and `column` cells from its left.
pub(super) fn at_point(
    text: &str,
    wrap: Wrap,
    row: f64,
    column: f64,
    pick: fn(&str, f64) -> usize,
) -> usize {
    let rows = wrapped(text, wrap.columns);
    let index = (wrap.top + row.max(0.0) as usize).min(rows.len() - 1);
    on_row(text, &rows[index], column, pick)
}

/// `text` with each line break made `\n` and each other control character
/// made a space.
pub(super) fn many_lines(text: &str) -> String {
    (text.replace("\r\n", "\n").chars())
        .map(|character| {
            if character != '\n' && character.is_control() {
                ' '
            } else {
                character
            }
        })
        .collect()
}

/// Applies one key press to `text` and the selection in `state`, with the
/// text wrapped at `width` columns. Keys that do in an editor what they
/// do in a field go to the field's `press`.
pub(super) fn press(
    text: &mut String,
    state: &mut FieldState,
    key: &KeyEvent,
    clipboard: Option<&str>,
    keyed: &mut Keyed,
    width: usize,
) {
    let mods = key.mods;
    if mods.alt || mods.logo {
        return;
    }
    if !matches!(key.key, Key::Up | Key::Down) {
        state.goal = None;
    }
    let selection = &mut state.selection;
    let to = match (key.key, mods.ctrl) {
        (Key::Enter, false) if mods.shift => {
            keyed.changed |= insert(text, selection, "\n");
            return;
        }
        (Key::Enter, _) => {
            keyed.submitted = true;
            return;
        }
        (Key::Char('v'), true) => {
            if let Some(clipboard) = clipboard {
                keyed.changed |= insert(text, selection, &many_lines(clipboard));
            }
            return;
        }
        (Key::Home | Key::End, false) | (Key::Up | Key::Down, _) => {
            let rows = wrapped(text, width);
            let caret = selection.caret;
            let at = row_of(&rows, caret);
            let row = &rows[at];
            match key.key {
                Key::Home => row.start,
                Key::End => last_caret(text, row),
                _ => {
                    let goal =
                        *(state.goal).get_or_insert_with(|| columns(&text[row.start..caret]));
                    let next = match key.key {
                        Key::Up => at.checked_sub(1),
                        _ => Some(at + 1).filter(|&next| next < rows.len()),
                    };
                    match next {
                        Some(next) => on_row(text, &rows[next], goal as f64, nearest),
                        None if key.key == Key::Up => 0,
                        None => text.len(),
                    }
                }
            }
        }
        _ => return field::press(text, selection, key, clipboard, keyed),
    };
    selection.caret = to;
    if !mods.shift {
        selection.anchor = to;
    }
}

/// The columns of `range` that lie on `row`, from the row's start.
fn cells_on(text: &str, row: &Range<usize>, range: &Range<usize>) -> Option<Range<usize>> {
    let start = range.start.max(row.start);
    let end = range.end.min(row.end);
    (start < end).then(|| columns(&text[row.start..start])..columns(&text[row.start..end]))
}

/// The first row in view: `top`, moved only as far as it takes to show
/// row `caret` in `room` rows.
fn follow(top: usize, caret: usize, room: usize) -> usize {
    if room == 0 {
        return top;
    }
    top.min(caret).max((caret + 1).saturating_sub(room))
}

/// What an editor shows, in bytes of `text`.
struct View {
    /// The text with the composing text at the caret.
    text: String,
    rows: Vec<Range<usize>>,
    top: usize,
    selected: Range<usize>,
    composing: Range<usize>,
    caret: usize,
}

impl Ui {
    /// A text box of many lines editing `text`, which fills its parent.
    /// It wraps at its width and scrolls by rows. Enter sets `submitted`
    /// and Shift+Enter starts a new line.
    pub fn editor(&mut self, id: Id, text: &mut String) -> FieldSignal {
        let derived = |label: &str| {
            if id == Id::NONE {
                Id::NONE
            } else {
                Id(hash(id.0, label).max(1))
            }
        };
        let area_id = derived("##area");
        let live = !self.disabled && id != Id::NONE;
        let (id, bar_id) = if live {
            (id, derived("##bar"))
        } else {
            (Id::NONE, Id::NONE)
        };
        let mut state = self.state::<EditorState>(area_id);
        let cell = self.metrics.cell(self.style.face);
        let (width, room) = match self.rect(area_id) {
            Some(area) => {
                let bar = if state.bar { cell.width } else { 0 };
                let width = (area.width + bar) / cell.width.max(1);
                let room = area.height / cell.height.max(1);
                (width.max(0) as usize, room.max(0) as usize)
            }
            None => {
                self.requests.again = true;
                (usize::MAX, usize::MAX)
            }
        };

        let before = state.field.selection;
        let (_, columns) = lay_out(text, width, room);
        let wrap = Wrap {
            columns,
            top: state.top,
        };
        let keyed = self.edit_field(id, text, &mut state.field, Some(wrap));
        let selection = state.field.selection;
        let caret = selection.caret;
        let composing = self.composing(id).unwrap_or_default();
        let composed = composing.len();
        let shown = [&text[..caret], composing, &text[caret..]].concat();
        let (rows, columns) = lay_out(&shown, width, room);
        let shift = |i: usize| if i > caret { i + composed } else { i };
        let range = selection.range();
        let mut view = View {
            text: shown,
            top: state.top,
            selected: shift(range.start)..shift(range.end),
            composing: caret..caret + composed,
            caret: caret + composed,
            rows,
        };

        let signal = self.signal(id);
        state.carry += signal.scrolled.1 * NOTCH;
        let step = state.carry.trunc();
        state.carry -= step;
        let mut span = Span {
            content: view.rows.len() as f64,
            start: (view.top as f64 + step).max(0.0),
            view: room as f64,
        };
        if let Some(start) = self.drag_bar(bar_id, Axis::Vertical, span) {
            span.start = start.round();
        }
        view.top = span.start as usize;
        if selection != before || keyed.changed || composed > 0 {
            view.top = follow(view.top, row_of(&view.rows, view.caret), room);
        }
        view.top = view.top.min(view.rows.len().saturating_sub(room));
        span.start = view.top as f64;
        state.top = view.top;
        state.bar = columns < width;
        state.field.held = signal.held;
        self.set_state(area_id, state);

        let signal = self.editor_boxes([id, area_id, bar_id], &view, state.bar.then_some(span));
        FieldSignal {
            signal,
            changed: keyed.changed,
            submitted: keyed.submitted,
            cancelled: keyed.cancelled,
        }
    }

    /// Builds the boxes of an editor showing `view`, with a scroll bar
    /// for `bar` when it has one, and asks for an input method at its
    /// caret while it has focus. `ids` are those of the editor, of the
    /// area its text is drawn in, and of its scroll bar.
    fn editor_boxes(&mut self, ids: [Id; 3], view: &View, bar: Option<Span>) -> Signal {
        let [id, area_id, bar_id] = ids;
        let style = self.style;
        let cell = self.metrics.cell(style.face);
        let line = self.line();
        let area = self.rect(area_id);
        let pad = self.field_pad();
        let in_view = area.map_or(view.rows.len(), |area| {
            ((area.height + cell.height - 1) / cell.height.max(1)).max(0) as usize
        });
        let shown = view.top..(view.top + in_view).min(view.rows.len());
        let caret_row = row_of(&view.rows, view.caret);
        let caret_column = columns(&view.text[view.rows[caret_row].start..view.caret]);
        let caret = Point {
            x: (caret_column as i32 * cell.width)
                .min(area.map_or(i32::MAX, |area| area.width - line)),
            y: (caret_row as i32 - view.top as i32) * cell.height,
        };
        let focused = id != Id::NONE && self.route.focus == id;
        if focused && let Some(area) = area {
            self.requests.text_input = Some(Rect {
                x: area.x + caret.x,
                y: area.y + caret.y,
                width: line,
                height: cell.height,
            });
        }

        let (look, text_color) = self.field_look();
        let fill = |color| Look {
            fill: Some(color),
            ..Look::default()
        };
        let cells = |row: usize, columns: &Range<usize>| Spec {
            width: Length::Px(columns.len() as i32 * cell.width),
            height: Length::Px(cell.height),
            float: Some(Point {
                x: columns.start as i32 * cell.width,
                y: (row - view.top) as i32 * cell.height,
            }),
            ..Spec::default()
        };
        let live = id != Id::NONE;
        let outer = Spec {
            id,
            flow: Flow::Row,
            width: Length::Fill(1),
            height: Length::Fill(1),
            face: style.face,
            radius: style.px(self, style.row_radius),
            look,
            focused: live.then_some(Look {
                border: style.focused.border.or(look.border),
                ..look
            }),
            click: live,
            focus: live,
            scroll: live,
            types: live,
            cursor: live.then_some(Cursor::Text),
            ..Spec::default()
        };
        let padded = Spec {
            width: Length::Fill(1),
            height: Length::Fill(1),
            pad,
            ..Spec::default()
        };
        let inner = Spec {
            id: area_id,
            width: Length::Fill(1),
            height: Length::Fill(1),
            clip: true,
            ..Spec::default()
        };
        let selection = self.palette.selection;
        let accent = self.palette.accent;
        let bar_room = area.map_or(0, |area| area.height + pad[1] + pad[3]);
        self.group(outer, |ui| {
            ui.group(padded, |ui| {
                ui.group(inner, |ui| {
                    for index in shown {
                        let row = &view.rows[index];
                        if let Some(selected) = cells_on(&view.text, row, &view.selected) {
                            ui.leaf(Spec {
                                look: fill(selection),
                                ..cells(index, &selected)
                            });
                        }
                        if !row.is_empty() {
                            let text = Spec {
                                width: Length::Text,
                                height: Length::Text,
                                face: style.face,
                                look: Look {
                                    text: Some(text_color),
                                    ..Look::default()
                                },
                                ..cells(index, &(0..0))
                            };
                            ui.verbatim(text, &view.text[row.clone()]);
                        }
                        if let Some(composing) = cells_on(&view.text, row, &view.composing) {
                            let mut underline = cells(index, &composing);
                            underline.height = Length::Px(line);
                            underline.float = underline.float.map(|at| Point {
                                y: at.y + cell.height - line,
                                ..at
                            });
                            ui.leaf(Spec {
                                look: fill(text_color),
                                ..underline
                            });
                        }
                    }
                    if focused {
                        ui.leaf(Spec {
                            width: Length::Px(line),
                            height: Length::Px(cell.height),
                            float: Some(caret),
                            look: fill(accent),
                            ..Spec::default()
                        });
                    }
                });
            });
            if let Some(span) = bar {
                ui.scroll_bar(bar_id, Axis::Vertical, span, bar_room);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::super::field::Selection;
    use super::super::test::{self, click, frames, frames_with_selections};
    use super::super::*;
    use super::*;
    use crate::input::{Event, Mods};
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

    fn text_of<'a>(text: &'a str, rows: &[Range<usize>]) -> Vec<&'a str> {
        rows.iter().map(|row| &text[row.clone()]).collect()
    }

    #[test]
    fn rows_break_after_the_last_space_that_fits_and_inside_a_word_longer_than_a_row() {
        let text = "one two three";
        assert_eq!(text_of(text, &wrapped(text, 8)), ["one two ", "three"]);
        let text = "abcdefghij";
        assert_eq!(text_of(text, &wrapped(text, 4)), ["abcd", "efgh", "ij"]);
        let text = "ab    cd";
        assert_eq!(text_of(text, &wrapped(text, 4)), ["ab    ", "cd"]);
        let text = "a abcdef";
        assert_eq!(text_of(text, &wrapped(text, 4)), ["a ", "abcd", "ef"]);
    }

    #[test]
    fn a_wide_character_takes_two_columns_of_a_row() {
        let text = "日本語";
        assert_eq!(text_of(text, &wrapped(text, 5)), ["日本", "語"]);
        let text = "a 日本";
        assert_eq!(text_of(text, &wrapped(text, 3)), ["a ", "日", "本"]);
    }

    #[test]
    fn each_line_starts_a_row_and_an_empty_line_is_an_empty_row() {
        assert_eq!(wrapped("a\n\nb", 4), [0..1, 2..2, 3..4]);
        assert_eq!(wrapped("a\n", 4), [0..1, 2..2]);
        assert_eq!(wrapped("", 4).len(), 1);
        assert!(wrapped("", 4)[0].is_empty());
    }

    #[test]
    fn a_caret_at_a_break_is_on_the_row_after_it_and_end_stops_before_the_break() {
        let text = "abcdef gh";
        let rows = wrapped(text, 7);
        assert_eq!(row_of(&rows, 6), 0);
        assert_eq!(row_of(&rows, 7), 1);
        assert_eq!(row_of(&rows, 9), 1);
        assert_eq!(last_caret(text, &rows[0]), 6);
        assert_eq!(last_caret(text, &rows[1]), 9);
        assert_eq!(last_caret("ab\ncd", &(0..2)), 2);
    }

    /// `text` wrapped at `width` with the caret at byte `caret` after
    /// `keys`, and what they did.
    fn edit(
        text: &str,
        width: usize,
        caret: usize,
        keys: &[(Key, Mods)],
    ) -> (String, Selection, Keyed) {
        let mut text = text.to_string();
        let mut state = FieldState {
            selection: Selection {
                anchor: caret,
                caret,
            },
            ..FieldState::default()
        };
        let mut keyed = Keyed::default();
        for &(key, mods) in keys {
            let key = KeyEvent {
                mods,
                ..test::key(key)
            };
            let clipboard = Some("a\r\nb\tc");
            press(&mut text, &mut state, &key, clipboard, &mut keyed, width);
        }
        (text, state.selection, keyed)
    }

    fn caret_after(text: &str, width: usize, caret: usize, keys: &[(Key, Mods)]) -> usize {
        edit(text, width, caret, keys).1.caret
    }

    #[test]
    fn up_and_down_move_across_wrapped_rows_and_keep_the_column_they_started_from() {
        // rows "abcdef ", "gh " and "abcdef"
        let text = "abcdef gh abcdef";
        let down = (Key::Down, PLAIN);
        let up = (Key::Up, PLAIN);
        assert_eq!(caret_after(text, 7, 5, &[down]), 9);
        assert_eq!(caret_after(text, 7, 5, &[down, down]), 15);
        assert_eq!(caret_after(text, 7, 5, &[down, down, up]), 9);
        assert_eq!(caret_after(text, 7, 5, &[down, down, up, up]), 5);
        let right = (Key::Right, PLAIN);
        assert_eq!(caret_after(text, 7, 5, &[down, right, up]), 7);
    }

    #[test]
    fn up_on_the_first_row_goes_to_the_start_and_down_on_the_last_to_the_end() {
        let text = "ab\ncd";
        assert_eq!(caret_after(text, 7, 1, &[(Key::Up, PLAIN)]), 0);
        assert_eq!(caret_after(text, 7, 4, &[(Key::Down, PLAIN)]), 5);
        assert_eq!(caret_after(text, 7, 1, &[(Key::Down, PLAIN)]), 4);
    }

    #[test]
    fn home_and_end_go_to_the_ends_of_the_row_and_with_ctrl_to_the_ends_of_the_text() {
        let text = "abcdef gh abcdef";
        assert_eq!(caret_after(text, 7, 8, &[(Key::Home, PLAIN)]), 7);
        assert_eq!(caret_after(text, 7, 8, &[(Key::End, PLAIN)]), 9);
        assert_eq!(caret_after(text, 7, 12, &[(Key::End, PLAIN)]), 16);
        assert_eq!(caret_after(text, 7, 8, &[(Key::Home, CTRL)]), 0);
        assert_eq!(caret_after(text, 7, 8, &[(Key::End, CTRL)]), 16);
    }

    #[test]
    fn shift_with_up_or_down_selects() {
        let (_, selection, _) = edit("ab\ncd", 7, 1, &[(Key::Down, SHIFT)]);
        assert_eq!(selection.range(), 1..4);
    }

    #[test]
    fn enter_submits_and_shift_enter_starts_a_new_line() {
        let (text, _, keyed) = edit("ab", 7, 1, &[(Key::Enter, PLAIN)]);
        assert_eq!(text, "ab");
        assert!(keyed.submitted && !keyed.changed);
        let (text, selection, keyed) = edit("ab", 7, 1, &[(Key::Enter, SHIFT)]);
        assert_eq!((text.as_str(), selection.caret), ("a\nb", 2));
        assert!(keyed.changed && !keyed.submitted);
        let (text, _, keyed) = edit("ab", 7, 1, &[(Key::Enter, CTRL)]);
        assert_eq!(text, "ab");
        assert!(keyed.submitted && !keyed.changed);
    }

    #[test]
    fn ctrl_v_pastes_its_lines_and_the_keys_of_a_field_work_as_in_a_field() {
        assert_eq!(edit("", 7, 0, &[(Key::Char('v'), CTRL)]).0, "a\nb c");
        assert_eq!(edit("abc", 7, 2, &[(Key::Backspace, PLAIN)]).0, "ac");
        assert_eq!(edit("ab cd", 7, 5, &[(Key::Left, CTRL)]).1.caret, 3);
        assert!(edit("ab", 7, 1, &[(Key::Escape, PLAIN)]).2.cancelled);
    }

    // ---

    /// Builds an editor holding `text` in a box of 10 columns and 4 rows,
    /// in a popup at (50, 60), through `steps`.
    fn run(text: &str, steps: Vec<(u64, Vec<Event>)>) -> (String, Vec<test::Frame>) {
        run_with_clipboard(text, None, steps)
    }

    fn run_with_clipboard(
        text: &str,
        clipboard: Option<&str>,
        steps: Vec<(u64, Vec<Event>)>,
    ) -> (String, Vec<test::Frame>) {
        let mut text = text.to_string();
        let frames = frames_with_selections(WINDOW, [clipboard, None], steps, |ui| {
            ui.layer(Layer::Popup, |ui| {
                // 7 pixels of padding either side and 2 above and below
                let popup = Spec {
                    width: Length::Px(114),
                    height: Length::Px(84),
                    float: Some(Point { x: 50, y: 60 }),
                    ..Spec::default()
                };
                ui.group(popup, |ui| {
                    let id = ui.id("editor");
                    ui.editor(id, &mut text);
                });
            });
        });
        (text, frames)
    }

    /// Where row `row` and column `column` of the view are, in the window.
    fn cell_at(row: f64, column: f64) -> (f64, f64) {
        (57.0 + 10.0 * column, 62.0 + 20.0 * row)
    }

    /// The top left corner and the text of each text drawn.
    fn texts(frame: &test::Frame) -> Vec<(i32, i32, &str)> {
        (frame.scene.shapes.iter())
            .filter_map(|shape| match shape {
                Shape::Text { at, text, .. } => Some((at.x, at.y, text.as_str())),
                _ => None,
            })
            .collect()
    }

    fn typed(text: &str) -> Event {
        Event::Key(KeyEvent {
            text: Some(text.to_string()),
            ..test::key(Key::Char(text.chars().next().unwrap()))
        })
    }

    fn chord(key: Key, mods: Mods) -> Event {
        Event::Key(KeyEvent {
            mods,
            ..test::key(key)
        })
    }

    #[test]
    fn an_editor_in_a_popup_box_of_a_set_size_wraps_its_text_at_the_box_width() {
        let (_, frames) = run("one two three four", vec![(0, vec![]), (1, vec![])]);
        let rows = [(57, 62, "one two "), (57, 82, "three four")];
        assert_eq!(texts(&frames[1]), rows);
    }

    #[test]
    fn a_click_on_a_wrapped_row_puts_the_caret_there_and_typing_inserts_there() {
        let steps = vec![
            (0, vec![]),
            (10, click(cell_at(1.5, 2.2), 10)),
            (20, vec![typed("X")]),
            (30, vec![chord(Key::Up, PLAIN), typed("Y")]),
        ];
        let (text, _) = run("one two three four", steps);
        assert_eq!(text, "oneY two thXree four");
    }

    #[test]
    fn the_caret_is_drawn_on_its_row_and_an_input_method_is_asked_for_there() {
        let steps = vec![(0, vec![]), (10, click(cell_at(1.5, 2.2), 10))];
        let (_, frames) = run("one two three four", steps);
        let caret = Rect {
            x: 57 + 20,
            y: 62 + 20,
            width: 1,
            height: 20,
        };
        assert_eq!(frames[1].requests.text_input, Some(caret));
        let accent = Palette::default().accent;
        assert!(frames[1].scene.shapes.iter().any(|shape| matches!(
            shape,
            Shape::Rect { rect, color } if *color == accent && *rect == caret
        )));
    }

    fn lines(count: usize) -> String {
        let lines: Vec<String> = (0..count).map(|line| format!("l{line}")).collect();
        lines.join("\n")
    }

    #[test]
    fn the_wheel_scrolls_by_three_rows_a_notch_and_stops_at_the_last_row() {
        let wheel = |rows| Event::Scroll {
            at: cell_at(1.0, 1.0),
            rows,
            columns: 0.0,
        };
        let steps = vec![
            (0, vec![]),
            (1, vec![]),
            (2, vec![wheel(1.0)]),
            (3, vec![wheel(5.0)]),
            (4, vec![wheel(-0.5), wheel(-0.5)]),
        ];
        let (_, frames) = run(&lines(10), steps);
        let firsts: Vec<_> = frames.iter().map(|frame| texts(frame)[0]).collect();
        assert_eq!(
            firsts,
            [
                (57, 62, "l0"),
                (57, 62, "l0"),
                (57, 62, "l3"),
                (57, 62, "l6"),
                (57, 62, "l3"),
            ]
        );
    }

    #[test]
    fn moving_the_caret_out_of_view_scrolls_by_the_least_rows_that_show_it() {
        let steps = vec![
            (0, vec![]),
            (10, click(cell_at(0.0, 0.0), 10)),
            (20, vec![chord(Key::End, CTRL)]),
            (30, vec![chord(Key::Up, PLAIN); 4]),
        ];
        let (_, frames) = run(&lines(10), steps);
        assert_eq!(texts(&frames[2])[0], (57, 62, "l6"));
        assert_eq!(texts(&frames[2])[3], (57, 122, "l9"));
        assert_eq!(texts(&frames[3])[0], (57, 62, "l5"));
    }

    #[test]
    fn text_taller_than_the_box_gives_a_column_to_the_scroll_bar() {
        let line = "abcdefghij";
        let (_, frames) = run(&[line; 2].join("\n"), vec![(0, vec![]), (1, vec![])]);
        assert_eq!(texts(&frames[1])[0].2, line);
        let (_, frames) = run(&[line; 5].join("\n"), vec![(0, vec![]), (1, vec![])]);
        assert_eq!(
            texts(&frames[1])[..2],
            [(57, 62, "abcdefghi"), (57, 82, "j")]
        );
        let thumb = (frames[1].scene.shapes.iter()).find_map(|shape| match shape {
            Shape::Rect { rect, .. } | Shape::Rounded { rect, .. } if rect.x == 154 => Some(*rect),
            _ => None,
        });
        assert_eq!(thumb.map(|rect| rect.width), Some(10));
    }

    #[test]
    fn ctrl_v_pastes_the_clipboards_lines_and_shift_enter_breaks_a_line() {
        let steps = vec![
            (0, vec![]),
            (10, click(cell_at(0.0, 9.0), 10)),
            (
                20,
                vec![chord(Key::Char('v'), CTRL), chord(Key::Enter, SHIFT)],
            ),
        ];
        let (text, _) = run_with_clipboard("ab", Some("x\r\ny"), steps);
        assert_eq!(text, "abx\ny\n");
    }

    #[test]
    fn enter_is_signalled_as_submitted() {
        let mut signals = Vec::new();
        let mut text = "ab".to_string();
        let steps = vec![
            (0, vec![]),
            (10, click((10.0, 10.0), 10)),
            (20, vec![chord(Key::Enter, PLAIN)]),
        ];
        frames(WINDOW, steps, |ui| {
            let id = ui.id("editor");
            signals.push(ui.editor(id, &mut text));
        });
        assert_eq!(text, "ab");
        assert!(signals.iter().any(|signal| signal.submitted));
    }
}
