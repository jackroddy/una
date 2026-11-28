use std::cell::Cell;

use super::{Id, Length, Signal, Spec, Ui};
use crate::input::Key;
use crate::scene::Face;

const OPEN_ICON: char = '\u{f0140}';
const CLOSED_ICON: char = '\u{f0142}';

/// The cells a row is indented by for each step of depth: its arrow and
/// the cell after it, so a child's arrow sits under its parent's text.
const INDENT: u16 = 2;

/// One row of a tree as the app shows it now.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct TreeRow {
    /// The number of ancestors the row has, 0 for a root.
    pub depth: u16,

    /// Whether the row has children, and so an arrow.
    pub children: bool,

    /// Whether the row's children are shown.
    pub open: bool,
}

/// What a `tree` built.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct TreeSignal {
    /// The signal of the tree's own box.
    pub signal: Signal,

    /// The row to open or close, from a click on its arrow or from Left
    /// or Right. The app opens or closes it.
    pub toggled: Option<usize>,

    /// The row that was double clicked or had Enter pressed on it.
    pub activated: Option<usize>,
}

impl Ui {
    /// A `list` `height` high of the tree rows the app shows now, in
    /// order, each indented by its depth with an arrow on a row with children.
    /// `row` builds what follows the arrow. Left closes the selected row
    /// or moves to its parent, and Right opens it or moves to its first
    /// child.
    pub fn tree(
        &mut self,
        id: Id,
        rows: &[TreeRow],
        height: Length,
        selected: &mut usize,
        mut row: impl FnMut(&mut Ui, usize),
    ) -> TreeSignal {
        let toggled = Cell::new(None);
        let list = self.list_with_keys(
            id,
            rows.len(),
            height,
            selected,
            |ui, index| {
                if ui.tree_arrow(rows[index]) {
                    toggled.set(Some(index));
                    ui.focus(id);
                }
                row(ui, index);
            },
            |key, current| tree_key(rows, key, current, &toggled),
        );
        TreeSignal {
            signal: list.signal,
            toggled: toggled.get(),
            activated: list.activated,
        }
    }

    /// The indent and arrow at the start of a tree row, and whether the
    /// arrow was clicked.
    fn tree_arrow(&mut self, shape: TreeRow) -> bool {
        let face = self.style.face;
        self.leaf(Spec {
            width: Length::Cells(shape.depth.saturating_mul(INDENT)),
            height: Length::Px(0),
            face,
            ..Spec::default()
        });
        let icon = if shape.open { OPEN_ICON } else { CLOSED_ICON };
        let mut buffer = [0; 4];
        let text = if shape.children {
            icon.encode_utf8(&mut buffer)
        } else {
            ""
        };
        let id = if shape.children && !self.disabled {
            self.id("arrow")
        } else {
            Id::NONE
        };
        let arrow = Spec {
            id,
            width: Length::Cells(1),
            click: id != Id::NONE,
            ..self.row_box(text, Face::Icon, 0)
        };
        let clicked = self.leaf(arrow).clicked;
        self.leaf(Spec {
            width: Length::Cells(1),
            height: Length::Px(0),
            face,
            ..Spec::default()
        });
        clicked
    }
}

