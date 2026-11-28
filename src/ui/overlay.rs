use std::hash::Hash;

use super::widgets::click_or_key;
use super::{Align, Flow, Id, Layer, Length, Look, Signal, Spec, Style, Ui, hash};
use crate::grid::{Point, Rect, Size};
use crate::input::{Event, Key, KeyEvent};
use crate::scene::Face;
use crate::text::columns;
use crate::theme::{Palette, Rgba, SHADOW, mix};

/// How long a dialog's choices take no input after it opens.
const ARMED_MS: u64 = 500;

/// How long the pointer rests on a box before its tooltip shows.
const REST_MS: u64 = 500;

/// The fewest columns of text a menu's rows have room for.
const MENU_COLUMNS: i32 = 16;

/// The columns of text a dialog's rows have room for.
const DIALOG_COLUMNS: i32 = 40;

/// The columns an entry's icon takes, with the space after it.
const ICON_COLUMNS: u16 = 3;

/// The fill over the window behind a dialog and the command palette.
pub(super) const SCRIM: Rgba = [0.0, 0.0, 0.0, 0.35];

const CHEVRON_ICON: char = '\u{f0140}';

/// An entry of a menu.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct MenuEntry<'a> {
    pub label: &'a str,
    pub icon: Option<char>,

    /// A key chord shown at the row's right.
    pub chord: Option<&'a str>,
    pub destructive: bool,

    /// A second click is needed, and the row shows this text while it waits.
    pub confirm: Option<&'a str>,
    pub available: bool,
}

impl<'a> MenuEntry<'a> {
    /// An available entry showing `label`, with no icon, chord or confirm text.
    pub fn new(label: &'a str) -> MenuEntry<'a> {
        MenuEntry {
            label,
            icon: None,
            chord: None,
            destructive: false,
            confirm: None,
            available: true,
        }
    }
}

/// What a menu did in one frame.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct MenuSignal {
    /// The entry that ran.
    pub ran: Option<usize>,

    /// The highlighted entry, which the arrow keys and the pointer move,
    /// while the menu stays open.
    pub selected: Option<usize>,
}

/// How a dialog was answered.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Answer {
    /// The index of the choice that was made.
    Choice(usize),
    Dismissed,
}

/// A choice of a dialog.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Choice<'a> {
    pub label: &'a str,

    /// The key that makes the choice, shown in a key cap.
    pub key: char,
    pub destructive: bool,
}

/// The open menu.
pub(super) struct Menu {
    id: Id,
    at: Point,

    /// The box that opened the menu, where a press does not close it.
    anchor: Option<Rect>,
    selected: usize,

    /// The entry a first click turned into its confirm text.
    armed: Option<usize>,

    /// The focus before the menu opened, given back when it closes.
    return_focus: Id,

    /// The build that last opened or built the menu.
    pub built: u64,
}

/// A dialog's state while it is asked.
#[derive(Clone, Copy, Default)]
struct Asking {
    opened: Option<u64>,
    selected: usize,

    /// The focus before the dialog opened, given back when it is answered.
    return_focus: Id,
}

/// How long the pointer has rested on a box with a tooltip.
#[derive(Clone, Copy)]
struct Rest {
    since: u64,
    shown: bool,
}

/// A row of a menu or a dialog.
pub(super) struct Row<'a> {
    pub icon: Option<char>,
    pub label: &'a str,

    /// The text of a key cap at the row's right.
    pub cap: Option<&'a str>,
    pub destructive: bool,
    pub available: bool,
    pub selected: bool,
}

/// The fill, text colour and icon colour of `row`.
fn row_colors(palette: &Palette, row: &Row) -> (Option<Rgba>, Rgba, Rgba) {
    if !row.available {
        let fill = row.destructive.then_some(palette.dark_red);
        return (fill, palette.muted, palette.muted);
    }
    match (row.selected, row.destructive) {
        (true, true) => (Some(palette.mid_red), palette.light_red, palette.light_red),
        (false, true) => (Some(palette.dark_red), palette.light_red, palette.light_red),
        (true, false) => (Some(palette.selection), palette.foreground, palette.accent),
        (false, false) => (None, palette.foreground, palette.light_foreground),
    }
}

/// `size` at `at`, moved left and up as far as it takes to fit in `window`.
pub(super) fn inside(at: Point, size: Size, window: Size) -> Rect {
    Rect {
        x: at.x.min(window.width - size.width).max(0),
        y: at.y.min(window.height - size.height).max(0),
        width: size.width,
        height: size.height,
    }
}

/// Moves `selected` among `count` rows by Up and Down, stopping at the ends.
/// Returns whether `key` was one of them.
pub(super) fn move_selection(key: &KeyEvent, selected: &mut usize, count: usize) -> bool {
    match key.key {
        Key::Up => *selected = selected.saturating_sub(1),
        Key::Down => *selected = (*selected + 1).min(count.saturating_sub(1)),
        _ => return false,
    }
    true
}

/// A box of a row's `text`, `rise` pixels below the row's key cap.
pub(super) fn row_text(text: &str, face: Face, width: Length, rise: i32, color: Rgba) -> Spec<'_> {
    Spec {
        text,
        width,
        height: Length::Text,
        pad: [0, rise, 0, 0],
        face,
        look: Look {
            text: Some(color),
            ..Look::default()
        },
        ..Spec::default()
    }
}

pub(super) fn pointer_moved(events: &[Event]) -> bool {
    (events.iter()).any(|event| matches!(event, Event::PointerMoved { .. }))
}

/// Runs the entry at `index`, or turns it into its confirm text when it
/// has one and is not turned already.
fn arm_or_run(menu: &mut Menu, entries: &[MenuEntry], index: usize) -> Option<usize> {
    if entries[index].confirm.is_some() && menu.armed != Some(index) {
        menu.armed = Some(index);
        return None;
    }
    Some(index)
}

impl Ui {
    /// Opens the menu with this id at a pixel position, closing any other.
    pub fn open_menu(&mut self, id: Id, at: Point) {
        self.open_menu_from(id, at, None, 0);
    }

    fn open_menu_from(&mut self, id: Id, at: Point, anchor: Option<Rect>, selected: usize) {
        if id == Id::NONE {
            return;
        }
        let return_focus = match &self.menu {
            Some(menu) if menu.id == self.route.focus => menu.return_focus,
            _ => self.route.focus,
        };
        self.menu = Some(Menu {
            id,
            at,
            anchor,
            selected,
            armed: None,
            return_focus,
            built: self.builds,
        });
    }

