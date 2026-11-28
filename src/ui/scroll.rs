use super::{Flow, Id, Length, RowsSignal, Signal, Span, Spec, Ui};
use crate::grid::Point;
use crate::panes::Axis;

/// How many cells, or rows, one notch of the wheel moves.
pub(super) const NOTCH: f64 = 3.0;

/// How far a `scroll` box's content is moved up, in pixels.
#[derive(Clone, Copy, Default)]
struct Offset(i32);

/// Where a `rows` box is scrolled to.
#[derive(Clone, Copy, Default)]
pub(super) struct RowsState {
    /// The row at the top.
    pub first: usize,

    /// Wheel travel short of a whole row, kept for the next notch.
    carry: f64,

    /// How many whole rows the box shows.
    whole: usize,
}

impl Ui {
    /// The height inside the box with this id in the last frame, or the
    /// window's height before it has one.
    fn inner_height(&self, id: Id, pad: [i32; 4]) -> i32 {
        let height = self
            .rect(id)
            .map_or(self.window.height, |rect| rect.height - pad[1] - pad[3]);
        height.max(0)
    }

    /// A clipping box whose content scrolls. It keeps its offset under its
    /// id, and shows a scroll bar down its right edge while the content is
    /// taller than the box.
    pub fn scroll(&mut self, spec: Spec, children: impl FnOnce(&mut Ui)) -> Signal {
        let id = spec.id;
        let signal = self.signal(id);
        let (content_id, bar_id) = if id == Id::NONE {
            (Id::NONE, Id::NONE)
        } else {
            (
                Id(super::hash(id.0, "##content").max(1)),
                Id(super::hash(id.0, "##bar").max(1)),
            )
        };
        let cell = self.metrics.cell(spec.face).height as f64;
        let room = self.inner_height(id, spec.pad);
        let content = self.rect(content_id).map_or(0, |rect| rect.height);
        let mut span = Span {
            content: content as f64,
            start: self.state::<Offset>(id).0 as f64 + signal.scrolled.1 * NOTCH * cell,
            view: room as f64,
        };
        if let Some(start) = self.drag_bar(bar_id, Axis::Vertical, span) {
            span.start = start;
        }
        let offset = (span.start.round() as i32).clamp(0, (content - room).max(0));
        span.start = offset as f64;
        self.set_state(id, Offset(offset));
        let content = Spec {
            id: content_id,
            flow: spec.flow,
            width: Length::Fill(1),
            height: Length::Children,
            float: Some(Point {
                x: spec.pad[0],
                y: spec.pad[1] - offset,
            }),
            ..Spec::default()
        };
        let view = Spec {
            width: Length::Fill(1),
            height: Length::Fill(1),
            pad: spec.pad,
            clip: true,
            ..Spec::default()
        };
        let outer = Spec {
            flow: Flow::Row,
            pad: [0; 4],
            clip: true,
            scroll: true,
            ..spec
        };
        let bar_room = self.rect(id).map_or(0, |rect| rect.height);
        self.group(outer, |ui| {
            ui.group(view, |ui| {
                ui.group(content, children);
            });
            if bar_id != Id::NONE && span.overflows() {
                ui.scroll_bar(bar_id, Axis::Vertical, span, bar_room);
            }
        })
    }

