use std::mem;

use super::scroll::{RowsState, rows_height};
use super::{Column, Flow, Id, Length, Look, Signal, Span, Spec, Ui, hash};
use crate::grid::{Size, scaled};
use crate::image::Image;
use crate::input::Key;
use crate::panes::Axis;
use crate::scene::Face;
use crate::theme::Palette;

pub(super) const CLOSE_ICON: char = '\u{f0156}';

/// The glyphs a spinner shows in turn, a dot circling a braille cell.
const SPINNER: [char; 10] = ['⠋', '⠙', '⠹', '⠸', '⠼', '⠴', '⠦', '⠧', '⠇', '⠏'];

/// How long a spinner shows each glyph, so it turns once a second.
const SPINNER_STEP_MS: u64 = 100;

/// The corner radius of a tab's pill, for `scaled`.
pub(super) const PILL_RADIUS: i32 = 4;

/// The measurements and colours widgets build their boxes from. Lengths
/// are in pixels at a cell `mockup` pixels tall, and `px` scales them.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Style {
    pub face: Face,
    pub bold: Face,

    /// The cell height these lengths were designed at.
    pub mockup: i32,
    pub row: i32,

    /// The padding inside a container, and either side of a button's label.
    pub padding: i32,
    pub radius: i32,
    pub row_radius: i32,
    pub shadow: i32,

    /// How far a row's text sits inside its fill.
    pub inset: i32,

    /// The space above and below each row's fill, inside the row.
    pub fill_gap: i32,
    pub header_gap: i32,
    pub header_below: i32,

    /// Whether a rule spanning a box parts its field from its list.
    pub rules: bool,
    pub rule_above: i32,
    pub rule_below: i32,
    pub error_above: i32,
    pub plain: Look,
    pub hovered: Look,
    pub pressed: Look,

    /// The look of a shown tab, a selected row and a toggle that is on.
    pub selected: Look,
    pub disabled: Look,

    /// The colours a focused box takes over its own look. A colour left
    /// `None` keeps the box's own.
    pub focused: Look,
}

impl Style {
    /// The style of boxes at the pointer or over a name, in the chrome face.
    pub fn small(palette: &Palette) -> Style {
        Style {
            face: Face::Chrome,
            bold: Face::ChromeBold,
            mockup: 18,
            row: 22,
            padding: 6,
            radius: 8,
            row_radius: 5,
            shadow: 4,
            inset: 6,
            fill_gap: 1,
            header_gap: 2,
            header_below: 4,
            rules: false,
            rule_above: 0,
            rule_below: 0,
            error_above: 5,
            ..Style::large(palette)
        }
    }

    /// The style of boxes in the middle of the window, in the menu face.
    pub fn large(palette: &Palette) -> Style {
        let text = Some(palette.foreground);
        Style {
            face: Face::Menu,
            bold: Face::MenuBold,
            mockup: 25,
            row: 40,
            padding: 16,
            radius: 12,
            row_radius: 8,
            shadow: 6,
            inset: 10,
            fill_gap: 1,
            header_gap: 5,
            header_below: 10,
            rules: true,
            rule_above: 6,
            rule_below: 8,
            error_above: 13,
            plain: Look {
                text,
                ..Look::default()
            },
            hovered: Look {
                fill: Some(palette.selection),
                text,
                ..Look::default()
            },
            pressed: Look {
                fill: Some(palette.selection),
                border: Some(palette.accent),
                text,
            },
            selected: Look {
                fill: Some(palette.selection),
                text,
                ..Look::default()
            },
            disabled: Look {
                text: Some(palette.muted),
                ..Look::default()
            },
            focused: Look {
                border: Some(palette.accent),
                ..Look::default()
            },
        }
    }

    /// `px`, a length at `mockup`, scaled to this style's face in the current frame.
    pub fn px(&self, ui: &Ui, px: i32) -> i32 {
        let cell = ui.metrics.cell(self.face).height;
        (px * cell + self.mockup / 2) / self.mockup
    }
}

/// What a `tabs` strip built.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct TabsSignal {
    /// The tab whose close button was clicked.
    pub closed: Option<usize>,

    /// The tab the pointer is over, with its pill's signal.
    pub hovered: Option<(usize, Signal)>,
}

/// What a `list` built.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct ListSignal {
    /// The signal of the list's own box.
    pub signal: Signal,

    /// The row that was double clicked or had Enter pressed on it.
    pub activated: Option<usize>,
}

/// What `Ui::list_input` found for the list it is about to build.
pub(super) struct ListInput {
    rows_id: Id,
    bar_id: Id,
    row_height: i32,

    /// The height of the rows box.
    height: Length,

    /// The height inside the rows box.
    room: i32,

    /// How many whole rows fit in `room`.
    whole: usize,

    /// The row Enter was pressed on.
    activated: Option<usize>,
}

/// A bar's span over `count` rows with `whole` of them in view, from `first`.
pub(super) fn rows_span(count: usize, first: usize, whole: usize) -> Span {
    Span {
        content: count as f64,
        start: first as f64,
        view: whole as f64,
    }
}

/// `signal` with Enter or Space on the focused box counted as a click.
pub(super) fn click_or_key(signal: Signal) -> Signal {
    Signal {
        clicked: signal.clicked || signal.activated,
        ..signal
    }
}