    fn close_menu(&mut self) {
        if let Some(menu) = self.menu.take() {
            self.route.focus = menu.return_focus;
        }
    }

    fn menu_is_open(&self, id: Id) -> bool {
        self.menu.as_ref().is_some_and(|menu| menu.id == id)
    }

    /// Builds the menu if it is the open one. The menu closes when a frame
    /// does not build it, on Escape, on a press outside it, and when an
    /// entry runs.
    pub fn menu(&mut self, id: Id, entries: &[MenuEntry]) -> MenuSignal {
        let ran = self.build_menu(id, entries);
        let selected = (self.menu.as_ref())
            .filter(|menu| menu.id == id)
            .map(|menu| menu.selected);
        MenuSignal { ran, selected }
    }

    /// Builds the menu if it is the open one, and returns the entry that ran.
    fn build_menu(&mut self, id: Id, entries: &[MenuEntry]) -> Option<usize> {
        let mut menu = self.menu.take_if(|menu| menu.id == id)?;
        let style = Style::small(&self.palette);
        let rect = inside(menu.at, self.menu_size(&style, entries), self.window);
        let outside = |at: &(f64, f64)| {
            let inside = |rect: Rect| rect.contains(at.0, at.1);
            !self.rect(id).is_none_or(inside) && !menu.anchor.is_some_and(inside)
        };
        let pressed_outside = (self.events.iter()).any(|event| match event {
            Event::PointerButton {
                pressed: true, at, ..
            } => outside(at),
            _ => false,
        });
        if entries.is_empty() || pressed_outside {
            self.route.focus = menu.return_focus;
            return None;
        }
        menu.built = self.builds;
        menu.selected = menu.selected.min(entries.len() - 1);
        self.route.focus = id;
        let rows_id = Id(hash(id.0, "##rows").max(1));
        let mut run = None;
        let mut moved = false;
        for key in self.take_keys(id) {
            moved |= move_selection(&key, &mut menu.selected, entries.len());
            match key.key {
                Key::Enter if entries[menu.selected].available => {
                    let selected = menu.selected;
                    run = arm_or_run(&mut menu, entries, selected);
                }
                Key::Escape => {
                    self.route.focus = menu.return_focus;
                    return None;
                }
                _ => {}
            }
            if run.is_some() {
                self.route.focus = menu.return_focus;
                return run;
            }
        }
        if moved {
            self.scroll_to(rows_id, menu.selected);
        }
        let hovering = pointer_moved(&self.events);
        let row_height = style.px(self, style.row);
        self.layer(Layer::Popup, |ui| {
            ui.panel(id, &style, rect, |ui| {
                let spec = Spec {
                    id: rows_id,
                    width: Length::Fill(1),
                    height: Length::Fill(1),
                    ..Spec::default()
                };
                ui.rows(spec, entries.len(), row_height, |ui, index| {
                    let entry = &entries[index];
                    let armed = menu.armed == Some(index);
                    let row = Row {
                        icon: entry.icon,
                        label: entry.confirm.filter(|_| armed).unwrap_or(entry.label),
                        cap: entry.chord,
                        destructive: entry.destructive || armed,
                        available: entry.available,
                        selected: index == menu.selected,
                    };
                    let id = ui.id("entry");
                    let signal = ui.overlay_row(&style, id, &row);
                    if !entry.available {
                        return;
                    }
                    if signal.hovered && hovering {
                        menu.selected = index;
                    }
                    if signal.clicked {
                        menu.selected = index;
                        run = run.or(arm_or_run(&mut menu, entries, index));
                    }
                });
            });
        });
        if run.is_some() {
            self.route.focus = menu.return_focus;
        } else {
            self.menu = Some(menu);
        }
        run
    }

    /// The size of a menu of `entries`, no larger than the window.
    fn menu_size(&self, style: &Style, entries: &[MenuEntry]) -> Size {
        let cell = self.metrics.cell(style.face);
        let longest = (entries.iter())
            .flat_map(|entry| [Some(entry.label), entry.confirm])
            .flatten()
            .map(columns)
            .max()
            .unwrap_or(0) as i32;
        let icon = if entries.iter().any(|entry| entry.icon.is_some()) {
            ICON_COLUMNS as i32 * cell.width
        } else {
            0
        };
        let chord = (entries.iter())
            .filter_map(|entry| entry.chord)
            .map(|chord| self.cap_width(style, chord) + 2 * cell.width)
            .max()
            .unwrap_or(0);
        let padding = style.px(self, style.padding);
        let side = padding + style.px(self, style.inset);
        let width = longest.max(MENU_COLUMNS) * cell.width + icon + chord + 2 * side;
        let height = 2 * padding + entries.len() as i32 * style.px(self, style.row);
        Size {
            width: width.min(self.window.width),
            height: height.min(self.window.height),
        }
    }

    /// A button that opens a menu below itself.
    pub fn menu_button(&mut self, label: &str, entries: &[MenuEntry]) -> MenuSignal {
        let signal = self.button(label);
        let menu = Id(hash(signal.id.0, "##menu").max(1));
        if signal.id != Id::NONE && signal.clicked {
            self.toggle_menu_below(menu, signal.rect, 0);
        }
        self.menu(menu, entries)
    }

    /// A button that shows the selected option and opens a menu of them.
    pub fn dropdown(&mut self, id: Id, options: &[&str], selected: &mut usize) -> Signal {
        let id = if self.disabled { Id::NONE } else { id };
        let style = self.style;
        let cell = self.metrics.cell(style.face);
        let room = (style.px(self, style.row) - cell.height).max(0);
        let side = style.px(self, style.padding);
        let look = if self.disabled {
            style.disabled
        } else {
            style.plain
        };
        let text = Look {
            text: look.text,
            ..Look::default()
        };
        let longest = options.iter().map(|option| columns(option)).max();
        let spec = self.clickable(Spec {
            id,
            flow: Flow::Row,
            pad: [side, room / 2, side, room - room / 2],
            radius: style.px(self, style.row_radius),
            look,
            ..Spec::default()
        });
        let mut chevron = [0; 4];
        let shown = Spec {
            text: options.get(*selected).copied().unwrap_or(""),
            width: Length::Cells(longest.unwrap_or(0) as u16),
            height: Length::Text,
            face: style.face,
            look: text,
            ..Spec::default()
        };
        let icon = Spec {
            text: CHEVRON_ICON.encode_utf8(&mut chevron),
            width: Length::Cells(2),
            height: Length::Text,
            face: Face::Icon,
            align: Align::End,
            look: text,
            ..Spec::default()
        };
        let signal = click_or_key(self.group(spec, |ui| {
            ui.leaf(shown);
            ui.leaf(icon);
        }));
        let menu = Id(hash(id.0, "##menu").max(1));
        if id != Id::NONE && signal.clicked {
            self.toggle_menu_below(menu, signal.rect, *selected);
        }
        if self.menu_is_open(menu) {
            let entries: Vec<MenuEntry> = options
                .iter()
                .map(|option| MenuEntry::new(option))
                .collect();
            if let Some(index) = self.build_menu(menu, &entries) {
                *selected = index;
            }
        }
        signal
    }

