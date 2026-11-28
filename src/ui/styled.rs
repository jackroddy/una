use super::scroll::{RowsState, rows_height};
use super::widgets::rows_span;
use super::{Flow, Id, Length, Look, RowsSignal, Spec, Ui, hash};
use crate::grid::{Point, Size};
use crate::input::Key;
use crate::panes::Axis;
use crate::text::columns;
use crate::theme::Rgba;

/// One line of a `text` view.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Line<'a> {
    /// The line's runs, left to right.
    pub runs: &'a [Run<'a>],
}

/// A piece of a line drawn in one style.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Run<'a> {
    pub text: &'a str,
    pub color: Rgba,
    pub bold: bool,
    pub underline: bool,

    /// The colour behind the run's cells.
    pub fill: Option<Rgba>,
}

impl Ui {
    /// A view of `lines` of styled text, one cell of the style's face high
    /// each, that scrolls by rows and builds only the lines in view.
    /// `height` counts rows as in `list`. una cuts off a line that runs
    /// past the right edge, so the app wraps to `text_columns`. A click
    /// gives the view focus, and its keys then scroll it as `list`'s
    /// move the selection.
    pub fn text(&mut self, id: Id, lines: &[Line], height: Length) -> RowsSignal {
        let face = self.style.face;
        let cell = self.metrics.cell(face);
        let row_height = cell.height.max(1);
        let seen = self.columns_of(id, cell.width.max(1));
        self.text_widths.push((id, cell.width.max(1), seen));
        let bar_id = if self.disabled || id == Id::NONE {
            Id::NONE
        } else {
            Id(hash(id.0, "##bar").max(1))
        };
        let height = rows_height(height, lines.len(), row_height);
        let room = self.rows_room(id, height, [0; 4]);
        let whole = (room / row_height) as usize;
        let first = self.state::<RowsState>(id).first;
        let keyed = self.text_keys(id, first, lines.len(), whole);
        if keyed != first {
            self.scroll_rows_to(id, keyed);
        }
        if let Some(first) =
            self.drag_bar(bar_id, Axis::Vertical, rows_span(lines.len(), first, whole))
        {
            self.scroll_rows_to(id, first.round() as usize);
        }
        let outer = Spec {
            flow: Flow::Row,
            width: Length::Fill(1),
            height,
            ..Spec::default()
        };
        let rows = Spec {
            id,
            width: Length::Fill(1),
            height,
            face,
            focus: !self.disabled,
            ..Spec::default()
        };
        let bar = rows_span(lines.len(), 0, whole).overflows();
        let mut shown = None;
        self.group(outer, |ui| {
            let rows = ui.rows(rows, lines.len(), row_height, |ui, index| {
                ui.text_line(lines[index], cell);
            });
            if bar {
                let span = rows_span(lines.len(), rows.visible.start, whole);
                ui.scroll_bar(bar_id, Axis::Vertical, span, room);
            }
            shown = Some(rows);
        });
        shown.unwrap()
    }

    /// The line at the top of a `text` view of `count` lines that shows
    /// `whole` of them, after the keys pressed on it, from `first`.
    fn text_keys(&mut self, id: Id, first: usize, count: usize, whole: usize) -> usize {
        let last = count.saturating_sub(whole);
        let page = whole.max(1);
        let mut first = first.min(last);
        for key in self.take_keys(id) {
            first = match key.key {
                Key::Up => first.saturating_sub(1),
                Key::Down => (first + 1).min(last),
                Key::PageUp => first.saturating_sub(page),
                Key::PageDown => (first + page).min(last),
                Key::Home => 0,
                Key::End => last,
                _ => continue,
            };
        }
        first
    }

    /// How many cells of the style's face wide the text of the `text`
    /// view with this id was in the last frame, or `None` before it has
    /// been laid out.
    pub fn text_columns(&self, id: Id) -> Option<usize> {
        self.columns_of(id, self.metrics.cell(self.style.face).width.max(1))
    }

    fn columns_of(&self, id: Id, cell_width: i32) -> Option<usize> {
        self.rect(id)
            .map(|rect| (rect.width / cell_width).max(0) as usize)
    }

    /// Whether a `text` view of the last build is a different number of
    /// columns wide than `text_columns` gave for it during that build.
    pub(super) fn text_resized(&self) -> bool {
        (self.text_widths.iter())
            .any(|&(id, cell_width, seen)| self.columns_of(id, cell_width) != seen)
    }