impl Ui {
    pub fn row(&mut self, children: impl FnOnce(&mut Ui)) {
        self.line_of_boxes(Flow::Row, children);
    }

    pub fn column(&mut self, children: impl FnOnce(&mut Ui)) {
        self.line_of_boxes(Flow::Column, children);
    }

    fn line_of_boxes(&mut self, flow: Flow, children: impl FnOnce(&mut Ui)) {
        let spec = Spec {
            flow,
            width: Length::Fill(1),
            height: Length::Children,
            ..Spec::default()
        };
        self.group(spec, children);
    }

    /// Empty room along the parent's flow. `space(Length::Fill(1))` pushes
    /// what follows to the far side.
    pub fn space(&mut self, length: Length) {
        let (width, height) = match self.boxes[self.parent].flow {
            Flow::Row => (length, Length::Px(0)),
            Flow::Column => (Length::Px(0), length),
        };
        self.leaf(Spec {
            width,
            height,
            ..Spec::default()
        });
    }

    /// A box that shows `image` at its own size, one image pixel per
    /// screen pixel.
    pub fn image(&mut self, image: &Image) -> Signal {
        let seed = self.seeds.last().copied().unwrap_or(0);
        let id = Id(hash(seed, ("image", image.id())).max(1));
        let size = Size {
            width: image.width() as i32,
            height: image.height() as i32,
        };
        let index = self.push(&Spec {
            id,
            width: Length::Px(size.width),
            height: Length::Px(size.height),
            click: true,
            ..Spec::default()
        });
        self.boxes[index].image = Some((image.id(), size));
        self.signal(id)
    }

    pub fn label(&mut self, text: &str) {
        let spec = self.row_box(text, self.style.face, 0);
        self.leaf(spec);
    }

    /// A box one cell wide that turns while it is built in each frame,
    /// to show that the app is busy.
    pub fn spinner(&mut self) {
        let step = self.now_ms / SPINNER_STEP_MS;
        let mut text = [0; 4];
        let text = SPINNER[(step % SPINNER.len() as u64) as usize].encode_utf8(&mut text);
        let spec = self.row_box(text, self.style.face, 0);
        self.leaf(spec);
        self.paint_at((step + 1) * SPINNER_STEP_MS);
    }

    /// A button holding `label`. Enter or Space on it while it has focus
    /// counts as a click.
    pub fn button(&mut self, label: &str) -> Signal {
        let side = self.style.px(self, self.style.padding);
        let spec = Spec {
            id: self.widget_id(label),
            ..self.clickable(self.row_box(label, self.style.face, side))
        };
        click_or_key(self.leaf(spec))
    }

    /// One glyph from the icon font.
    pub fn icon_button(&mut self, id: Id, icon: char) -> Signal {
        let mut text = [0; 4];
        let text = icon.encode_utf8(&mut text);
        let cell = self.metrics.cell(Face::Icon);
        let side = (self.style.px(self, self.style.row) - cell.width).max(0) / 2;
        let spec = Spec {
            id: if self.disabled { Id::NONE } else { id },
            width: Length::Cells(1),
            ..self.clickable(self.row_box(text, Face::Icon, side))
        };
        click_or_key(self.leaf(spec))
    }

    /// A button that flips `on` when clicked, and shows the selected look
    /// while `on`.
    pub fn toggle(&mut self, label: &str, on: &mut bool) -> Signal {
        let style = self.style;
        let face = if *on { style.bold } else { style.face };
        let side = style.px(self, style.padding);
        let mut spec = self.row_box(label, face, side);
        if *on && !self.disabled {
            spec.look = style.selected;
        }
        let spec = Spec {
            id: self.widget_id(label),
            ..self.clickable(spec)
        };
        let signal = click_or_key(self.leaf(spec));
        if signal.clicked {
            *on = !*on;
        }
        signal
    }

    /// A line across the parent's flow.
    pub fn separator(&mut self) {
        let line = self.line();
        let (width, height) = match self.boxes[self.parent].flow {
            Flow::Column => (Length::Fill(1), Length::Px(line)),
            Flow::Row => (
                Length::Px(line),
                Length::Px(self.style.px(self, self.style.row)),
            ),
        };
        self.leaf(Spec {
            width,
            height,
            look: Look {
                fill: Some(self.palette.border),
                ..Look::default()
            },
            ..Spec::default()
        });
    }

    /// A strip of tabs, one pill per label. A click on a tab sets `shown`.
    /// With `closable`, each tab has a close mark, and a click on it is
    /// reported and changes nothing.
    pub fn tabs(
        &mut self,
        id: Id,
        labels: &[&str],
        shown: &mut usize,
        closable: bool,
    ) -> TabsSignal {
        let mut closed = None;
        let mut hovered = None;
        let strip = Spec {
            id,
            flow: Flow::Row,
            width: Length::Fill(1),
            height: Length::Children,
            ..Spec::default()
        };
        self.group(strip, |ui| {
            for (index, label) in labels.iter().enumerate() {
                if index > 0 {
                    ui.space(Length::Cells(1));
                }
                ui.keyed(index, |ui| {
                    let (signal, close) = ui.tab(label, index == *shown, closable);
                    if signal.clicked {
                        *shown = index;
                    }
                    if signal.hovered {
                        hovered = Some((index, signal));
                    }
                    if close {
                        closed = Some(index);
                    }
                });
            }
        });
        TabsSignal { closed, hovered }
    }