    /// Opens the menu with this id below `rect`, or closes it if it is open.
    fn toggle_menu_below(&mut self, id: Id, rect: Rect, selected: usize) {
        if self.menu_is_open(id) {
            self.close_menu();
            return;
        }
        let at = Point {
            x: rect.x,
            y: rect.bottom(),
        };
        self.open_menu_from(id, at, Some(rect), selected);
    }

    /// A modal question. Returns the answer once there is one. Its choices
    /// take no input for the first half second after it opens.
    pub fn dialog(
        &mut self,
        id: Id,
        question: &str,
        detail: &str,
        choices: &[Choice],
    ) -> Option<Answer> {
        let now_ms = self.now_ms;
        let mut asking = self.state::<Asking>(id);
        if asking.opened.is_none() {
            asking.return_focus = self.route.focus;
        }
        let opened = *asking.opened.get_or_insert(now_ms);
        let armed = now_ms >= opened + ARMED_MS;
        if !armed {
            self.wake_at(opened + ARMED_MS);
        }
        self.route.focus = id;
        let mut answer = None;
        for key in self.take_keys(id) {
            move_selection(&key, &mut asking.selected, choices.len());
            let plain = !key.mods.ctrl && !key.mods.alt && !key.mods.logo;
            answer = match key.key {
                Key::Escape => Some(Answer::Dismissed),
                Key::Enter if armed && asking.selected < choices.len() => {
                    Some(Answer::Choice(asking.selected))
                }
                Key::Char(typed) if armed && plain => (choices.iter())
                    .position(|choice| choice.key.to_ascii_lowercase() == typed)
                    .map(Answer::Choice),
                _ => None,
            };
            if answer.is_some() {
                break;
            }
        }
        if answer.is_none() {
            answer = self.dialog_boxes(id, question, detail, choices, armed, &mut asking);
        }
        if let Some(Answer::Choice(index)) = answer {
            asking.selected = index;
        }
        self.set_state(id, asking);
        if answer.is_some() {
            self.route.focus = asking.return_focus;
        }
        answer
    }

    /// Builds a dialog's scrim and box, and returns the choice clicked.
    fn dialog_boxes(
        &mut self,
        id: Id,
        question: &str,
        detail: &str,
        choices: &[Choice],
        armed: bool,
        asking: &mut Asking,
    ) -> Option<Answer> {
        let style = Style::large(&self.palette);
        let cell = self.metrics.cell(style.face);
        let px = |length| style.px(self, length);
        let (padding, inset, row) = (px(style.padding), px(style.inset), px(style.row));
        let (gap, below) = (px(style.header_gap), px(style.header_below));
        let dim = if detail.is_empty() {
            0
        } else {
            gap + cell.height
        };
        let width = DIALOG_COLUMNS * cell.width + 2 * (padding + inset);
        let height = 2 * padding + cell.height + below + dim + choices.len() as i32 * row;
        let size = Size {
            width: width.min(self.window.width),
            height: height.min(self.window.height),
        };
        let rect = Rect {
            x: (self.window.width - size.width).max(0) / 2,
            y: (self.window.height - size.height).max(0) / 2,
            width: size.width,
            height: size.height,
        };
        let (foreground, dim_text) = (self.palette.foreground, self.palette.light_foreground);
        let line = |text, face, color, pad| Spec {
            text,
            width: Length::Fill(1),
            height: Length::Text,
            pad,
            face,
            look: Look {
                text: Some(color),
                ..Look::default()
            },
            ..Spec::default()
        };
        let hovering = pointer_moved(&self.events);
        let mut answer = None;
        self.layer(Layer::Modal, |ui| {
            ui.leaf(Spec {
                width: Length::Fill(1),
                height: Length::Fill(1),
                float: Some(Point { x: 0, y: 0 }),
                look: Look {
                    fill: Some(SCRIM),
                    ..Look::default()
                },
                ..Spec::default()
            });
            ui.panel(id, &style, rect, |ui| {
                let scroll = Spec {
                    id: Id(hash(id.0, "##scroll").max(1)),
                    width: Length::Fill(1),
                    height: Length::Fill(1),
                    face: style.face,
                    ..Spec::default()
                };
                ui.scroll(scroll, |ui| {
                    let under = if detail.is_empty() { below } else { 0 };
                    let pad = [inset, 0, inset, under];
                    ui.leaf(line(question, style.bold, foreground, pad));
                    if !detail.is_empty() {
                        let pad = [inset, gap, inset, below];
                        ui.leaf(line(detail, style.face, dim_text, pad));
                    }
                    for (index, choice) in choices.iter().enumerate() {
                        let mut key = [0; 4];
                        let row = Row {
                            icon: None,
                            label: choice.label,
                            cap: Some(choice.key.encode_utf8(&mut key)),
                            destructive: choice.destructive,
                            available: armed,
                            selected: index == asking.selected,
                        };
                        ui.keyed(index, |ui| {
                            let id = ui.id("choice");
                            let signal = ui.overlay_row(&style, id, &row);
                            if armed && signal.hovered && hovering {
                                asking.selected = index;
                            }
                            if armed && signal.clicked {
                                answer = answer.or(Some(Answer::Choice(index)));
                            }
                        });
                    }
                });
            });
        });
        answer
    }