    /// A scrolling box of `count` rows, each `row_height` pixels high. `row`
    /// is called only for the rows in view.
    pub fn rows(
        &mut self,
        spec: Spec,
        count: usize,
        row_height: i32,
        mut row: impl FnMut(&mut Ui, usize),
    ) -> RowsSignal {
        let id = spec.id;
        let signal = self.signal(id);
        let row_height = row_height.max(1);

        let room = self.rows_room(id, spec.height, spec.pad);
        let whole = (room / row_height) as usize;
        let in_view = (room + row_height - 1) / row_height;
        let mut state = self.state::<RowsState>(id);
        state.carry += signal.scrolled.1 * NOTCH;
        let step = state.carry.trunc();
        state.carry -= step;
        let last_first = count.saturating_sub(whole) as i64;
        let first = state.first as i64 + step as i64;
        if !(0..=last_first).contains(&first) {
            state.carry = 0.0;
        }
        state.first = first.clamp(0, last_first) as usize;
        state.whole = whole;
        self.set_state(id, state);
        let visible = state.first..(state.first + in_view as usize).min(count);
        let content = Spec {
            width: Length::Fill(1),
            height: Length::Children,
            float: Some(Point {
                x: spec.pad[0],
                y: spec.pad[1],
            }),
            ..Spec::default()
        };
        let line = Spec {
            flow: Flow::Row,
            width: Length::Fill(1),
            height: Length::Px(row_height),
            ..Spec::default()
        };
        let outer = Spec {
            clip: true,
            scroll: true,
            ..spec
        };
        let rows = visible.clone();
        let signal = self.group(outer, |ui| {
            ui.group(content, |ui| {
                for index in rows {
                    ui.keyed(index, |ui| {
                        ui.group(line, |ui| row(ui, index));
                    });
                }
            });
        });
        RowsSignal { signal, visible }
    }

    /// The height inside a `rows` box with this id and height.
    pub(super) fn rows_room(&self, id: Id, height: Length, pad: [i32; 4]) -> i32 {
        // a box of a set height has its room in this frame, where the
        // last frame's could be from before the window changed size
        match height {
            Length::Px(height) => (height - pad[1] - pad[3]).max(0),
            _ => self.inner_height(id, pad),
        }
    }

    /// Scrolls the `rows` box with this id so that `row` is at the top, or
    /// as near it as the rows allow.
    pub(super) fn scroll_rows_to(&mut self, id: Id, row: usize) {
        let mut state = self.state::<RowsState>(id);
        state.first = row;
        state.carry = 0.0;
        self.set_state(id, state);
    }

    /// Scrolls the `rows` box with this id the least that brings `row` into view.
    pub fn scroll_to(&mut self, id: Id, row: usize) {
        let mut state = self.state::<RowsState>(id);
        if row < state.first || state.whole == 0 {
            state.first = row;
        } else if row >= state.first + state.whole {
            state.first = row + 1 - state.whole;
        } else {
            return;
        }
        state.carry = 0.0;
        self.set_state(id, state);
        self.requests.again = true;
    }
}