    /// One tab's pill, with a click on it or Enter or Space counted as a
    /// click, and whether its close mark was clicked.
    fn tab(&mut self, label: &str, shown: bool, closable: bool) -> (Signal, bool) {
        let style = self.style;
        let cell = self.metrics.cell(style.face);
        let room = (style.px(self, style.row) - cell.height).max(0);
        let look = match (self.disabled, shown) {
            (true, _) => style.disabled,
            (false, true) => style.selected,
            (false, false) => style.plain,
        };
        let text = Look {
            text: look.text,
            ..Look::default()
        };
        let pill = self.clickable(Spec {
            id: self.widget_id("tab"),
            flow: Flow::Row,
            pad: [cell.width, room / 2, cell.width, room - room / 2],
            radius: scaled(PILL_RADIUS, cell.height),
            look,
            ..Spec::default()
        });
        let mut close = false;
        let signal = self.group(pill, |ui| {
            ui.leaf(Spec {
                text: label,
                width: Length::Text,
                height: Length::Text,
                face: if shown { style.bold } else { style.face },
                look: text,
                ..Spec::default()
            });
            if !closable {
                return;
            }
            ui.space(Length::Cells(1));
            let id = ui.widget_id("close");
            let mut buffer = [0; 4];
            let mark = Spec {
                id,
                text: CLOSE_ICON.encode_utf8(&mut buffer),
                width: Length::Cells(1),
                height: Length::Cells(1),
                face: Face::Icon,
                radius: style.px(ui, style.row_radius),
                look: text,
                click: id != Id::NONE,
                // the pressed look, since the hovered look's fill is
                // the fill of the shown tab the mark sits on
                hovered: (id != Id::NONE).then_some(style.pressed),
                pressed: (id != Id::NONE).then_some(style.pressed),
                ..Spec::default()
            };
            close = ui.leaf(mark).clicked;
        });
        (click_or_key(signal), close)
    }

    /// A scrolling list of `count` rows, each one row of the style high.
    /// `height` counts rows: `Length::Cells(12)` shows twelve, and
    /// `Length::Fill(1)` fills the height the parent gives the list. `row`
    /// builds the inside of a row, and is called only for the rows in view.
    /// The arrow keys, Home, End, Page Up and Page Down move `selected` and
    /// keep it in view, and a click selects a row.
    pub fn list(
        &mut self,
        id: Id,
        count: usize,
        height: Length,
        selected: &mut usize,
        row: impl FnMut(&mut Ui, usize),
    ) -> ListSignal {
        let input = self.list_input(id, count, height, selected, |_, _| None);
        self.list_build(id, &[], count, selected, input, row)
    }

    /// Moves `selected` by the keys pressed on the list with this id, and
    /// its rows by a drag on its bar, before the list is built.
    /// `more_keys` takes each key the list does not with the selected
    /// row, and returns the row to select, or `None` to leave the key
    /// unused.
    pub(super) fn list_input(
        &mut self,
        id: Id,
        count: usize,
        height: Length,
        selected: &mut usize,
        mut more_keys: impl FnMut(Key, usize) -> Option<usize>,
    ) -> ListInput {
        let style = self.style;
        let row_height = style.px(self, style.row).max(1);
        let rows_id = Id(super::hash(id.0, "##rows").max(1));
        let bar_id = if self.disabled {
            Id::NONE
        } else {
            Id(super::hash(id.0, "##bar").max(1))
        };
        let height = rows_height(height, count, row_height);
        let room = self.rows_room(rows_id, height, [0; 4]);
        let whole = (room / row_height) as usize;
        let mut activated = None;
        if !self.disabled {
            activated = self.list_keys(id, rows_id, count, whole.max(1), selected, &mut more_keys);
            let first = self.state::<RowsState>(rows_id).first;
            let span = rows_span(count, first, whole);
            if let Some(first) = self.drag_bar(bar_id, Axis::Vertical, span) {
                self.scroll_rows_to(rows_id, first.round() as usize);
            }
        }
        ListInput {
            rows_id,
            bar_id,
            row_height,
            height,
            room,
            whole,
            activated,
        }
    }