    /// Shows `text` near the box after the pointer rests on it for half a
    /// second, until the pointer moves off it.
    pub fn tooltip(&mut self, signal: Signal, text: &str) {
        let id = signal.id;
        if id == Id::NONE || !signal.hovered {
            return;
        }
        let now_ms = self.now_ms;
        let mut rest = self.kept::<Rest>(id).unwrap_or(Rest {
            since: now_ms,
            shown: false,
        });
        if !rest.shown && pointer_moved(&self.events) {
            rest.since = now_ms;
        }
        if now_ms >= rest.since + REST_MS {
            rest.shown = true;
        } else {
            self.wake_at(rest.since + REST_MS);
        }
        self.set_state(id, rest);
        if !rest.shown {
            return;
        }
        let style = Style::small(&self.palette);
        let cell = self.metrics.cell(style.face);
        let inset = style.px(self, style.inset);
        let row = style.px(self, style.row);
        let size = Size {
            width: (columns(text) as i32 * cell.width + 2 * inset).min(self.window.width),
            height: row,
        };
        let below = signal.rect.bottom();
        let y = if below + size.height <= self.window.height {
            below
        } else {
            signal.rect.y - size.height
        };
        let at = inside(
            Point {
                x: signal.rect.x,
                y,
            },
            size,
            self.window,
        );
        let room = (row - cell.height).max(0);
        let spec = Spec {
            text,
            width: Length::Px(at.width - 2 * inset),
            height: Length::Text,
            pad: [inset, room / 2, inset, room - room / 2],
            face: style.face,
            radius: style.px(self, style.row_radius),
            float: Some(Point { x: at.x, y: at.y }),
            look: Look {
                fill: Some(self.palette.lighter_background),
                border: Some(self.palette.border),
                text: Some(self.palette.foreground),
            },
            ..Spec::default()
        };
        self.layer(Layer::Tooltip, |ui| {
            ui.leaf(spec);
        });
    }

    /// `tooltip` for the part of the box at `part`, in pixels inside the
    /// box. Each `key` is a tooltip of its own, which rests and shows apart.
    pub fn tooltip_part(&mut self, signal: Signal, part: Rect, key: impl Hash, text: &str) {
        let over = signal.at.is_some_and(|(x, y)| part.contains(x, y));
        let id = if signal.id == Id::NONE {
            Id::NONE
        } else {
            Id(hash(signal.id.0, key).max(1))
        };
        let rect = Rect {
            x: signal.rect.x + part.x,
            y: signal.rect.y + part.y,
            ..part
        };
        let hovered = signal.hovered && over;
        self.tooltip(
            Signal {
                id,
                rect,
                hovered,
                ..signal
            },
            text,
        );
    }

    /// A box at `rect` with the style's shadow under it, its fill and
    /// border, and `children` inside its padding. The box takes focus.
    pub(super) fn panel(
        &mut self,
        id: Id,
        style: &Style,
        rect: Rect,
        children: impl FnOnce(&mut Ui),
    ) {
        let fill = self.palette.lighter_background;
        self.panel_filled(id, style, rect, fill, children);
    }

    /// `panel`, filled with `fill`.
    pub(super) fn panel_filled(
        &mut self,
        id: Id,
        style: &Style,
        rect: Rect,
        fill: Rgba,
        children: impl FnOnce(&mut Ui),
    ) {
        let radius = style.px(self, style.radius);
        let shadow = Spec {
            width: Length::Fill(1),
            height: Length::Fill(1),
            float: Some(Point {
                x: 0,
                y: style.px(self, style.shadow),
            }),
            radius,
            look: Look {
                fill: Some(SHADOW),
                ..Look::default()
            },
            ..Spec::default()
        };
        let padding = style.px(self, style.padding);
        let body = Spec {
            width: Length::Fill(1),
            height: Length::Fill(1),
            float: Some(Point { x: 0, y: 0 }),
            pad: [padding; 4],
            radius,
            clip: true,
            look: Look {
                fill: Some(fill),
                border: Some(self.palette.border),
                ..Look::default()
            },
            ..Spec::default()
        };
        let outer = Spec {
            id,
            width: Length::Px(rect.width),
            height: Length::Px(rect.height),
            float: Some(Point {
                x: rect.x,
                y: rect.y,
            }),
            focus: true,
            ..Spec::default()
        };
        self.group(outer, |ui| {
            ui.leaf(shadow);
            ui.group(body, children);
        });
    }

    /// One row of a menu or a dialog, one row of `style` high, with its
    /// fill inside the style's gap. Returns the signal of the filled box.
    pub(super) fn overlay_row(&mut self, style: &Style, id: Id, row: &Row) -> Signal {
        let cell = self.metrics.cell(style.face);
        let px = |length| style.px(self, length);
        let (height, gap, rise) = (px(style.row), px(style.fill_gap), px(style.key_rise));
        let inset = px(style.inset);
        let (fill, text, icon) = row_colors(&self.palette, row);
        let face = if row.selected && row.available {
            style.bold
        } else {
            style.face
        };
        let line = Spec {
            width: Length::Fill(1),
            height: Length::Px(height - 2 * gap),
            pad: [0, gap, 0, gap],
            ..Spec::default()
        };
        let available = row.available && id != Id::NONE;
        let top = ((height - cell.height) / 2 - gap - rise).max(0);
        let entry = Spec {
            id: if available { id } else { Id::NONE },
            flow: Flow::Row,
            width: Length::Fill(1),
            height: Length::Fill(1),
            pad: [inset, top, inset, 0],
            radius: px(style.row_radius),
            look: Look {
                fill,
                ..Look::default()
            },
            click: available,
            ..Spec::default()
        };
        let mut signal = Signal::default();
        self.group(line, |ui| {
            signal = ui.group(entry, |ui| {
                if let Some(glyph) = row.icon {
                    let mut buffer = [0; 4];
                    let glyph = glyph.encode_utf8(&mut buffer);
                    let width = Length::Cells(ICON_COLUMNS);
                    ui.leaf(row_text(glyph, Face::Icon, width, rise, icon));
                }
                ui.leaf(row_text(row.label, face, Length::Fill(1), rise, text));
                if let Some(cap) = row.cap {
                    ui.key_cap(style, cap, row.available);
                }
            });
        });
        signal
    }

    /// The width of a key cap holding `text`.
    fn cap_width(&self, style: &Style, text: &str) -> i32 {
        let cell = self.metrics.cell(style.face);
        columns(text) as i32 * cell.width + 2 * style.px(self, style.key_padding)
    }

