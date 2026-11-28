use super::{Flow, Id, Length, ListSignal, Look, Spec, Ui};

/// One column of a `table`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Column<'a> {
    /// The text of the column's header.
    pub title: &'a str,

    /// The column's width, `Length::Cells` or `Length::Fill`.
    pub width: Length,
}

impl Ui {
    /// A `list` of `count` rows under a header that titles `columns`.
    /// `cell` builds the inside of the cell at a row and a column, and is
    /// called only for the rows in view. Text that does not fit its column
    /// ends in an ellipsis. `height` counts the rows below the header, and
    /// the keys, clicks and wheel work as in `list`.
    pub fn table(
        &mut self,
        id: Id,
        columns: &[Column],
        count: usize,
        height: Length,
        selected: &mut usize,
        mut cell: impl FnMut(&mut Ui, usize, usize),
    ) -> ListSignal {
        let row = |ui: &mut Ui, row: usize| {
            for (index, column) in columns.iter().enumerate() {
                let last = index + 1 == columns.len();
                ui.table_cell(*column, last, |ui| cell(ui, row, index));
            }
        };
        let input = self.list_input(id, count, height, selected, |_, _| None);
        self.list_build(id, columns, count, selected, input, row)
    }

    /// The row of titles above a table's rows and the rule under it, with a
    /// cell's room at the end while a scroll bar shows beside the rows.
    pub(super) fn table_header(&mut self, columns: &[Column], bar: bool) {
        let style = self.style;
        let inset = style.px(self, style.inset);
        let header = Spec {
            flow: Flow::Row,
            width: Length::Fill(1),
            height: Length::Px(style.px(self, style.row).max(1)),
            pad: [inset, 0, inset, 0],
            ..Spec::default()
        };
        self.group(header, |ui| {
            for (index, column) in columns.iter().enumerate() {
                let last = index + 1 == columns.len();
                ui.table_cell(*column, last, |ui| {
                    let title = ui.row_box(column.title, style.bold, 0);
                    ui.leaf(title);
                });
            }
            if bar {
                ui.leaf(Spec {
                    width: Length::Cells(1),
                    height: Length::Px(0),
                    face: style.face,
                    ..Spec::default()
                });
            }
        });
        self.leaf(Spec {
            width: Length::Fill(1),
            height: Length::Px(self.line()),
            look: Look {
                fill: Some(self.palette.border),
                ..Look::default()
            },
            ..Spec::default()
        });
    }