    /// The runs of one line of a `text` view, each in cells of the size `cell`.
    fn text_line(&mut self, line: Line, cell: Size) {
        let style = self.style;
        let thickness = self.line();
        let mut column = 0;
        for run in line.runs {
            let width = columns(run.text);
            if width == 0 {
                continue;
            }
            let x = column as i32 * cell.width;
            let text = Spec {
                width: Length::Px(width as i32 * cell.width),
                height: Length::Px(cell.height),
                float: Some(Point { x, y: 0 }),
                face: if run.bold { style.bold } else { style.face },
                look: Look {
                    fill: run.fill,
                    border: None,
                    text: Some(run.color),
                },
                ..Spec::default()
            };
            self.verbatim(text, run.text);
            if run.underline {
                self.leaf(Spec {
                    width: Length::Px(width as i32 * cell.width),
                    height: Length::Px(thickness),
                    float: Some(Point {
                        x,
                        y: cell.height - thickness,
                    }),
                    look: Look {
                        fill: Some(run.color),
                        ..Look::default()
                    },
                    ..Spec::default()
                });
            }
            column += width;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{Frame, click, frames, frames_sized, key};
    use super::super::*;
    use crate::input::{Event, Key};
    use crate::scene::{Face, Shape};

    const WINDOW: Size = Size {
        width: 400,
        height: 300,
    };

    const RED: Rgba = [1.0, 0.0, 0.0, 1.0];
    const BLUE: Rgba = [0.0, 0.0, 1.0, 1.0];
    const GREY: Rgba = [0.5, 0.5, 0.5, 1.0];

    // not `test::frame`, which builds once, as the first frame of a
    // text view builds twice to learn the view's width
    fn first_frame(build: impl FnMut(&mut Ui)) -> Frame {
        frames(WINDOW, vec![(0, vec![])], build).pop().unwrap()
    }

    fn run(text: &str) -> Run<'_> {
        Run {
            text,
            color: RED,
            bold: false,
            underline: false,
            fill: None,
        }
    }

    /// A text view 200 pixels wide of `count` lines, each one run reading
    /// "line n".
    fn numbered(ui: &mut Ui, count: usize, height: Length) -> RowsSignal {
        let texts: Vec<String> = (0..count).map(|n| format!("line {n}")).collect();
        let runs: Vec<[Run; 1]> = texts.iter().map(|text| [run(text)]).collect();
        let lines: Vec<Line> = runs.iter().map(|runs| Line { runs }).collect();
        let mut signal = None;
        let frame = Spec {
            width: Length::Px(200),
            height: Length::Children,
            ..Spec::default()
        };
        ui.group(frame, |ui| {
            let id = ui.id("text");
            signal = Some(ui.text(id, &lines, height));
        });
        signal.unwrap()
    }

    fn texts(scene: &Scene) -> Vec<(&str, Point, Face, Rgba)> {
        (scene.shapes.iter())
            .filter_map(|shape| match shape {
                Shape::Text {
                    at,
                    text,
                    face,
                    color,
                } => Some((text.as_str(), *at, *face, *color)),
                _ => None,
            })
            .collect()
    }

    fn rects(scene: &Scene) -> Vec<(Rect, Rgba)> {
        (scene.shapes.iter())
            .filter_map(|shape| match shape {
                Shape::Rect { rect, color } => Some((*rect, *color)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn runs_sit_side_by_side_on_cells_in_their_colour_and_face() {
        let runs = [
            Run {
                bold: true,
                ..run("# a")
            },
            Run {
                color: BLUE,
                ..run(" b")
            },
        ];
        let frame = first_frame(|ui| {
            let id = ui.id("text");
            ui.text(id, &[Line { runs: &runs }], Length::Fill(1));
        });
        let texts = texts(&frame.scene);
        let at = |x, y| Point { x, y };
        assert_eq!(
            texts,
            [
                ("# a", at(0, 0), Face::ChromeBold, RED),
                (" b", at(30, 0), Face::Chrome, BLUE),
            ]
        );
    }

    #[test]
    fn a_run_shows_a_double_hash_as_text() {
        let runs = [run("## heading")];
        let frame = first_frame(|ui| {
            let id = ui.id("text");
            ui.text(id, &[Line { runs: &runs }], Length::Fill(1));
        });
        assert_eq!(texts(&frame.scene)[0].0, "## heading");
    }

    #[test]
    fn a_fill_covers_the_run_cells_and_an_underline_runs_along_the_bottom_of_them() {
        let runs = [
            run("ab"),
            Run {
                fill: Some(GREY),
                ..run("code")
            },
            Run {
                color: BLUE,
                underline: true,
                ..run("link")
            },
        ];
        let lines = [Line { runs: &[] }, Line { runs: &runs }];
        let frame = first_frame(|ui| {
            let id = ui.id("text");
            ui.text(id, &lines, Length::Fill(1));
        });
        let rect = |x, y, width, height| Rect {
            x,
            y,
            width,
            height,
        };
        // the first rectangle is the window's background
        assert_eq!(
            rects(&frame.scene)[1..],
            [(rect(20, 20, 40, 20), GREY), (rect(60, 39, 40, 1), BLUE)]
        );
    }

    #[test]
    fn a_text_view_builds_only_the_lines_in_view() {
        let frames = frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            numbered(ui, 100_000, Length::Cells(3));
        });
        let shown: Vec<&str> = texts(&frames[1].scene).iter().map(|text| text.0).collect();
        assert_eq!(shown, ["line 0", "line 1", "line 2"]);
    }

    #[test]
    fn a_text_view_counts_its_height_in_lines_of_its_face() {
        let mut heights = Vec::new();
        frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            heights.push(ui.rect(ui.id("text")).map(|rect| rect.height));
            numbered(ui, 10, Length::Cells(4));
        });
        assert_eq!(heights[1], Some(4 * 20));
    }

    #[test]
    fn the_wheel_scrolls_a_text_view_by_three_lines_a_notch() {
        let wheel = Event::Scroll {
            at: (10.0, 10.0),
            rows: 1.0,
            columns: 0.0,
        };
        let mut visible = Vec::new();
        frames(WINDOW, vec![(0, vec![]), (1, vec![wheel])], |ui| {
            visible.push(numbered(ui, 20, Length::Cells(4)).visible);
        });
        assert_eq!(visible.last(), Some(&(3..7)));
    }

    #[test]
    fn the_columns_of_a_text_view_leave_out_the_cell_of_its_bar() {
        let mut count = 2;
        let mut columns = Vec::new();
        frames(WINDOW, vec![(0, vec![]); 3], |ui| {
            columns.push(ui.text_columns(ui.id("text")));
            numbered(ui, count, Length::Cells(4));
            count = 10;
        });
        assert_eq!(columns, [None, Some(20), Some(19), Some(19)]);
    }

    #[test]
    fn a_frame_builds_again_when_a_text_view_is_a_new_number_of_columns_wide() {
        let small = Size {
            width: 200,
            height: 300,
        };
        let steps = vec![(small, 0, vec![]), (WINDOW, 0, vec![]), (WINDOW, 0, vec![])];
        let mut columns = Vec::new();
        frames_sized([None, None], steps, |ui| {
            let id = ui.id("text");
            columns.push(ui.text_columns(id));
            ui.text(id, &[Line { runs: &[] }], Length::Fill(1));
        });
        assert_eq!(columns, [None, Some(20), Some(20), Some(40), Some(40)]);
    }

    /// The lines in view of a text view of 20 lines, 4 high, after a
    /// click on it and then each key in turn.
    fn visible_after_keys(keys: &[Key]) -> Vec<std::ops::Range<usize>> {
        let mut steps = vec![(0, vec![]), (0, click((10.0, 10.0), 0))];
        for &pressed in keys {
            steps.push((0, vec![Event::Key(key(pressed))]));
        }
        let mut visible = Vec::new();
        let frames = frames(WINDOW, steps, |ui| {
            visible.push(numbered(ui, 20, Length::Cells(4)).visible);
        });
        // the first frame builds twice, and each frame with events
        // builds twice, so its last build is every second one
        assert_eq!(visible.len(), 2 * frames.len());
        visible.into_iter().skip(1).step_by(2).skip(1).collect()
    }

    #[test]
    fn up_and_down_scroll_a_focused_text_view_one_line_and_stop_at_the_ends() {
        use Key::*;
        let visible = visible_after_keys(&[Up, Down, Down, Up]);
        assert_eq!(visible, [0..4, 0..4, 1..5, 2..6, 1..5]);
    }

    #[test]
    fn page_keys_scroll_a_focused_text_view_a_page_and_home_and_end_go_to_its_ends() {
        use Key::*;
        let visible = visible_after_keys(&[PageDown, PageDown, PageUp, End, PageDown, Home]);
        assert_eq!(visible, [0..4, 4..8, 8..12, 4..8, 16..20, 16..20, 0..4]);
    }

    #[test]
    fn a_text_view_without_focus_leaves_the_keys_alone() {
        let steps = vec![(0, vec![]), (0, vec![Event::Key(key(Key::Down))])];
        let mut visible = Vec::new();
        frames(WINDOW, steps, |ui| {
            visible.push(numbered(ui, 20, Length::Cells(4)).visible);
        });
        assert_eq!(visible.last(), Some(&(0..4)));
    }
}