    /// `text` in a key cap, with an edge drawn under it, dimmed unless
    /// `available`.
    pub(super) fn key_cap(&mut self, style: &Style, text: &str, available: bool) {
        let palette = &self.palette;
        let (edge, color) = if available {
            (palette.border, palette.light_foreground)
        } else {
            let edge = mix(palette.border, palette.lighter_background, 0.5);
            (edge, palette.muted)
        };
        let fill = palette.dark_background;
        let px = |length| style.px(self, length);
        let (radius, rise, drop) = (px(style.key_radius), px(style.key_rise), px(style.key_drop));
        let padding = px(style.key_padding);
        let outer = Spec {
            pad: [0, 0, 0, drop],
            ..Spec::default()
        };
        let under = Spec {
            width: Length::Fill(1),
            height: Length::Fill(1),
            float: Some(Point { x: 0, y: drop }),
            radius,
            look: Look {
                fill: Some(edge),
                border: Some(edge),
                ..Look::default()
            },
            ..Spec::default()
        };
        let cap = Spec {
            text,
            width: Length::Text,
            height: Length::Text,
            pad: [padding, rise, padding, rise],
            face: style.face,
            radius,
            look: Look {
                fill: Some(fill),
                border: Some(edge),
                text: Some(color),
            },
            ..Spec::default()
        };
        self.group(outer, |ui| {
            ui.leaf(under);
            ui.leaf(cap);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{Frame, chord, click, frames, key, move_to, press};
    use super::super::*;
    use crate::input::{Event, Key};
    use crate::scene::Shape;

    const WINDOW: Size = Size {
        width: 800,
        height: 600,
    };

    const AT: Point = Point { x: 100, y: 100 };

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

    /// The face and colour `shown` was drawn in.
    fn drawn(frame: &Frame, shown: &str) -> (Face, Rgba) {
        (frame.scene.shapes.iter())
            .find_map(|shape| match shape {
                Shape::Text {
                    text, face, color, ..
                } if text == shown => Some((*face, *color)),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no text {shown:?} was drawn"))
    }

    fn center(rect: Rect) -> (f64, f64) {
        (
            (rect.x + rect.width / 2) as f64,
            (rect.y + rect.height / 2) as f64,
        )
    }

    fn entries() -> Vec<MenuEntry<'static>> {
        ["Cut", "Copy", "Paste", "Paste without style", "Select all"]
            .map(MenuEntry::new)
            .to_vec()
    }

    /// Where a click on the entry in row `row` of a menu at `AT` lands:
    /// inside the padding and the inset, in the middle of the row.
    fn row_at(row: i32) -> (f64, f64) {
        (100.0 + 7.0 + 8.0, 100.0 + 7.0 + 24.0 * row as f64 + 10.0)
    }

    /// Runs `steps` in `window` on a menu of `entries` that opens at `at`
    /// in the first frame, and again after each entry runs. Returns the
    /// frames, the entries run, and the menu's rectangle in each build.
    fn run_menu(
        window: Size,
        at: Point,
        entries: &[MenuEntry],
        steps: Vec<(u64, Vec<Event>)>,
    ) -> (Vec<Frame>, Vec<usize>, Vec<Option<Rect>>) {
        let mut runs = Vec::new();
        let mut rects = Vec::new();
        let mut open = true;
        let frames = frames(window, steps, |ui| {
            let id = ui.id("menu");
            rects.push(ui.rect(id));
            if open {
                ui.open_menu(id, at);
                open = false;
            }
            if let Some(index) = ui.menu(id, entries).ran {
                runs.push(index);
                open = true;
            }
        });
        (frames, runs, rects)
    }

    #[test]
    fn a_menu_of_no_entries_builds_nothing() {
        let (frames, runs, _) = run_menu(WINDOW, AT, &[], vec![(0, vec![]); 2]);
        assert!(runs.is_empty());
        assert_eq!(frames[1].scene.shapes.len(), 3);
    }

    #[test]
    fn the_menu_opens_at_the_pointer_and_moves_inside_the_window_near_an_edge() {
        // "Paste without style" is 19 cells, with the padding and the row
        // inset each side, and each row is 24 pixels
        let size = (19 * 10 + 2 * (7 + 7), 2 * 7 + 5 * 24);
        let (_, _, rects) = run_menu(WINDOW, AT, &entries(), vec![(0, vec![]); 2]);
        assert_eq!(rects[1], Some(rect(100, 100, size.0, size.1)));
        let corner = Point { x: 795, y: 590 };
        let (_, _, rects) = run_menu(WINDOW, corner, &entries(), vec![(0, vec![]); 2]);
        assert_eq!(
            rects[1],
            Some(rect(800 - size.0, 600 - size.1, size.0, size.1))
        );
        let tiny = Size {
            width: 40,
            height: 40,
        };
        let at = Point { x: 50, y: 50 };
        let (_, _, rects) = run_menu(tiny, at, &entries(), vec![(0, vec![]); 2]);
        assert_eq!(rects[1], Some(rect(0, 0, 40, 40)));
    }

    #[test]
    fn up_and_down_move_the_selection_and_stop_at_the_ends_and_enter_runs_and_escape_closes() {
        let mut steps = vec![(0, vec![]), (1, press_key(Key::Up))];
        steps.extend((2..7).map(|ms| (ms, press_key(Key::Down))));
        steps.push((7, press_key(Key::Enter)));
        steps.push((8, press_key(Key::Down)));
        steps.push((9, press_key(Key::Enter)));
        steps.push((10, press_key(Key::Escape)));
        let (frames, runs, _) = run_menu(WINDOW, AT, &entries(), steps);
        assert_eq!(drawn(&frames[1], "Cut").0, Face::ChromeBold);
        assert_eq!(drawn(&frames[6], "Select all").0, Face::ChromeBold);
        assert_eq!(drawn(&frames[6], "Cut").0, Face::Chrome);
        assert_eq!(runs, [4, 1]);
        assert!(frames[9].shows("Cut"));
        assert!(!frames[10].shows("Cut"));
    }

    #[test]
    fn an_open_menu_takes_a_plain_key_bound_to_a_command_and_a_ctrl_chord_still_runs() {
        let steps = vec![
            (0, vec![]),
            (1, vec![chord("down")]),
            (2, vec![chord("ctrl+s")]),
            (3, vec![]),
        ];
        let mut runs = Vec::new();
        let mut open = true;
        let frames = frames(WINDOW, steps, |ui| {
            if ui.command("Nudge down", Some("down")) {
                runs.push("Nudge down");
            }
            if ui.command("Save", Some("ctrl+s")) {
                runs.push("Save");
            }
            let id = ui.id("menu");
            if open {
                ui.open_menu(id, AT);
                open = false;
            }
            ui.menu(id, &entries());
        });
        assert_eq!(drawn(&frames[1], "Copy").0, Face::ChromeBold);
        assert_eq!(runs, ["Save"]);
    }

    #[test]
    fn a_plain_key_bound_to_a_command_runs_it_once_the_menu_closes() {
        let steps = vec![
            (0, vec![]),
            (1, vec![chord("escape")]),
            (2, vec![chord("down")]),
            (3, vec![]),
        ];
        let mut runs = 0;
        let mut open = true;
        frames(WINDOW, steps, |ui| {
            if ui.command("Nudge down", Some("down")) {
                runs += 1;
            }
            let id = ui.id("menu");
            if open {
                ui.open_menu(id, AT);
                open = false;
            }
            ui.menu(id, &entries());
        });
        assert_eq!(runs, 1);
    }

    #[test]
    fn the_menu_reports_the_entry_the_pointer_or_the_arrows_select_until_one_runs() {
        let steps = vec![
            (0, vec![]),
            (1, vec![move_to(row_at(2))]),
            (2, press_key(Key::Down)),
            (3, press_key(Key::Enter)),
        ];
        let mut signals = Vec::new();
        let mut open = true;
        frames(WINDOW, steps, |ui| {
            let id = ui.id("menu");
            if open {
                ui.open_menu(id, AT);
                open = false;
            }
            signals.push(ui.menu(id, &entries()));
        });
        let selected = |selected| MenuSignal {
            ran: None,
            selected: Some(selected),
        };
        let ran = MenuSignal {
            ran: Some(3),
            selected: None,
        };
        assert_eq!(signals[0], selected(0));
        assert_eq!(signals[1], selected(2));
        assert_eq!(signals[3], selected(3));
        assert_eq!(signals[5], ran);
    }

    #[test]
    fn hovering_selects_an_entry_and_a_click_runs_it_and_a_click_inside_keeps_it_open() {
        let steps = vec![
            (0, vec![]),
            (10, vec![move_to(row_at(1))]),
            (20, click((102.0, 102.0), 20)),
            (30, click(row_at(1), 30)),
        ];
        let (frames, runs, _) = run_menu(WINDOW, AT, &entries(), steps);
        assert_eq!(drawn(&frames[1], "Copy").0, Face::ChromeBold);
        assert_eq!(drawn(&frames[1], "Cut").0, Face::Chrome);
        assert!(frames[2].shows("Cut"));
        assert_eq!(runs, [1]);
    }

    #[test]
    fn a_press_outside_the_menu_closes_it_and_runs_nothing() {
        let steps = vec![(0, vec![]), (10, vec![press((99.0, 102.0), 10)])];
        let (frames, runs, _) = run_menu(WINDOW, AT, &entries(), steps);
        assert!(frames[0].shows("Cut"));
        assert!(!frames[1].shows("Cut"));
        assert!(runs.is_empty());
    }

    #[test]
    fn an_entry_with_a_confirm_text_turns_into_it_on_a_first_click_and_runs_on_a_second() {
        let mut entries = entries();
        entries[1].confirm = Some("Copy everything");
        let steps = vec![
            (0, vec![]),
            (10, click(row_at(1), 10)),
            (600, click(row_at(1), 600)),
        ];
        let (frames, runs, _) = run_menu(WINDOW, AT, &entries, steps);
        let palette = Palette::default();
        assert_eq!(
            drawn(&frames[1], "Copy everything"),
            (Face::ChromeBold, palette.light_red)
        );
        assert!(frames[1].shows("Cut"));
        assert!(!frames[1].shows("Copy"));
        assert_eq!(runs, [1]);
    }

    #[test]
    fn enter_on_an_entry_with_a_confirm_text_arms_it_first_and_runs_it_second() {
        let mut entries = entries();
        entries[0].confirm = Some("Cut everything");
        let steps = vec![
            (0, vec![]),
            (1, press_key(Key::Enter)),
            (2, press_key(Key::Enter)),
        ];
        let (frames, runs, _) = run_menu(WINDOW, AT, &entries, steps);
        assert!(frames[1].shows("Cut everything"));
        assert_eq!(runs, [0]);
    }

    #[test]
    fn the_menu_is_wide_enough_for_a_confirm_text_longer_than_every_label() {
        let mut entries = entries();
        entries[0].confirm = Some("Cut every one of the lines");
        let (_, _, rects) = run_menu(WINDOW, AT, &entries, vec![(0, vec![]); 2]);
        assert_eq!(rects[1].unwrap().width, 26 * 10 + 2 * (7 + 7));
    }

    #[test]
    fn an_unavailable_entry_is_greyed_and_neither_a_click_nor_enter_runs_it() {
        let mut entries = entries();
        entries[1].available = false;
        let steps = vec![
            (0, vec![]),
            (10, click(row_at(1), 10)),
            (20, press_key(Key::Down)),
            (30, press_key(Key::Enter)),
        ];
        let (frames, runs, _) = run_menu(WINDOW, AT, &entries, steps);
        assert!(runs.is_empty());
        assert!(frames[3].shows("Copy"));
        assert_eq!(drawn(&frames[0], "Copy").1, Palette::default().muted);
    }

    #[test]
    fn an_entry_shows_its_icon_before_its_label_and_its_chord_in_a_key_cap_at_its_right() {
        let mut entries = entries();
        entries[0].icon = Some('\u{f0190}');
        entries[0].chord = Some("ctrl+x");
        let (frames, _, rects) = run_menu(WINDOW, AT, &entries, vec![(0, vec![]); 2]);

        // the cap is its six columns and its padding, two cells clear of
        // the label, and the icon takes three columns
        let width = 19 * 10 + 30 + (60 + 2 * 4 + 20) + 2 * (7 + 7);
        assert_eq!(rects[1].unwrap().width, width);
        assert_eq!(drawn(&frames[1], "\u{f0190}").0, Face::Icon);
        assert_eq!(frames[1].rect_of("Cut").x, 100 + 7 + 7 + 30);
        assert_eq!(frames[1].rect_of("ctrl+x").right(), 100 + width - 7 - 7);
    }

    #[test]
    fn a_menu_closes_when_a_frame_does_not_build_it() {
        let mut step = 0;
        let frames = frames(WINDOW, vec![(0, vec![]); 3], |ui| {
            let id = ui.id("menu");
            if step == 0 {
                ui.open_menu(id, AT);
            }
            if step != 1 {
                ui.menu(id, &entries());
            }
            step += 1;
        });
        assert!(frames[0].shows("Cut"));
        assert!(!frames[2].shows("Cut"));
    }

    #[test]
    fn opening_a_menu_closes_the_one_that_was_open() {
        let mut step = 0;
        let frames = frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            let (first, second) = (ui.id("first"), ui.id("second"));
            if step == 0 {
                ui.open_menu(first, AT);
            } else {
                ui.open_menu(second, AT);
            }
            ui.menu(first, &[MenuEntry::new("one")]);
            ui.menu(second, &[MenuEntry::new("two")]);
            step += 1;
        });
        assert!(frames[0].shows("one"));
        assert!(!frames[1].shows("one"));
        assert!(frames[1].shows("two"));
    }

    #[test]
    fn a_menu_taller_than_the_window_is_cut_off_and_scrolls() {
        let labels: Vec<String> = (0..50).map(|index| format!("entry {index}")).collect();
        let entries: Vec<MenuEntry> = labels.iter().map(|label| MenuEntry::new(label)).collect();
        let window = Size {
            width: 400,
            height: 300,
        };
        let wheel = Event::Scroll {
            at: (150.0, 150.0),
            rows: 1.0,
            columns: 0.0,
        };
        let steps = vec![(0, vec![]), (1, vec![]), (2, vec![wheel])];
        let (frames, _, rects) = run_menu(window, AT, &entries, steps);
        assert_eq!(rects[1].map(|rect| (rect.y, rect.height)), Some((0, 300)));
        assert!(frames[1].shows("entry 0"));
        assert!(!frames[1].shows("entry 20"));
        assert!(!frames[2].shows("entry 0"));
        assert!(frames[2].shows("entry 3"));
    }

    #[test]
    fn a_menu_button_opens_its_menu_below_itself_and_a_second_click_closes_it() {
        let mut runs = Vec::new();
        let steps = vec![
            (0, vec![]),
            (10, click((10.0, 10.0), 10)),
            (1000, click((10.0, 10.0), 1000)),
            (2000, click((10.0, 10.0), 2000)),
            (3000, click((20.0, 24.0 + 7.0 + 24.0 + 10.0), 3000)),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            runs.extend(ui.menu_button("File", &entries()).ran);
        });
        assert!(!frames[0].shows("Cut"));
        assert_eq!(frames[1].rect_of("Cut").y, 24 + 7 + 1);
        assert!(!frames[2].shows("Cut"));
        assert!(frames[3].shows("Cut"));
        assert!(!frames[4].shows("Cut"));
        assert_eq!(runs, [1]);
    }

    #[test]
    fn a_dropdown_shows_the_selected_option_and_a_pick_from_its_menu_sets_it() {
        let mut selected = 0;

        // the menu opens below the dropdown, at a y of 24, and its third
        // row is two rows down inside its padding
        let blue = (15.0, 24.0 + 7.0 + 2.0 * 24.0 + 10.0);
        let steps = vec![
            (0, vec![]),
            (10, click((10.0, 10.0), 10)),
            (1000, click(blue, 1000)),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            let id = ui.id("colour");
            ui.dropdown(id, &["red", "green", "blue"], &mut selected);
        });
        assert_eq!(frames[0].rect_of("red"), rect(7, 2, 50, 20));
        assert_eq!(frames[1].rects_of("red").len(), 2);
        assert_eq!(drawn(&frames[1], "green").0, Face::Chrome);
        assert_eq!(frames[1].rect_of("blue").y, 24 + 7 + 2 * 24 + 1);
        assert_eq!(selected, 2);
        assert!(frames[2].shows("blue"));
        assert!(!frames[2].shows("red"));
    }