/// The height of a box of `count` rows, each `row_height` pixels high,
/// from a height that counts rows: `Cells(n)` is n rows, `Text` is one
/// row and `Children` is every row.
pub(super) fn rows_height(height: Length, count: usize, row_height: i32) -> Length {
    let rows =
        |count: usize| Length::Px(row_height.saturating_mul(count.min(i32::MAX as usize) as i32));
    match height {
        Length::Cells(count) => rows(count as usize),
        Length::Text => rows(1),
        Length::Children => rows(count),
        Length::Px(_) | Length::Fill(_) => height,
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{frames, move_to, press};
    use super::super::*;

    const WINDOW: Size = Size {
        width: 400,
        height: 300,
    };

    fn wheel(rows: f64) -> Event {
        Event::Scroll {
            at: (10.0, 10.0),
            rows,
            columns: 0.0,
        }
    }

    #[test]
    fn rows_builds_only_the_rows_in_view() {
        let mut built = Vec::new();
        let frames = frames(WINDOW, vec![(0, vec![]), (1, vec![])], |ui| {
            let spec = Spec {
                id: ui.id("list"),
                width: Length::Px(200),
                height: Length::Px(95),
                ..Spec::default()
            };
            built.clear();
            let rows = ui.rows(spec, 1000, 20, |ui, index| {
                built.push(index);
                ui.leaf(Spec {
                    text: if index == 2 { "two" } else { "" },
                    width: Length::Fill(1),
                    height: Length::Fill(1),
                    ..Spec::default()
                });
            });
            assert_eq!(rows.visible, built[0]..built[0] + built.len());
        });
        assert_eq!(built, [0, 1, 2, 3, 4]);
        assert_eq!(
            frames[1].rect_of("two"),
            Rect {
                x: 0,
                y: 40,
                width: 200,
                height: 20
            }
        );
    }

    #[test]
    fn the_wheel_moves_rows_three_at_a_notch_and_stops_at_the_last_row() {
        let steps = vec![
            (0, vec![]),
            (1, vec![wheel(1.0)]),
            (2, vec![wheel(0.5)]),
            (3, vec![wheel(0.5)]),
            (4, vec![wheel(-2.0)]),
            (5, vec![wheel(10.0)]),
        ];
        let mut firsts = Vec::new();
        frames(WINDOW, steps, |ui| {
            let spec = Spec {
                id: ui.id("list"),
                width: Length::Px(200),
                height: Length::Px(100),
                ..Spec::default()
            };
            let rows = ui.rows(spec, 12, 20, |_, _| {});
            firsts.push(rows.visible);
        });
        let last_of_each: Vec<Range<usize>> = [0, 2, 4, 6, 8, 10]
            .iter()
            .map(|&i| firsts[i].clone())
            .collect();
        assert_eq!(last_of_each, [0..5, 3..8, 4..9, 6..11, 0..5, 7..12]);
    }

    #[test]
    fn scroll_to_brings_a_row_into_view_by_the_least_travel() {
        let mut firsts = Vec::new();
        let mut step = 0;
        frames(WINDOW, vec![(0, vec![]); 6], |ui| {
            let id = ui.id("list");
            let spec = Spec {
                id,
                width: Length::Px(200),
                height: Length::Px(100),
                ..Spec::default()
            };
            match step {
                2 => ui.scroll_to(id, 8),
                3 => ui.scroll_to(id, 6),
                4 => ui.scroll_to(id, 1),
                _ => {}
            }
            step += 1;
            firsts.push(ui.rows(spec, 20, 20, |_, _| {}).visible.start);
        });
        assert_eq!(firsts, [0, 0, 4, 4, 1, 1]);
    }

    #[test]
    fn a_scroll_box_moves_its_content_by_three_cells_a_notch_within_its_content() {
        let steps = vec![
            (0, vec![]),
            (1, vec![]),
            (2, vec![wheel(1.0)]),
            (3, vec![wheel(5.0)]),
            (4, vec![wheel(-0.5)]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            let spec = Spec {
                id: ui.id("scroll"),
                width: Length::Px(200),
                height: Length::Px(100),
                ..Spec::default()
            };
            ui.scroll(spec, |ui| {
                for label in ["a", "b", "c", "d", "e", "f", "g", "h"] {
                    ui.leaf(Spec {
                        text: label,
                        width: Length::Text,
                        height: Length::Text,
                        ..Spec::default()
                    });
                }
            });
        });
        let tops: Vec<i32> = frames.iter().map(|frame| frame.rect_of("a").y).collect();
        assert_eq!(tops, [0, 0, -60, -60, -30]);
    }

    fn letters(ui: &mut Ui, count: usize) {
        let spec = Spec {
            id: ui.id("scroll"),
            width: Length::Px(200),
            height: Length::Px(100),
            ..Spec::default()
        };
        ui.scroll(spec, |ui| {
            for label in ["a", "b", "c", "d", "e", "f", "g", "h"].iter().take(count) {
                ui.leaf(Spec {
                    text: label,
                    width: Length::Fill(1),
                    height: Length::Text,
                    ..Spec::default()
                });
            }
        });
    }

    #[test]
    fn a_scroll_box_gives_a_cell_on_its_right_to_a_bar_only_while_its_content_is_taller() {
        let mut count = 5;
        let frames = frames(WINDOW, vec![(0, vec![]); 4], |ui| {
            letters(ui, count);
            count = 8;
        });
        assert_eq!(frames[1].rect_of("a").width, 200);
        assert_eq!(frames[3].rect_of("a").width, 190);
    }

    #[test]
    fn dragging_a_scroll_box_thumb_moves_its_content_with_it() {
        let steps = vec![
            (0, vec![]),
            (1, vec![]),
            (2, vec![]),
            (3, vec![press((195.0, 5.0), 3)]),
            (4, vec![move_to((195.0, 25.0))]),
        ];
        let frames = frames(WINDOW, steps, |ui| letters(ui, 8));

        // the thumb is 100 * 100 / 160 = 62 pixels long, so 38 pixels of
        // track stand for 60 of content and 20 pixels move it 31.6
        assert_eq!(frames[4].rect_of("a").y, -32);
    }
}