    /// One cell of a table, with a cell's gap after it unless it is the
    /// `last` of its row.
    fn table_cell(&mut self, column: Column, last: bool, children: impl FnOnce(&mut Ui)) {
        let face = self.style.face;
        let gap = if last {
            0
        } else {
            self.metrics.cell(face).width
        };
        let spec = Spec {
            flow: Flow::Row,
            width: column.width,
            height: Length::Fill(1),
            pad: [0, 0, gap, 0],
            face,
            clip: true,
            ..Spec::default()
        };
        self.group(spec, |ui| {
            let cell = ui.parent;
            ui.boxes[cell].cut = true;
            children(ui);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{self, click, frames};
    use super::super::*;
    use crate::input::{Event, Key};
    use crate::scene::Shape;

    const WINDOW: Size = Size {
        width: 400,
        height: 300,
    };

    const STATUSES: [&str; 2] = ["open", "in_progress"];

    /// A table of `count` rows in a box 300 wide, so its rows are 284
    /// wide inside a one-pixel line and a 7-pixel inset either side.
    fn table(
        ui: &mut Ui,
        count: usize,
        height: Length,
        selected: &mut usize,
        built: &mut Vec<(usize, usize)>,
    ) -> ListSignal {
        let columns = [
            Column {
                title: "id",
                width: Length::Cells(6),
            },
            Column {
                title: "title",
                width: Length::Fill(1),
            },
            Column {
                title: "status",
                width: Length::Cells(4),
            },
        ];
        let mut signal = ListSignal::default();
        let frame = Spec {
            width: Length::Px(300),
            ..Spec::default()
        };
        ui.group(frame, |ui| {
            let id = ui.id("table");
            signal = ui.table(id, &columns, count, height, selected, |ui, row, column| {
                built.push((row, column));
                match column {
                    0 => ui.label(&format!("#{row}")),
                    1 => ui.label(&format!("issue {row}")),
                    _ => ui.label(STATUSES[row % 2]),
                }
            });
        });
        signal
    }

    fn texts(frame: &test::Frame) -> Vec<&str> {
        (frame.scene.shapes.iter())
            .filter_map(|shape| match shape {
                Shape::Text { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect()
    }

    fn press_key(pressed: Key) -> Vec<Event> {
        vec![Event::Key(test::key(pressed))]
    }

    #[test]
    fn titles_and_cells_line_up_in_columns_of_cells_and_fill_beside_the_bar() {
        let mut selected = 0;
        let frames = frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            table(ui, 20, Length::Cells(4), &mut selected, &mut Vec::new());
        });

        // 284 pixels less the bar's 10 leave 274: 60 and a 10-pixel gap
        // for the id, 40 for the status, and 164 for the title between
        let frame = &frames[1];
        let xs = |texts: [&str; 3]| texts.map(|text| frame.rect_of(text).x);
        assert_eq!(xs(["id", "title", "status"]), [8, 78, 242]);
        assert_eq!(xs(["#0", "issue 0", "open"]), [8, 78, 242]);
        assert_eq!(frame.rect_of("#0").y, 1 + 24 + 1);
    }

    #[test]
    fn the_last_column_reaches_the_right_edge_when_no_bar_shows() {
        let mut selected = 0;
        let frames = frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            table(ui, 2, Length::Children, &mut selected, &mut Vec::new());
        });
        assert_eq!(frames[1].rect_of("status").x, 252);
        assert_eq!(frames[1].rect_of("open").x, 252);
    }

    #[test]
    fn text_wider_than_its_column_is_cut_with_an_ellipsis() {
        let mut selected = 0;
        let frames = frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            table(ui, 2, Length::Children, &mut selected, &mut Vec::new());
        });
        let texts = texts(&frames[1]);
        assert!(texts.contains(&"sta…"));
        assert!(texts.contains(&"in_…"));
        assert!(texts.contains(&"open"));
        assert_eq!(frames[1].rect_of("in_progress").width, 40);
    }

    #[test]
    fn a_table_of_a_hundred_thousand_rows_builds_only_the_cells_in_view() {
        let mut built = Vec::new();
        let mut selected = 0;
        frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            built.clear();
            table(ui, 100_000, Length::Cells(4), &mut selected, &mut built);
        });
        let rows: Vec<usize> = built.iter().map(|&(row, _)| row).collect();
        assert_eq!(rows, [0, 0, 0, 1, 1, 1, 2, 2, 2, 3, 3, 3]);
    }

    #[test]
    fn a_table_counts_its_height_in_rows_below_its_header() {
        let mut heights = Vec::new();
        let mut selected = 0;
        frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            heights.push(ui.rect(ui.id("table")).map(|rect| rect.height));
            table(ui, 20, Length::Cells(3), &mut selected, &mut Vec::new());
        });

        // the line, the header, the rule, three rows and the line
        assert_eq!(heights[1], Some(1 + 24 + 1 + 3 * 24 + 1));
    }

    #[test]
    fn keys_and_clicks_select_rows_as_in_a_list() {
        let mut selected = 0;
        let mut activated = Vec::new();
        let steps = vec![
            (0, vec![]),
            (1, vec![]),
            (2, click((150.0, 26.0 + 24.0 + 5.0), 2)),
            (3, press_key(Key::Down)),
            (4, press_key(Key::Enter)),
        ];
        frames(WINDOW, steps, |ui| {
            let signal = table(ui, 20, Length::Cells(4), &mut selected, &mut Vec::new());
            activated.extend(signal.activated);
        });

        // the click lands on row 1 and Down moves to row 2
        assert_eq!(activated, [2]);
    }
}