    const CHOICES: [Choice; 3] = [
        Choice {
            label: "Save",
            key: 's',
            destructive: false,
        },
        Choice {
            label: "Discard",
            key: 'd',
            destructive: true,
        },
        Choice {
            label: "Cancel",
            key: 'c',
            destructive: false,
        },
    ];

    /// Runs `steps` in `window` on a dialog asked in every frame. Returns
    /// the frames, the answers, and the dialog's rectangle in each build.
    fn ask(
        window: Size,
        detail: &str,
        steps: Vec<(u64, Vec<Event>)>,
    ) -> (Vec<Frame>, Vec<Answer>, Vec<Option<Rect>>) {
        let mut answers = Vec::new();
        let mut rects = Vec::new();
        let frames = frames(window, steps, |ui| {
            let id = ui.id("dialog");
            rects.push(ui.rect(id));
            answers.extend(ui.dialog(id, "Save the changes?", detail, &CHOICES));
        });
        (frames, answers, rects)
    }

    #[test]
    fn the_dialog_is_centred_in_the_window_and_a_click_on_a_choice_answers() {
        let (frames, _, rects) = ask(WINDOW, "to notes.txt", vec![(0, vec![]); 2]);

        // the question, the detail and three rows of 40 pixels inside
        // the padding, 40 columns of 12 pixels wide
        let size = (40 * 12 + 2 * (16 + 10), 2 * 16 + 25 + 5 + 25 + 10 + 3 * 40);
        let at = ((800 - size.0) / 2, (600 - size.1) / 2);
        assert_eq!(rects[1], Some(rect(at.0, at.1, size.0, size.1)));
        assert_eq!(frames[1].rect_of("Save the changes?").y, at.1 + 16);
        for (index, choice) in CHOICES.iter().enumerate() {
            let at = center(frames[1].rect_of(choice.label));
            let steps = vec![(0, vec![]), (600, vec![]), (700, click(at, 700))];
            let (_, answers, _) = ask(WINDOW, "", steps);
            assert_eq!(answers, [Answer::Choice(index)]);
        }
        let corner = ((at.0 + 2) as f64, (at.1 + 2) as f64);
        let steps = vec![(0, vec![]), (600, vec![]), (700, click(corner, 700))];
        assert!(ask(WINDOW, "", steps).1.is_empty());
    }