/// The row to select after `key` on row `current`, or `None` for a key the
/// tree does not take. A key that opens or closes a row sets `toggled`.
fn tree_key(
    rows: &[TreeRow],
    key: Key,
    current: usize,
    toggled: &Cell<Option<usize>>,
) -> Option<usize> {
    let shape = rows[current];
    let toggle = || {
        // the rows stay as they were until the app opens or closes
        // the row, so a second toggle in the frame is dropped
        if toggled.get().is_some() {
            return None;
        }
        toggled.set(Some(current));
        Some(current)
    };
    match key {
        Key::Left if shape.children && shape.open => toggle(),
        Key::Left => rows[..current]
            .iter()
            .rposition(|above| above.depth < shape.depth),
        Key::Right if shape.children && !shape.open => toggle(),
        Key::Right => rows
            .get(current + 1)
            .filter(|next| next.depth > shape.depth)
            .map(|_| current + 1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{click, frames, key};
    use super::super::*;
    use super::*;
    use crate::input::Event;

    const WINDOW: Size = Size {
        width: 400,
        height: 300,
    };

    fn press_key(pressed: Key) -> Vec<Event> {
        vec![Event::Key(key(pressed))]
    }

    fn text(icon: char) -> String {
        icon.to_string()
    }

    /// `a` holding `b` holding `c`, then `d`, with `a` and `b` open.
    fn shapes() -> Vec<TreeRow> {
        let row = |depth, children, open| TreeRow {
            depth,
            children,
            open,
        };
        vec![
            row(0, true, true),
            row(1, true, true),
            row(2, false, false),
            row(0, true, false),
        ]
    }

    /// A tree of `rows`, four rows high in a box 300 pixels wide, as in
    /// the list's tests.
    fn tree(ui: &mut Ui, rows: &[TreeRow], selected: &mut usize) -> TreeSignal {
        let mut signal = TreeSignal::default();
        let frame = Spec {
            width: Length::Px(300),
            ..Spec::default()
        };
        ui.group(frame, |ui| {
            let id = ui.id("tree");
            signal = ui.tree(id, rows, Length::Cells(4), selected, |ui, index| {
                ui.label(&format!("row {index}"));
            });
        });
        signal
    }

    #[test]
    fn each_row_is_indented_two_cells_a_step_of_depth_after_its_arrow() {
        let rows = shapes();
        let mut selected = 0;
        let frames = frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            tree(ui, &rows, &mut selected);
        });
        let at = |text: &str| frames[1].rect_of(text);
        assert_eq!((at("row 0").x, at("row 1").x, at("row 2").x), (28, 48, 68));
        assert_eq!(at("row 3").x, 28);
        let open = frames[1].rects_of(&text(OPEN_ICON));
        let open: Vec<(i32, i32)> = open.iter().map(|rect| (rect.x, rect.y)).collect();
        assert_eq!(open, [(8, 1), (28, 25)]);
        assert_eq!(frames[1].rect_of(&text(CLOSED_ICON)).x, 8);
    }

    #[test]
    fn a_click_on_an_arrow_reports_the_row_and_leaves_the_selection() {
        let rows = shapes();
        let mut selected = 0;
        let mut toggled = Vec::new();
        let steps = vec![(0, vec![]), (1, vec![]), (10, click((33.0, 35.0), 10))];
        frames(WINDOW, steps, |ui| {
            toggled.extend(tree(ui, &rows, &mut selected).toggled);
        });
        assert_eq!(toggled, [1]);
        assert_eq!(selected, 0);
    }

    /// Builds a tree of `rows` through `steps`, opening or closing a row
    /// as the app would, and returns the selected row and the toggled
    /// row of each build that toggled one, with the selected row at the
    /// end.
    fn press(
        rows: &mut Vec<TreeRow>,
        selected: usize,
        steps: Vec<(u64, Vec<Event>)>,
    ) -> (Vec<(usize, usize)>, usize) {
        let mut selected = selected;
        let mut toggles = Vec::new();
        frames(WINDOW, steps, |ui| {
            let Some(row) = tree(ui, rows, &mut selected).toggled else {
                return;
            };
            toggles.push((selected, row));
            let depth = rows[row].depth;
            if rows[row].open {
                let end = (row + 1..rows.len())
                    .find(|&below| rows[below].depth <= depth)
                    .unwrap_or(rows.len());
                rows.drain(row + 1..end);
            } else {
                let child = TreeRow {
                    depth: depth + 1,
                    ..TreeRow::default()
                };
                rows.insert(row + 1, child);
            }
            rows[row].open = !rows[row].open;
        });
        (toggles, selected)
    }

    #[test]
    fn left_closes_an_open_row_and_then_moves_to_the_parent() {
        let mut rows = shapes();
        let steps = vec![
            (0, vec![]),
            (1, vec![]),
            (2, click((60.0, 35.0), 2)),
            (3, press_key(Key::Left)),
            (4, press_key(Key::Left)),
        ];
        let (toggles, selected) = press(&mut rows, 0, steps);
        assert_eq!(toggles, [(1, 1)]);
        assert_eq!(selected, 0);
        assert_eq!(rows.len(), 3);
    }

    #[test]
    fn right_opens_a_closed_row_and_then_moves_to_its_first_child() {
        let mut rows = shapes();
        let steps = vec![
            (0, vec![]),
            (1, vec![]),
            (2, click((60.0, 83.0), 2)),
            (3, press_key(Key::Right)),
            (4, press_key(Key::Right)),
            (5, press_key(Key::Right)),
        ];
        let (toggles, selected) = press(&mut rows, 0, steps);
        assert_eq!(toggles, [(3, 3)]);
        assert_eq!(selected, 4);
        assert_eq!(rows.len(), 5);
    }

    #[test]
    fn left_on_a_closed_root_and_right_on_a_leaf_change_nothing() {
        let rows = shapes();
        let untoggled = Cell::new(None);
        assert_eq!(tree_key(&rows, Key::Left, 3, &untoggled), None);
        assert_eq!(tree_key(&rows, Key::Right, 2, &untoggled), None);
        assert_eq!(untoggled.get(), None);
    }

    #[test]
    fn a_second_toggle_in_one_frame_is_dropped() {
        let rows = shapes();
        let toggled = Cell::new(Some(1));
        assert_eq!(tree_key(&rows, Key::Left, 0, &toggled), None);
        assert_eq!(toggled.get(), Some(1));
    }

    #[test]
    fn a_tree_of_ten_thousand_rows_builds_only_the_rows_in_view() {
        let rows = vec![TreeRow::default(); 10_000];
        let mut selected = 0;
        let mut built = Vec::new();
        frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            built.clear();
            let id = ui.id("tree");
            ui.tree(id, &rows, Length::Cells(4), &mut selected, |_, index| {
                built.push(index)
            });
        });
        assert_eq!(built, [0, 1, 2, 3]);
    }

    #[test]
    fn a_row_without_children_draws_no_arrow() {
        let rows = vec![TreeRow::default(); 3];
        let mut selected = 0;
        let frames = frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            tree(ui, &rows, &mut selected);
        });
        assert!(!frames[1].shows(&text(OPEN_ICON)));
        assert!(!frames[1].shows(&text(CLOSED_ICON)));
        assert_eq!(frames[1].rect_of("row 0").x, 28);
    }
}