    /// Builds the list `list_input` took the input of, with a header that
    /// titles `columns` when there are any.
    pub(super) fn list_build(
        &mut self,
        id: Id,
        columns: &[Column],
        count: usize,
        selected: &mut usize,
        input: ListInput,
        mut row: impl FnMut(&mut Ui, usize),
    ) -> ListSignal {
        let style = self.style;
        let disabled = self.disabled;
        let ListInput {
            rows_id,
            bar_id,
            row_height,
            height,
            room,
            whole,
            mut activated,
        } = input;
        let line = self.line();
        let outer = Spec {
            id,
            width: Length::Fill(1),
            height: match height {
                Length::Fill(_) => height,
                _ => Length::Children,
            },
            pad: [line; 4],
            radius: style.px(self, style.radius),
            look: style.plain,
            focused: (!disabled).then_some(style.focused),
            focus: !disabled,
            ..Spec::default()
        };
        let body = Spec {
            flow: Flow::Row,
            width: Length::Fill(1),
            height,
            ..Spec::default()
        };
        let bar = rows_span(count, 0, whole).overflows();
        let signal = self.group(outer, |ui| {
            if !columns.is_empty() {
                ui.table_header(columns, bar);
            }
            ui.group(body, |ui| {
                let rows = Spec {
                    id: rows_id,
                    width: Length::Fill(1),
                    height,
                    ..Spec::default()
                };
                let rows = ui.rows(rows, count, row_height, |ui, index| {
                    let is_selected = index == *selected;
                    let look = match (disabled, is_selected) {
                        (true, _) => style.disabled,
                        (false, true) => style.selected,
                        (false, false) => style.plain,
                    };
                    let inset = style.px(ui, style.inset);
                    let spec = Spec {
                        id: if disabled { Id::NONE } else { ui.id("row") },
                        flow: Flow::Row,
                        width: Length::Fill(1),
                        height: Length::Fill(1),
                        pad: [inset, 0, inset, 0],
                        radius: style.px(ui, style.row_radius),
                        look,
                        hovered: (!disabled).then_some(style.hovered),
                        click: !disabled,
                        ..Spec::default()
                    };
                    let face = if is_selected { style.bold } else { style.face };
                    let row_style = Style { face, ..style };
                    let clicked = ui.group(spec, |ui| ui.style(row_style, |ui| row(ui, index)));
                    if clicked.clicked {
                        *selected = index;
                        ui.focus(id);
                    }
                    if clicked.double_clicked {
                        activated = Some(index);
                    }
                });
                if bar {
                    let span = rows_span(count, rows.visible.start, whole);
                    ui.scroll_bar(bar_id, Axis::Vertical, span, room);
                }
            });
        });
        ListSignal { signal, activated }
    }

    /// Moves `selected` by the keys pressed on the list with this id, and
    /// returns the row Enter was pressed on.
    fn list_keys(
        &mut self,
        id: Id,
        rows_id: Id,
        count: usize,
        page: usize,
        selected: &mut usize,
        more_keys: &mut impl FnMut(Key, usize) -> Option<usize>,
    ) -> Option<usize> {
        let keys = self.take_keys(id);
        let last = count.checked_sub(1)?;
        let mut activated = None;
        let mut moved = false;
        for key in keys {
            let current = (*selected).min(last);
            *selected = match key.key {
                Key::Up => current.saturating_sub(1),
                Key::Down => (current + 1).min(last),
                Key::Home => 0,
                Key::End => last,
                Key::PageUp => current.saturating_sub(page),
                Key::PageDown => (current + page).min(last),
                Key::Enter => {
                    activated = Some(current);
                    continue;
                }
                other => match more_keys(other, current) {
                    Some(row) => row.min(last),
                    None => continue,
                },
            };
            moved = true;
        }
        if moved {
            self.scroll_to(rows_id, *selected);
        }
        activated
    }

    /// Builds `children` with widgets that take no input and show the
    /// disabled look, when `disabled`.
    pub fn disabled(&mut self, disabled: bool, children: impl FnOnce(&mut Ui)) {
        let outer = self.disabled;
        self.disabled = outer || disabled;
        children(self);
        self.disabled = outer;
    }

    /// Builds `children` with widgets in `style`.
    pub fn style(&mut self, style: Style, children: impl FnOnce(&mut Ui)) {
        let outer = mem::replace(&mut self.style, style);
        children(self);
        self.style = outer;
    }

    /// The id of a widget known by `label`, or `Id::NONE` inside `disabled`.
    fn widget_id(&self, label: &str) -> Id {
        if self.disabled {
            Id::NONE
        } else {
            self.id(label)
        }
    }