    #[test]
    fn a_long_detail_loses_its_end() {
        let detail = "of the open notes, which were written over many days";
        let (frames, _, _) = ask(WINDOW, detail, vec![(0, vec![])]);
        let cut: String = detail.chars().take(39).chain(['…']).collect();
        assert_eq!(
            drawn(&frames[0], &cut).1,
            Palette::default().light_foreground
        );
    }

    #[test]
    fn the_dialog_is_no_wider_or_taller_than_the_window() {
        let small = Size {
            width: 120,
            height: 150,
        };
        let (_, _, rects) = ask(small, "to notes.txt", vec![(0, vec![]); 2]);
        assert_eq!(rects[1], Some(rect(0, 0, 120, 150)));
    }

    #[test]
    fn arrows_move_the_selection_and_enter_gives_the_selected_choice() {
        let steps = vec![
            (0, vec![]),
            (600, press_key(Key::Enter)),
            (601, press_key(Key::Down)),
            (602, press_key(Key::Enter)),
            (603, press_key(Key::Down)),
            (604, press_key(Key::Down)),
            (605, press_key(Key::Enter)),
            (606, press_key(Key::Up)),
            (607, press_key(Key::Up)),
            (608, press_key(Key::Up)),
        ];
        let (frames, answers, _) = ask(WINDOW, "", steps);
        let choices = [0, 1, 2].map(Answer::Choice);
        assert_eq!(answers, choices);
        assert_eq!(drawn(&frames[9], "Save").0, Face::MenuBold);
    }

