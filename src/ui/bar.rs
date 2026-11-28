use super::{Id, Length, Spec, Ui, hash};
use crate::grid::Point;
use crate::panes::Axis;

/// Where a view sits in its content along one axis, in any unit the app
/// likes, the same for all three.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Span {
    /// The length of the whole content.
    pub content: f64,

    /// How far into the content the view starts.
    pub start: f64,

    /// The length of the view.
    pub view: f64,
}

impl Span {
    /// The content is longer than the view, so a bar shows.
    pub fn overflows(&self) -> bool {
        self.content > self.view
    }

    /// The furthest the view can start.
    fn spare(&self) -> f64 {
        (self.content - self.view).max(0.0)
    }
}

/// The length of a scroll bar's thumb over `room` pixels, at least `least`
/// pixels.
fn thumb_length(room: i32, span: Span, least: i32) -> i32 {
    let share = if span.content > 0.0 {
        room as f64 * span.view / span.content
    } else {
        room as f64
    };
    (share as i32).max(least).min(room)
}

/// Picks the x or the y of a pair, by the axis a bar runs along.
fn along<T>(axis: Axis, (x, y): (T, T)) -> T {
    match axis {
        Axis::Horizontal => x,
        Axis::Vertical => y,
    }
}

/// The id of the thumb in the bar with this id.
fn thumb_id(bar_id: Id) -> Id {
    if bar_id == Id::NONE {
        return Id::NONE;
    }
    Id(hash(bar_id.0, "##thumb").max(1))
}

impl Ui {
    /// The start that puts the thumb of the bar with this id under the
    /// pointer, in a frame in which the user drags the thumb along `axis`.
    pub(super) fn drag_bar(&mut self, bar_id: Id, axis: Axis, span: Span) -> Option<f64> {
        /// Where the pointer took hold of the thumb, from its start.
        #[derive(Clone, Copy, Default)]
        struct Grab(f64);

        let thumb_id = thumb_id(bar_id);
        let thumb = self.signal(thumb_id);
        let (at, bar) = (thumb.at?, self.rect(bar_id)?);
        let at = along(axis, at);
        if thumb.pressed {
            self.set_state(thumb_id, Grab(at));
        }
        if !thumb.held {
            return None;
        }

        // read in every build while held, so the grab is kept
        let grab = self.state::<Grab>(thumb_id).0;
        if along(axis, thumb.dragged) == 0.0 {
            return None;
        }
        let room = along(axis, (bar.width, bar.height));
        let least = self.metrics.cell(self.style.face).height;
        let track = room - thumb_length(room, span, least);
        if track <= 0 || !span.overflows() {
            return None;
        }
        let offset = along(axis, (thumb.rect.x - bar.x, thumb.rect.y - bar.y));
        let moved = offset as f64 + at - grab;
        Some((moved * span.spare() / track as f64).clamp(0.0, span.spare()))
    }

    /// A bar one cell across and `room` pixels along `axis`, whose thumb
    /// shows where `span`'s view sits in its content.
    pub(super) fn scroll_bar(&mut self, bar_id: Id, axis: Axis, span: Span, room: i32) {
        let style = self.style;
        let least = self.metrics.cell(style.face).height;
        let length = thumb_length(room, span, least);
        let spare = span.spare();
        let offset = if spare > 0.0 {
            ((room - length) as f64 * span.start.clamp(0.0, spare) / spare) as i32
        } else {
            0
        };
        let (width, height) = match axis {
            Axis::Horizontal => (Length::Fill(1), Length::Cells(1)),
            Axis::Vertical => (Length::Cells(1), Length::Fill(1)),
        };
        let bar = Spec {
            id: bar_id,
            width,
            height,
            face: style.face,
            ..Spec::default()
        };
        let (width, height, float) = match axis {
            Axis::Horizontal => (Length::Px(length), Length::Fill(1), (offset, 0)),
            Axis::Vertical => (Length::Fill(1), Length::Px(length), (0, offset)),
        };
        let thumb_id = thumb_id(bar_id);
        let thumb = Spec {
            id: thumb_id,
            width,
            height,
            float: Some(Point {
                x: float.0,
                y: float.1,
            }),
            radius: style.px(self, style.row_radius),
            look: style.selected,
            hovered: Some(style.hovered),
            pressed: Some(style.pressed),
            click: thumb_id != Id::NONE,
            ..Spec::default()
        };
        self.group(bar, |ui| {
            ui.leaf(thumb);
        });
    }
}