    /// A box one row of the style high around `text`, with `side` pixels
    /// either side of it.
    pub(super) fn row_box<'a>(&self, text: &'a str, face: Face, side: i32) -> Spec<'a> {
        let style = self.style;
        let room = (style.px(self, style.row) - self.metrics.cell(face).height).max(0);
        Spec {
            text,
            width: Length::Text,
            height: Length::Text,
            pad: [side, room / 2, side, room - room / 2],
            face,
            radius: style.px(self, style.row_radius),
            look: if self.disabled {
                style.disabled
            } else {
                style.plain
            },
            ..Spec::default()
        }
    }

    /// `spec` taking clicks and focus, with the style's looks for each
    /// state, unless inside `disabled`.
    pub(super) fn clickable<'a>(&self, spec: Spec<'a>) -> Spec<'a> {
        if self.disabled {
            return spec;
        }
        let focused = self.style.focused;
        Spec {
            click: true,
            focus: true,
            hovered: Some(self.style.hovered),
            pressed: Some(self.style.pressed),
            focused: Some(Look {
                fill: focused.fill.or(spec.look.fill),
                border: focused.border.or(spec.look.border),
                text: focused.text.or(spec.look.text),
            }),
            ..spec
        }
    }

    /// The width of a drawn line.
    pub(super) fn line(&self) -> i32 {
        (self.metrics.cell(self.style.face).width / 8).max(1)
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{self, click, frame, frames, key, move_to, press};
    use super::super::*;
    use crate::input::{Event, Key};
    use crate::scene::{Filter, Shape};

    const WINDOW: Size = Size {
        width: 400,
        height: 300,
    };

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn press_key(pressed: Key) -> Vec<Event> {
        vec![Event::Key(key(pressed))]
    }

    /// The face and colour `text` was drawn in.
    fn drawn(frame: &test::Frame, shown: &str) -> (Face, Rgba) {
        (frame.scene.shapes.iter())
            .find_map(|shape| match shape {
                Shape::Text {
                    text, face, color, ..
                } if text == shown => Some((*face, *color)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no text {shown:?} was drawn"))
    }

    /// The fill of the rounded shape drawn at `at`.
    fn rounded_fill(frame: &test::Frame, at: Rect) -> Option<Rgba> {
        frame.scene.shapes.iter().find_map(|shape| match shape {
            Shape::Rounded { rect, fill, .. } if *rect == at => Some(*fill),
            _ => None,
        })
    }

    #[test]
    fn the_small_and_large_styles_scale_their_rows_from_their_own_mockup_cells() {
        frame(WINDOW, |ui| {
            let palette = ui.palette().clone();
            let (small, large) = (Style::small(&palette), Style::large(&palette));
            assert_eq!((small.mockup, small.row, small.padding), (18, 22, 6));
            assert_eq!((large.mockup, large.row, large.padding), (25, 40, 16));
            assert_eq!(small.px(ui, small.row), 24);
            assert_eq!(large.px(ui, large.row), 40);
            assert_eq!(small.selected.fill, Some(palette.selection));
            assert_eq!(small.disabled.text, Some(palette.muted));
        });
    }

    #[test]
    fn a_label_is_one_row_high_with_its_text_in_the_middle() {
        let frame = frame(WINDOW, |ui| ui.label("name"));
        assert_eq!(frame.rect_of("name"), rect(0, 0, 40, 24));
        assert!(frame.scene.shapes.iter().any(
            |shape| matches!(shape, Shape::Text { at, text, .. } if text == "name" && at.y == 2)
        ));
    }

    #[test]
    fn a_spinner_steps_to_the_next_glyph_each_tenth_of_a_second_and_asks_for_that_paint() {
        let steps = vec![(0, vec![]), (99, vec![]), (100, vec![]), (1050, vec![])];
        let frames = frames(WINDOW, steps, |ui| {
            if ui.now_ms() < 1000 {
                ui.spinner();
            }
        });
        assert_eq!(frames[0].rect_of("⠋"), rect(0, 0, 10, 24));
        assert_eq!(frames[1].requests.paint_at, Some(100));
        frames[1].rect_of("⠋");
        frames[2].rect_of("⠙");
        assert_eq!(frames[2].requests.paint_at, Some(200));
        assert!(!frames[2].requests.again);
        assert_eq!(frames[2].requests.wake_at, None);
        assert_eq!(frames[3].requests.paint_at, None);
    }

    #[test]
    fn a_button_is_its_label_with_the_padding_either_side_and_one_row_high() {
        let mut clicks = 0;
        let steps = vec![(0, vec![]), (10, click((20.0, 10.0), 10))];
        let frames = frames(WINDOW, steps, |ui| {
            if ui.button("Click").clicked {
                clicks += 1;
            }
        });
        assert_eq!(clicks, 1);
        assert_eq!(frames[0].rect_of("Click"), rect(0, 0, 64, 24));
        assert!(frames[1].signal_of("Click").clicked);
    }

    #[test]
    fn enter_on_a_focused_button_counts_as_a_click() {
        let mut clicks = 0;
        let steps = vec![
            (0, vec![]),
            (0, press_key(Key::Tab)),
            (0, press_key(Key::Enter)),
        ];
        frames(WINDOW, steps, |ui| {
            if ui.button("Go").clicked {
                clicks += 1;
            }
        });
        assert_eq!(clicks, 1);
    }

    #[test]
    fn an_icon_button_is_one_glyph_in_a_square_one_row_high() {
        let mut clicks = 0;
        let steps = vec![(0, vec![]), (10, click((12.0, 12.0), 10))];
        let frames = frames(WINDOW, steps, |ui| {
            let id = ui.id("zoom");
            if ui.icon_button(id, '\u{f0293}').clicked {
                clicks += 1;
            }
        });
        assert_eq!(clicks, 1);
        assert_eq!(frames[0].rect_of("\u{f0293}"), rect(0, 0, 24, 24));
        assert_eq!(drawn(&frames[0], "\u{f0293}").0, Face::Icon);
    }

    #[test]
    fn a_toggle_flips_on_a_click_and_shows_the_selected_look_in_bold_while_on() {
        let mut on = false;
        let mut seen = Vec::new();
        let steps = vec![
            (0, vec![]),
            (10, click((10.0, 10.0), 10)),
            (20, vec![move_to((300.0, 200.0))]),
            (200, vec![]),
            (300, click((10.0, 10.0), 300)),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.toggle("Wrap", &mut on);
            seen.push(on);
        });
        assert_eq!(seen[..2], [false, true]);
        assert!(!on);
        let selection = Palette::default().selection;
        assert_eq!(drawn(&frames[0], "Wrap").0, Face::Chrome);
        assert_eq!(drawn(&frames[3], "Wrap").0, Face::ChromeBold);
        assert_eq!(rounded_fill(&frames[0], rect(0, 0, 54, 24)), None);
        assert_eq!(
            rounded_fill(&frames[3], rect(0, 0, 54, 24)),
            Some(selection)
        );
    }

    #[test]
    fn a_separator_is_a_line_across_the_flow_in_the_border_colour() {
        let border = Palette::default().border;
        let frame = frame(WINDOW, |ui| {
            ui.column(|ui| {
                ui.label("above");
                ui.separator();
                ui.label("below");
            });
        });
        assert!(frame.scene.shapes.iter().any(|shape| matches!(
            shape,
            Shape::Rect { rect: at, color } if *at == rect(0, 24, 400, 1) && *color == border
        )));
        assert_eq!(frame.rect_of("below").y, 25);
    }

    #[test]
    fn a_row_and_a_column_differ_only_in_their_flow_and_space_pushes_to_the_far_side() {
        let frame = frame(WINDOW, |ui| {
            ui.column(|ui| {
                ui.row(|ui| {
                    ui.label("a");
                    ui.space(Length::Fill(1));
                    ui.label("b");
                });
                ui.space(Length::Cells(1));
                ui.label("c");
            });
        });
        assert_eq!(frame.rect_of("a"), rect(0, 0, 10, 24));
        assert_eq!(frame.rect_of("b"), rect(390, 0, 10, 24));
        assert_eq!(frame.rect_of("c"), rect(0, 44, 10, 24));
    }

    #[test]
    fn style_builds_the_widgets_inside_it_in_another_style_and_no_others() {
        let frame = frame(WINDOW, |ui| {
            let large = Style::large(ui.palette());
            ui.style(large, |ui| ui.label("big"));
            ui.label("small");
        });
        assert_eq!(frame.rect_of("big"), rect(0, 0, 36, 40));
        assert_eq!(drawn(&frame, "big").0, Face::Menu);
        assert_eq!(frame.rect_of("small"), rect(0, 40, 50, 24));
    }

    fn tabs(ui: &mut Ui, shown: &mut usize, closable: bool) -> TabsSignal {
        let id = ui.id("tabs");
        ui.tabs(id, &["one", "two", "three"], shown, closable)
    }

    #[test]
    fn a_click_on_a_tab_shows_it_and_the_shown_tab_is_a_bold_pill() {
        let mut shown = 0;
        let steps = vec![(0, vec![]), (10, click((80.0, 10.0), 10))];
        let frames = frames(WINDOW, steps, |ui| {
            assert_eq!(tabs(ui, &mut shown, false).closed, None);
        });
        assert_eq!(shown, 1);
        assert_eq!(frames[0].rect_of("one"), rect(10, 2, 30, 20));
        assert_eq!(frames[0].rect_of("two"), rect(70, 2, 30, 20));
        let selection = Palette::default().selection;
        assert_eq!(
            rounded_fill(&frames[0], rect(0, 0, 50, 24)),
            Some(selection)
        );
        assert_eq!(drawn(&frames[1], "two").0, Face::ChromeBold);
        assert_eq!(drawn(&frames[1], "one").0, Face::Chrome);
    }

    #[test]
    fn a_click_on_a_close_mark_reports_the_tab_and_changes_nothing() {
        let mut shown = 0;
        let mut closed = Vec::new();
        let steps = vec![(0, vec![]), (10, click((135.0, 12.0), 10))];
        let frames = frames(WINDOW, steps, |ui| {
            closed.push(tabs(ui, &mut shown, true).closed);
        });
        assert_eq!(frames[0].rect_of("two"), rect(90, 2, 30, 20));
        assert_eq!(closed, [None, Some(1), None]);
        assert_eq!(shown, 0);
    }

    #[test]
    fn the_tab_under_the_pointer_is_reported_and_takes_a_tooltip() {
        let mut shown = 0;
        let mut hovered = Vec::new();
        let steps = vec![
            (0, vec![]),
            (10, vec![move_to((80.0, 10.0))]),
            (600, vec![]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            let tabs = tabs(ui, &mut shown, false);
            hovered.push(tabs.hovered.map(|(index, _)| index));
            if let Some((index, signal)) = tabs.hovered {
                ui.tooltip(signal, &format!("tab {index}"));
            }
        });
        assert_eq!(hovered, [None, Some(1), Some(1), Some(1)]);
        assert!(!frames[1].shows("tab 1"));
        assert_eq!(frames[2].rect_of("tab 1").x, 60);
    }

    /// A list of `count` rows, four rows high, in a box 300 wide, so its
    /// rows box is 288 by 96 inside a one-pixel line and beside a bar ten
    /// pixels wide.
    fn list(ui: &mut Ui, count: usize, selected: &mut usize, built: &mut Vec<usize>) -> ListSignal {
        let mut signal = ListSignal::default();
        let frame = Spec {
            width: Length::Px(300),
            ..Spec::default()
        };
        ui.group(frame, |ui| {
            let id = ui.id("list");
            signal = ui.list(id, count, Length::Cells(4), selected, |ui, index| {
                built.push(index);
                ui.label(&format!("row {index}"));
            });
        });
        signal
    }

    #[test]
    fn a_list_of_a_hundred_thousand_rows_builds_only_the_rows_in_view() {
        let mut built = Vec::new();
        let mut selected = 0;
        frames(WINDOW, vec![(0, vec![]), (1, vec![])], |ui| {
            built.clear();
            list(ui, 100_000, &mut selected, &mut built);
        });
        assert_eq!(built, [0, 1, 2, 3]);
    }

    #[test]
    fn a_list_inside_a_column_is_its_rows_high() {
        let mut rects = Vec::new();
        let mut selected = 0;
        frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            let id = ui.id("list");
            rects.push(ui.rect(id));
            ui.column(|ui| {
                ui.label("above");
                ui.list(id, 100, Length::Cells(5), &mut selected, |ui, index| {
                    ui.label(&format!("row {index}"));
                });
                ui.label("below");
            });
        });
        assert_eq!(rects[1], Some(rect(0, 24, 400, 5 * 24 + 2)));
    }

    #[test]
    fn a_filling_list_inside_a_column_takes_the_height_below_the_rows_above_it() {
        let mut rects = Vec::new();
        let mut built = Vec::new();
        let mut selected = 0;
        frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            let id = ui.id("list");
            rects.push(ui.rect(id));
            built.clear();
            ui.column(|ui| {
                ui.label("above");
                ui.list(id, 100, Length::Fill(1), &mut selected, |ui, index| {
                    built.push(index);
                    ui.label(&format!("row {index}"));
                });
            });
        });
        assert_eq!(rects[1], Some(rect(0, 24, 400, 276)));
        assert_eq!(built, (0..12).collect::<Vec<_>>());
    }

    #[test]
    fn page_down_on_a_filling_list_moves_by_the_whole_rows_that_fit() {
        let mut selected = 0;
        let steps = vec![
            (0, vec![]),
            (1, vec![]),
            (2, click((50.0, 10.0), 2)),
            (3, press_key(Key::PageDown)),
        ];
        frames(WINDOW, steps, |ui| {
            let id = ui.id("list");
            ui.list(id, 100, Length::Fill(1), &mut selected, |ui, index| {
                ui.label(&format!("row {index}"));
            });
        });

        // 298 pixels inside the list's line hold 12 whole rows of 24
        assert_eq!(selected, 12);
    }

    #[test]
    fn a_list_counts_its_height_in_rows() {
        let mut heights = Vec::new();
        let mut selected = 0;
        frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            let ids = [ui.id("cells"), ui.id("text"), ui.id("children")];
            heights.push(ids.map(|id| ui.rect(id).map(|rect| rect.height)));
            for (id, height) in
                ids.into_iter()
                    .zip([Length::Cells(3), Length::Text, Length::Children])
            {
                ui.list(id, 2, height, &mut selected, |_, _| {});
            }
        });
        assert_eq!(
            heights[1],
            [Some(3 * 24 + 2), Some(24 + 2), Some(2 * 24 + 2)]
        );
    }

    #[test]
    fn a_click_selects_a_row_and_a_double_click_activates_it() {
        let mut selected = 0;
        let mut activated = Vec::new();
        let steps = vec![
            (0, vec![]),
            (1, vec![]),
            (10, click((50.0, 55.0), 10)),
            (20, click((50.0, 55.0), 20)),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            activated.push(list(ui, 20, &mut selected, &mut Vec::new()).activated);
        });
        assert_eq!(selected, 2);
        assert_eq!(activated[2..], [None, None, Some(2), None]);
        assert_eq!(frames[1].rect_of("row 2"), rect(8, 49, 50, 24));
        assert_eq!(drawn(&frames[2], "row 2").0, Face::ChromeBold);
    }

    #[test]
    fn keys_move_the_selection_and_keep_it_in_view_and_enter_activates_it() {
        let mut selected = 0;
        let mut seen = Vec::new();
        let mut activated = Vec::new();
        let steps = vec![
            (0, vec![]),
            (1, vec![]),
            (2, click((50.0, 10.0), 2)),
            (3, press_key(Key::Down)),
            (4, press_key(Key::End)),
            (5, press_key(Key::PageUp)),
            (6, press_key(Key::Up)),
            (7, press_key(Key::Enter)),
            (8, press_key(Key::Home)),
            (9, press_key(Key::PageDown)),
        ];
        frames(WINDOW, steps, |ui| {
            let mut built = Vec::new();
            let signal = list(ui, 20, &mut selected, &mut built);
            seen.push((selected, built[0]));
            activated.extend(signal.activated);
        });
        let drawn: Vec<(usize, usize)> = seen[3..].iter().step_by(2).copied().collect();
        assert_eq!(
            drawn,
            [
                (0, 0),
                (1, 0),
                (19, 16),
                (15, 15),
                (14, 14),
                (14, 14),
                (0, 0),
                (4, 1),
            ]
        );
        assert_eq!(activated, [14]);
    }

    #[test]
    fn the_wheel_scrolls_a_list() {
        let mut firsts = Vec::new();
        let mut selected = 0;
        let wheel = Event::Scroll {
            at: (50.0, 50.0),
            rows: 1.0,
            columns: 0.0,
        };
        frames(
            WINDOW,
            vec![(0, vec![]), (1, vec![]), (2, vec![wheel])],
            |ui| {
                let mut built = Vec::new();
                list(ui, 20, &mut selected, &mut built);
                firsts.push(built[0]);
            },
        );
        assert_eq!(firsts.last(), Some(&3));
    }

    /// Where the thumb of the list `list` builds was in the last frame.
    fn thumb(ui: &Ui) -> Option<Rect> {
        let list = ui.id("list");
        let bar = Id(hash(list.0, "##bar").max(1));
        ui.rect(Id(hash(bar.0, "##thumb").max(1)))
    }

    #[test]
    fn a_scroll_bar_shows_only_when_the_rows_do_not_fit_and_its_thumb_is_at_least_a_cell() {
        let mut thumbs = Vec::new();
        let mut selected = 0;
        let mut count = 3;
        frames(WINDOW, vec![(0, vec![]); 4], |ui| {
            thumbs.push(thumb(ui));
            list(ui, count, &mut selected, &mut Vec::new());
            count = 100;
        });
        assert_eq!(thumbs[1], None);
        assert_eq!(thumbs[3], Some(rect(289, 1, 10, 20)));
    }

    #[test]
    fn the_thumb_is_as_long_as_the_share_of_rows_in_view() {
        let mut thumbs = Vec::new();
        let mut selected = 0;
        frames(WINDOW, vec![(0, vec![]); 3], |ui| {
            thumbs.push(thumb(ui));
            list(ui, 8, &mut selected, &mut Vec::new());
        });
        assert_eq!(thumbs[2], Some(rect(289, 1, 10, 48)));
    }

    #[test]
    fn dragging_the_thumb_scrolls_the_rows_with_it() {
        let mut firsts = Vec::new();
        let mut thumbs = Vec::new();
        let mut selected = 0;
        let steps = vec![
            (0, vec![]),
            (1, vec![]),
            (2, vec![press((294.0, 10.0), 2)]),
            (3, vec![move_to((294.0, 59.0))]),
            (4, vec![]),
        ];
        frames(WINDOW, steps, |ui| {
            thumbs.push(thumb(ui));
            let mut built = Vec::new();
            list(ui, 100, &mut selected, &mut built);
            firsts.push(built[0]);
        });
        assert_eq!(firsts.last(), Some(&62));
        assert_eq!(thumbs.last().unwrap().map(|rect| rect.y), Some(50));
    }

    #[test]
    fn widgets_inside_disabled_take_no_input_and_show_the_disabled_look() {
        let muted = Palette::default().muted;
        let mut clicks = 0;
        let mut on = false;
        let steps = vec![
            (0, vec![]),
            (1, click((10.0, 10.0), 1)),
            (2, press_key(Key::Tab)),
            (3, press_key(Key::Enter)),
            (4, click((10.0, 34.0), 4)),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.disabled(true, |ui| {
                if ui.button("Save").clicked {
                    clicks += 1;
                }
                ui.toggle("Wrap", &mut on);
            });
            ui.disabled(false, |ui| ui.label("live"));
        });
        assert_eq!(clicks, 0);
        assert!(!on);
        assert_eq!(drawn(&frames[0], "Save").1, muted);
        assert_eq!(drawn(&frames[0], "Wrap").1, muted);
        assert_ne!(drawn(&frames[0], "live").1, muted);
        assert_eq!(frames[1].signal_of("Save").id, Id::NONE);
    }

    /// Where each image was drawn, from what part of it, in what order
    /// with the clips around it.
    fn images(frame: &test::Frame) -> Vec<(ImageId, Rect, Rect, Filter)> {
        (frame.scene.shapes.iter())
            .filter_map(|shape| match *shape {
                Shape::Image {
                    image,
                    source,
                    rect,
                    filter,
                } => Some((image, source, rect, filter)),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn an_image_is_a_box_of_its_own_size_in_pixels_that_draws_the_whole_image_unscaled() {
        let mut id = None;
        let frame = frame(WINDOW, |ui| {
            ui.column(|ui| {
                ui.label("above");
                let image = ui.load_image(33, 7, &[255; 33 * 7 * 4]);
                id = Some(image.id());
                ui.image(&image);
            });
        });
        assert_eq!(
            images(&frame),
            [(
                id.unwrap(),
                rect(0, 0, 33, 7),
                rect(0, 24, 33, 7),
                Filter::Nearest
            )]
        );
    }

    #[test]
    fn an_image_in_a_scroll_box_is_drawn_inside_the_scroll_box_clip() {
        let scroll = Spec {
            id: Id(7),
            height: Length::Px(50),
            width: Length::Px(100),
            ..Spec::default()
        };
        let frame = frame(WINDOW, |ui| {
            let image = ui.load_image(20, 30, &[0; 20 * 30 * 4]);
            ui.scroll(scroll, |ui| {
                ui.image(&image);
                ui.keyed(1, |ui| {
                    ui.image(&image);
                });
            });
        });
        let shapes = &frame.scene.shapes;
        let scroll_rect = rect(0, 0, 100, 50);
        let clip = (shapes.iter())
            .position(|shape| matches!(shape, Shape::Clip { rect } if *rect == scroll_rect))
            .unwrap();
        let drawn: Vec<usize> = (shapes.iter().enumerate())
            .filter(|(_, shape)| matches!(shape, Shape::Image { .. }))
            .map(|(i, _)| i)
            .collect();
        let unclip = (shapes.iter().enumerate().skip(drawn[1]))
            .find(|(_, shape)| matches!(shape, Shape::Unclip))
            .unwrap()
            .0;
        assert!(clip < drawn[0] && drawn[1] < unclip);
        assert_eq!(images(&frame)[1].2, rect(0, 30, 20, 30));
    }

    #[test]
    fn an_image_takes_the_pointer_and_reports_where_it_is() {
        let mut image = None;
        let mut at = None;
        frames(
            WINDOW,
            vec![(0, Vec::new()), (10, vec![move_to((5.0, 30.0))])],
            |ui| {
                let image = image.get_or_insert_with(|| ui.load_image(10, 10, &[0; 400]));
                ui.column(|ui| {
                    ui.label("above");
                    at = ui.image(image).at;
                });
            },
        );
        assert_eq!(at, Some((5.0, 6.0)));
    }
}