    #[test]
    fn a_dialog_takes_a_plain_key_bound_to_a_command() {
        let steps = vec![(0, vec![]), (600, vec![chord("down")]), (601, vec![])];
        let mut runs = 0;
        let mut answers = Vec::new();
        let frames = frames(WINDOW, steps, |ui| {
            if ui.command("Nudge down", Some("down")) {
                runs += 1;
            }
            let id = ui.id("dialog");
            answers.extend(ui.dialog(id, "Save the changes?", "", &CHOICES));
        });
        assert_eq!(runs, 0);
        assert_eq!(drawn(&frames[1], "Discard").0, Face::MenuBold);
        assert!(answers.is_empty());
    }

    #[test]
    fn the_key_caps_and_escape_answer_and_other_keys_do_not() {
        let steps = vec![
            (0, vec![]),
            (600, press_key(Key::Char('c'))),
            (601, press_key(Key::Char('s'))),
            (602, press_key(Key::Char('x'))),
            (603, press_key(Key::Escape)),
        ];
        let (frames, answers, _) = ask(WINDOW, "", steps);
        let expected = [Answer::Choice(2), Answer::Choice(0), Answer::Dismissed];
        assert_eq!(answers, expected);
        assert!(frames[0].shows("d"));
    }

    #[test]
    fn a_dialog_greys_its_choices_and_ignores_the_keys_and_pointer_for_half_a_second() {
        let (frames, _, _) = ask(WINDOW, "", vec![(0, vec![]); 2]);
        let save = center(frames[1].rect_of("Save"));
        let discard = center(frames[1].rect_of("Discard"));
        let steps = vec![
            (0, vec![]),
            (100, press_key(Key::Char('s'))),
            (200, click(save, 200)),
            (300, vec![move_to(discard)]),
            (499, press_key(Key::Enter)),
            (500, vec![]),
        ];
        let (frames, answers, _) = ask(WINDOW, "", steps);
        assert!(answers.is_empty());
        assert_eq!(frames[0].requests.wake_at, Some(500));
        assert_eq!(drawn(&frames[0], "Save").1, Palette::default().muted);
        assert_eq!(drawn(&frames[3], "Discard").0, Face::Menu);
        assert_eq!(drawn(&frames[5], "Save").1, Palette::default().foreground);
        let escape = vec![(0, vec![]), (100, press_key(Key::Escape))];
        assert_eq!(ask(WINDOW, "", escape).1, [Answer::Dismissed]);
    }

    #[test]
    fn hovering_an_armed_choice_selects_it() {
        let (frames, _, _) = ask(WINDOW, "", vec![(0, vec![]); 2]);
        let cancel = center(frames[1].rect_of("Cancel"));
        let steps = vec![(0, vec![]), (600, vec![]), (700, vec![move_to(cancel)])];
        let (frames, _, _) = ask(WINDOW, "", steps);
        assert_eq!(drawn(&frames[2], "Cancel").0, Face::MenuBold);
        assert_eq!(drawn(&frames[2], "Save").0, Face::Menu);
    }

    #[test]
    fn a_dialog_sits_over_a_scrim_that_keeps_clicks_from_the_window() {
        let mut clicked = false;
        let steps = vec![(0, vec![]), (600, click((10.0, 10.0), 600))];
        let frames = frames(WINDOW, steps, |ui| {
            clicked |= ui.button("Behind").clicked;
            let id = ui.id("dialog");
            ui.dialog(id, "Quit?", "", &CHOICES);
        });
        assert!(!clicked);
        assert!(frames[0].scene.shapes.iter().any(|shape| matches!(
            shape,
            Shape::Rect { rect: at, color } if *at == rect(0, 0, 800, 600) && *color == super::SCRIM
        )));
    }

    #[test]
    fn a_tooltip_shows_after_half_a_second_of_rest_and_goes_when_the_pointer_moves_off() {
        let steps = vec![
            (0, vec![]),
            (10, vec![move_to((10.0, 10.0))]),
            (300, vec![]),
            (510, vec![]),
            (600, vec![move_to((20.0, 12.0))]),
            (700, vec![move_to((300.0, 200.0))]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            let signal = ui.button("Save");
            ui.tooltip(signal, "Saves the file");
        });
        let shown: Vec<bool> = (frames.iter())
            .map(|frame| frame.shows("Saves the file"))
            .collect();
        assert_eq!(shown, [false, false, false, true, true, false]);
        assert_eq!(frames[1].requests.wake_at, Some(510));
        assert_eq!(frames[3].rect_of("Saves the file").y, 24);
    }

    #[test]
    fn motion_on_the_box_before_the_tooltip_shows_starts_the_wait_again() {
        let steps = vec![
            (0, vec![]),
            (10, vec![move_to((10.0, 10.0))]),
            (300, vec![move_to((12.0, 10.0))]),
            (510, vec![]),
            (800, vec![]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            let signal = ui.button("Save");
            ui.tooltip(signal, "Saves the file");
        });
        assert_eq!(frames[2].requests.wake_at, Some(800));
        assert!(!frames[3].shows("Saves the file"));
        assert!(frames[4].shows("Saves the file"));
    }

    #[test]
    fn each_part_of_a_box_has_its_own_tooltip_below_that_part() {
        let steps = vec![
            (0, vec![]),
            (10, vec![move_to((50.0, 110.0))]),
            (600, vec![]),
            (700, vec![move_to((150.0, 110.0))]),
            (1300, vec![]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            let id = ui.id("bar");
            let signal = ui.leaf(Spec {
                id,
                width: Length::Px(200),
                height: Length::Px(20),
                float: Some(Point { x: 0, y: 100 }),
                click: true,
                ..Spec::default()
            });
            for (index, x) in [0, 100].into_iter().enumerate() {
                let part = rect(x, 0, 100, 20);
                ui.tooltip_part(signal, part, index, &format!("section {index}"));
            }
        });
        assert!(!frames[1].shows("section 0"));
        let shown = frames[2].rect_of("section 0");
        assert_eq!((shown.x, shown.y), (0, 120));
        assert!(!frames[2].shows("section 1"));
        assert!(!frames[3].shows("section 0"));
        assert!(!frames[3].shows("section 1"));
        let shown = frames[4].rect_of("section 1");
        assert_eq!((shown.x, shown.y), (100, 120));
    }
}
