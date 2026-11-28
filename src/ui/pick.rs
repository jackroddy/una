use std::path::PathBuf;
use std::time::SystemTime;

use super::overlay::SCRIM;
use super::{Id, Layer, Length, Look, Spec, Style, Ui, hash};
use crate::folder::Entry;
use crate::grid::{Point, Rect, Size};
use crate::input::Cursor;
use crate::picker::{
    AGE, Columns, ICON, NAME, PickFile, Picked, SIZE, SLOT, Slot, SlotKind, age_text, ancestors,
    collapsed, contents, header, shown, size_text, slots,
};
use crate::scene::Face;
use crate::text::{columns, fit};
use crate::theme::Rgba;

mod picking;

use picking::Click;
pub(super) use picking::Picking;

/// The box's grid, in cells of the menu face, before it shrinks to fit
/// the window.
const COLUMNS: usize = 80;
const ROWS: usize = 24;

/// The path bar's row, at the top of the box.
const BAR_ROW: usize = 0;

/// The row the rule under the path bar runs across the middle of.
const RULE_ROW: usize = BAR_ROW + 1;

/// The row of the prompt and the line being typed.
const PROMPT_ROW: usize = RULE_ROW + 1;

/// The row of an error, a question or the filters.
const MESSAGE_ROW: usize = PROMPT_ROW + 1;

/// The first row of the entries, which take every row after it.
const ENTRY_TOP: usize = MESSAGE_ROW + 1;

/// How long the open bar's lists take to slide down or up.
const SLIDE_MS: f32 = 80.0;

/// The cells between an entry's name and its size in the long view, and
/// between its size and its age.
const LONG_GAP: usize = 2;

const PROMPT: &str = "❯";
const FAILED: &str = "✗";

const FOLDER_ICON: char = '\u{f024b}';
const FILE_ICON: char = '\u{f0214}';
const TEXT_ICON: char = '\u{f0219}';
const IMAGE_ICON: char = '\u{f021f}';
const PDF_ICON: char = '\u{f0226}';

/// The box's grid of cells.
#[derive(Clone, Copy)]
struct Grid {
    cell: Size,
    columns: usize,
    rows: usize,

    /// Where the grid sits in the box.
    origin: Point,
}

impl Grid {
    fn at(&self, column: usize, row: usize) -> Point {
        Point {
            x: column as i32 * self.cell.width,
            y: row as i32 * self.cell.height,
        }
    }
}

/// The colours the picker draws in.
#[derive(Clone, Copy)]
struct Colors {
    foreground: Rgba,
    light: Rgba,
    muted: Rgba,
    accent: Rgba,
    cyan: Rgba,
    border: Rgba,
    background: Rgba,
    dark_background: Rgba,
}

/// The icon shown before an entry's name.
fn icon(entry: &Entry) -> char {
    if entry.is_folder() {
        return FOLDER_ICON;
    }
    let extension = (entry.name.rsplit_once('.')).map(|(_, extension)| extension);
    match extension.map(str::to_ascii_lowercase).as_deref() {
        Some("pdf") => PDF_ICON,
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp") => IMAGE_ICON,
        Some("txt" | "md") => TEXT_ICON,
        _ => FILE_ICON,
    }
}

/// An entry's name as the entries show it, with a `/` after a folder.
fn shown_name(entry: &Entry) -> String {
    if entry.is_folder() {
        format!("{}/", entry.name)
    } else {
        entry.name.clone()
    }
}

/// `text` from its column `skip` on.
fn from_column(text: &str, skip: usize) -> &str {
    let mut seen = 0;
    for (i, c) in text.char_indices() {
        if seen >= skip {
            return &text[i..];
        }
        seen += crate::text::char_columns(c);
    }
    ""
}

impl Ui {
    /// A file picker on `Layer::Modal`, shown while the app keeps asking
    /// for it. Returns the answer once there is one.
    pub fn pick_file(&mut self, id: Id, request: &PickFile) -> Option<Picked> {
        if id == Id::NONE {
            return None;
        }
        let mut picking = match self.picking.take() {
            Some(picking) if picking.id == id => picking,
            other => {
                let return_focus = other.map_or(self.route.focus, |other| other.return_focus);
                let (waker, memory) = (self.waker.clone(), self.picker_memory.clone());
                Picking::open(id, request, return_focus, waker, memory)
            }
        };
        picking.built = self.builds;
        self.route.focus = id;
        let input = self.take_typed(id);
        let mut answer = picking.take(input, self.clipboard.as_deref());
        picking.update();
        if answer.is_none() {
            answer = self.picker_box(id, &mut picking);
        }
        let Some(picked) = answer else {
            self.picking = Some(picking);
            return None;
        };
        picking.remember();
        self.route.focus = picking.return_focus;
        Some(picked)
    }

    /// Builds the picker's scrim and box, and returns the answer a
    /// click gave.
    fn picker_box(&mut self, id: Id, picking: &mut Picking) -> Option<Picked> {
        let style = Style::large(&self.palette);
        let cell = self.metrics.cell(Face::Menu);
        let (padding, inset) = (style.px(self, style.padding), style.px(self, style.inset));
        let side = padding + inset;
        let fit = |room: i32, cell: i32, most: usize| (room / cell.max(1)).clamp(1, most as i32);
        let grid = Grid {
            cell,
            columns: fit(
                self.window.width - 2 * (padding + side),
                cell.width,
                COLUMNS,
            ) as usize,
            rows: fit(self.window.height - 4 * padding, cell.height, ROWS) as usize,
            origin: Point {
                x: side,
                y: padding,
            },
        };
        let size = Size {
            width: grid.columns as i32 * cell.width + 2 * side,
            height: grid.rows as i32 * cell.height + 2 * padding,
        };
        let rect = Rect {
            x: (self.window.width - size.width).max(0) / 2,
            y: (self.window.height - size.height).max(0) / 2,
            width: size.width,
            height: size.height,
        };
        let palette = &self.palette;
        let colors = Colors {
            foreground: palette.foreground,
            light: palette.light_foreground,
            muted: palette.muted,
            accent: palette.accent,
            cyan: palette.cyan,
            border: palette.border,
            background: palette.background,
            dark_background: palette.dark_background,
        };
        let fill = palette.dark_background;
        let mut clicks = Vec::new();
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
            ui.panel_filled(id, &style, rect, fill, |ui| {
                let spec = Spec {
                    width: Length::Px(grid.columns as i32 * cell.width),
                    height: Length::Px(grid.rows as i32 * cell.height),
                    float: Some(grid.origin),
                    ..Spec::default()
                };
                ui.group(spec, |ui| {
                    ui.picker_bar(picking, grid, colors, &mut clicks);
                    ui.picker_shell(id, picking, grid, colors);
                    ui.picker_entries(id, picking, grid, colors, &mut clicks);

                    // last, so the lists cover the shell and the entries and take
                    // their clicks
                    ui.bar_lists(picking, grid, colors, fill, &mut clicks);
                });
            });
        });
        if let Some(node) = self.boxes.iter_mut().find(|node| node.id == id) {
            node.types = true;
            node.terminal = true;
        }
        let mut answer = None;
        for click in clicks {
            answer = answer.or(picking.click(click));
        }
        answer
    }

    /// A leaf showing `text` at a cell, `room` cells wide.
    fn cell_text(&mut self, at: Point, room: usize, text: &str, face: Face, color: Rgba) {
        let cell = self.metrics.cell(Face::Menu);
        let spec = Spec {
            width: Length::Px(room as i32 * cell.width),
            height: Length::Px(cell.height),
            face,
            float: Some(at),
            look: Look {
                text: Some(color),
                ..Look::default()
            },
            ..Spec::default()
        };
        self.verbatim(spec, text);
    }

    /// A filled rectangle, for the rule, the caret and the scroll bars.
    fn fill_rect(&mut self, rect: Rect, color: Rgba, radius: i32) {
        self.leaf(Spec {
            width: Length::Px(rect.width.max(1)),
            height: Length::Px(rect.height.max(1)),
            float: Some(Point {
                x: rect.x,
                y: rect.y,
            }),
            radius,
            look: Look {
                fill: Some(color),
                ..Look::default()
            },
            ..Spec::default()
        });
    }

    /// The prompt with the line being typed, and the message line under
    /// it: the open question, the last command's error, or the filters.
    fn picker_shell(&mut self, id: Id, picking: &Picking, grid: Grid, colors: Colors) {
        self.live_line(id, picking, grid, colors);
        let at = grid.at(0, MESSAGE_ROW);
        if let Some(confirm) = &picking.confirm {
            let question = confirm.question(picking.home.as_deref());
            self.cell_text(at, grid.columns, &question, Face::Menu, colors.foreground);
        } else if let Some(error) = &picking.error {
            self.cell_text(at, grid.columns, error, Face::Menu, colors.muted);
        } else {
            self.filters(&header(&picking.ls, &picking.typed()), grid, colors);
        }
    }

    /// The prompt's mark, then the line being typed, scrolled to keep the
    /// caret in view.
    fn live_line(&mut self, id: Id, picking: &Picking, grid: Grid, colors: Colors) {
        let row = PROMPT_ROW;
        let mark = if picking.failed { FAILED } else { PROMPT };
        self.cell_text(grid.at(0, row), 1, mark, Face::MenuBold, colors.cyan);
        let start = columns(mark) + 1;
        let composing = self.composing(id).unwrap_or_default().to_string();
        let line = &picking.line;
        let text = [
            &line.text[..line.caret],
            &composing,
            &line.text[line.caret..],
        ]
        .concat();
        let caret = line.caret + composing.len();
        let room = grid.columns - start;
        let caret_column = columns(&text[..caret]);
        let scroll = (caret_column + 1).saturating_sub(room);
        let shown = from_column(&text, scroll);
        self.cell_text(
            grid.at(start, row),
            room,
            shown,
            Face::Menu,
            colors.foreground,
        );

        let cell = grid.cell;
        let at = grid.at(start + caret_column - scroll, row);
        if !composing.is_empty() {
            let width = columns(&composing) as i32 * cell.width;
            let x = at.x - width;
            let under = Rect {
                x,
                y: at.y + cell.height - 1,
                width,
                height: 1,
            };
            self.fill_rect(under, colors.foreground, 0);
        }
        let caret_rect = Rect {
            x: at.x,
            y: at.y + 1,
            width: (cell.width / 6).max(1),
            height: cell.height - 2,
        };
        if self.route.focus == id
            && let Some(rect) = self.rect(id)
        {
            self.requests.text_input = Some(Rect {
                x: rect.x + grid.origin.x + caret_rect.x,
                y: rect.y + grid.origin.y + caret_rect.y,
                ..caret_rect
            });
        }
        self.fill_rect(caret_rect, colors.accent, 0);
    }

    /// The path bar on the box's top row, and the rule under it.
    /// Collapsed, it shows the path as text, scrolls sideways with the
    /// wheel and takes a click as a whole. Open, it shows a slot for each
    /// folder, and a click anywhere on it closes it.
    fn picker_bar(
        &mut self,
        picking: &Picking,
        grid: Grid,
        colors: Colors,
        clicks: &mut Vec<Click>,
    ) {
        let view = picking.view();
        let chain = ancestors(&view, picking.home.as_deref());
        let names: Vec<&str> = chain.iter().map(|(name, _)| name.as_str()).collect();
        let (cell, open) = (grid.cell, picking.bar_open);
        let id = self.id("path bar");

        // the scroll is kept per folder in view, so a new path starts
        // at its end
        let back_id = Id(hash(picking.id.0, ("path back", &view)).max(1));
        let mut back = self.state::<f64>(back_id);
        if !open {
            let (across, down) = self.signal(id).scrolled;
            back = (back - across - down).max(0.0);
        }
        let row = Spec {
            id,
            width: Length::Px(grid.columns as i32 * cell.width),
            height: Length::Px(cell.height),
            float: Some(grid.at(0, BAR_ROW)),
            clip: true,
            click: true,
            scroll: !open,
            cursor: Some(Cursor::Pointer),
            ..Spec::default()
        };
        let mut slot_clicked = false;
        let signal = self.group(row, |ui| {
            if open {
                slot_clicked = ui.bar_slots(&names, grid, colors);
                return;
            }
            let bar = collapsed(&names, grid.columns, back as usize);
            back = back.min(bar.back as f64);
            let plain = columns(&bar.plain);
            ui.cell_text(grid.at(0, 0), plain, &bar.plain, Face::Menu, colors.light);
            let (at, room) = (grid.at(plain, 0), columns(&bar.current));
            ui.cell_text(at, room, &bar.current, Face::Menu, colors.accent);
        });
        self.set_state(back_id, back);
        if signal.clicked || slot_clicked {
            clicks.push(Click::Bar);
        }
        let rule = Rect {
            x: 0,
            y: grid.at(0, RULE_ROW).y + cell.height / 2,
            width: grid.columns as i32 * cell.width,
            height: (self.scale as i32 / 120).max(1),
        };
        self.fill_rect(rule, colors.border, 0);
    }

    /// The open bar's slots, each `SLOT` cells wide with a `/` in its
    /// last cell, and the current folder's in the accent. Returns whether
    /// one was clicked.
    fn bar_slots(&mut self, names: &[&str], grid: Grid, colors: Colors) -> bool {
        let cell = grid.cell;
        let found = slots(names.len(), grid.columns);
        let last = found.len().saturating_sub(1);
        let mut clicked = false;
        for (index, slot) in found.iter().enumerate() {
            let color = if index == last {
                colors.accent
            } else {
                colors.light
            };
            let (icon, name) = match slot.kind {
                SlotKind::Root => (None, names[0]),
                SlotKind::Hidden => (None, "…"),
                SlotKind::Folder => (Some(FOLDER_ICON), names[slot.path.start]),
            };
            let text = fit(name, NAME);
            self.keyed(slot.path.start, |ui| {
                let spec = Spec {
                    id: ui.id("slot"),
                    width: Length::Px((SLOT - 1) as i32 * cell.width),
                    height: Length::Px(cell.height),
                    float: Some(grid.at(slot.column, 0)),
                    click: true,
                    cursor: Some(Cursor::Pointer),
                    ..Spec::default()
                };
                let signal = ui.group(spec, |ui| {
                    let mut column = 0;
                    if let Some(icon) = icon {
                        ui.cell_text(grid.at(0, 0), 1, &icon.to_string(), Face::Menu, color);
                        column = ICON;
                    }
                    let at = grid.at(column, 0);
                    ui.cell_text(at, columns(&text), &text, Face::Menu, color);
                });
                if text != name {
                    ui.tooltip(signal, name);
                }
                clicked |= signal.clicked;
            });

            // the root `/` is its own slash
            let root_slash = slot.kind == SlotKind::Root && names[0] == "/";
            if index < last && !root_slash {
                let at = grid.at(slot.column + SLOT - 1, 0);
                self.cell_text(at, 1, "/", Face::Menu, colors.muted);
            }
        }
        clicked
    }

    /// The open bar's lists, one under each slot, sliding down over the
    /// shell and the top of the entries to half the box while the bar
    /// opens, and back up while it closes. They lie on a band of the
    /// box's `fill`, so nothing under them shows past them.
    fn bar_lists(
        &mut self,
        picking: &Picking,
        grid: Grid,
        colors: Colors,
        fill: Rgba,
        clicks: &mut Vec<Click>,
    ) {
        let id = Id(hash(picking.id.0, "bar open").max(1));
        let target = if picking.bar_open { 1.0 } else { 0.0 };
        let open = self.animate_over(id, target, SLIDE_MS);
        if open == 0.0 {
            return;
        }
        let cell = grid.cell;
        let rows = list_rows(grid);
        let band = rows as i32 * cell.height;
        let height = (band as f32 * open).round() as i32;

        // half a cell wider each side, so a list's frame can sit half a
        // cell left of its slot
        let width = (grid.columns + 1) as i32 * cell.width;
        // the band takes the clicks and the wheel, so the entries it
        // covers take neither
        let spec = Spec {
            id: Id(hash(picking.id.0, "bar band").max(1)),
            width: Length::Px(width),
            height: Length::Px(height),
            float: Some(Point {
                x: -cell.width / 2,
                y: grid.at(0, PROMPT_ROW).y,
            }),
            clip: true,
            click: true,
            scroll: true,
            look: Look {
                fill: Some(fill),
                ..Look::default()
            },
            ..Spec::default()
        };
        let inner = Spec {
            width: Length::Px(width),
            height: Length::Px(band),
            float: Some(Point {
                x: 0,
                y: height - band,
            }),
            ..Spec::default()
        };
        let view = picking.view();
        let chain = ancestors(&view, picking.home.as_deref());
        let mut taken = Vec::new();
        self.group(spec, |ui| {
            ui.group(inner, |ui| {
                for slot in slots(chain.len(), grid.columns) {
                    ui.keyed(slot.path.start, |ui| {
                        ui.bar_list(picking, &chain, &slot, grid, colors, &mut taken);
                    });
                }
            });
        });
        if picking.bar_open {
            clicks.extend(taken);
        }
    }

    /// The list under `slot`, as wide as the slot: the folders that
    /// dropped out, for `…`, or else the folder's contents with the next
    /// folder on the path brighter. It scrolls with the wheel, and shows
    /// a scroll bar when it overflows.
    fn bar_list(
        &mut self,
        picking: &Picking,
        chain: &[(String, PathBuf)],
        slot: &Slot,
        grid: Grid,
        colors: Colors,
        clicks: &mut Vec<Click>,
    ) {
        let (cell, rows) = (grid.cell, list_rows(grid));
        let band = rows as i32 * cell.height;
        let left = slot.column as i32 * cell.width;
        self.leaf(Spec {
            width: Length::Px(SLOT as i32 * cell.width),
            height: Length::Px(band),
            float: Some(Point { x: left, y: 0 }),
            radius: Style::large(&self.palette).px(self, 6),
            look: Look {
                fill: Some(colors.background),
                border: Some(colors.border),
                ..Look::default()
            },
            ..Spec::default()
        });
        let hidden = slot.kind == SlotKind::Hidden;
        let folder = &chain[slot.path.start].1;
        let next = chain.get(slot.path.end).map(|(name, _)| name.as_str());
        let entries = match picking.folder(folder) {
            Some(listing) if !hidden => contents(listing.entries(), next),
            _ => Vec::new(),
        };
        let dropped = &chain[slot.path.clone()];
        let count = if hidden { dropped.len() } else { entries.len() };
        let x = left + cell.width / 2;
        let spec = Spec {
            id: Id(hash(picking.id.0, ("list", hidden, folder)).max(1)),
            width: Length::Px((SLOT - 1) as i32 * cell.width),
            height: Length::Px(band),
            float: Some(Point { x, y: 0 }),
            ..Spec::default()
        };
        let visible = self
            .rows(spec, count, cell.height, |ui, row| {
                let (glyph, name, bright, click) = if hidden {
                    let (name, path) = &dropped[row];
                    (FOLDER_ICON, name.as_str(), false, Click::Cd(path.clone()))
                } else {
                    let entry = entries[row];
                    let path = folder.join(&entry.name);
                    let click = if entry.is_folder() {
                        Click::Cd(path)
                    } else {
                        Click::Choose(path)
                    };
                    let bright = Some(entry.name.as_str()) == next;
                    (icon(entry), entry.name.as_str(), bright, click)
                };
                if ui.list_item(glyph, name, bright, grid, colors) {
                    clicks.push(click);
                }
            })
            .visible;
        if count > rows {
            let inset = cell.height / 6;
            let track = Rect {
                x: x + (SLOT - 1) as i32 * cell.width,
                y: inset,
                width: (cell.width / 4).max(1),
                height: band - 2 * inset,
            };
            let fill = colors.dark_background;
            self.rows_bar(track, visible.start, rows, count, fill, colors.muted);
        }
    }

    /// One name in a list under the open bar, cut to `NAME` cells, with a
    /// tooltip showing it whole. It turns to the accent under the
    /// pointer. Returns whether it was clicked.
    fn list_item(
        &mut self,
        glyph: char,
        name: &str,
        bright: bool,
        grid: Grid,
        colors: Colors,
    ) -> bool {
        let id = self.id("item");
        let text = fit(name, NAME);
        let (icon_color, name_color) = match (self.route.hovered(id), bright) {
            (true, _) => (colors.accent, colors.accent),
            (false, true) => (colors.muted, colors.foreground),
            (false, false) => (colors.muted, colors.light),
        };
        let spec = Spec {
            id,
            width: Length::Px((ICON + columns(&text)) as i32 * grid.cell.width),
            height: Length::Px(grid.cell.height),
            float: Some(grid.at(0, 0)),
            click: true,
            cursor: Some(Cursor::Pointer),
            ..Spec::default()
        };
        let signal = self.group(spec, |ui| {
            let glyph = glyph.to_string();
            ui.cell_text(grid.at(0, 0), 1, &glyph, Face::Menu, icon_color);
            let at = grid.at(ICON, 0);
            ui.cell_text(at, columns(&text), &text, Face::Menu, name_color);
        });
        if text != name {
            self.tooltip(signal, name);
        }
        signal.clicked
    }

    /// The entries of the folder in view in columns, or the error that
    /// stopped its listing.
    fn picker_entries(
        &mut self,
        id: Id,
        picking: &mut Picking,
        grid: Grid,
        colors: Colors,
        clicks: &mut Vec<Click>,
    ) {
        let typed = picking.typed();
        let top = ENTRY_TOP;
        let rows = grid.rows.saturating_sub(top).max(1);
        let view = picking.view();
        if let Some(error) = picking.folder(&view).and_then(|folder| folder.error()) {
            let text = match error.kind() {
                std::io::ErrorKind::NotFound => "no such folder".to_string(),
                kind => {
                    let path = shown(&view, picking.home.as_deref());
                    format!("ls: cannot read {path}: {kind}")
                }
            };
            let at = grid.at(0, top);
            self.cell_text(at, grid.columns, &text, Face::Menu, colors.muted);
            return;
        }
        let entries = picking.shown(&view, &typed, false);
        let lit = picking.lit();
        let names: Vec<String> = entries.iter().map(shown_name).collect();
        let long = if picking.ls.long {
            LONG_GAP + SIZE + 1 + AGE
        } else {
            0
        };
        let widths: Vec<usize> = (names.iter())
            .map(|name| ICON + columns(name) + long)
            .collect();
        let layout = Columns::new(&widths, grid.columns);
        let rows_id = Id(hash(id.0, "##entries").max(1));
        if std::mem::take(&mut picking.rewind) {
            self.scroll_rows_to(rows_id, 0);
        }
        if std::mem::take(&mut picking.reveal)
            && let Some(at) = entries
                .iter()
                .position(|entry| Some(&entry.name) == lit.as_ref())
        {
            self.scroll_to(rows_id, at % layout.rows.max(1));
        }

        let spec = Spec {
            id: rows_id,
            width: Length::Px(grid.columns as i32 * grid.cell.width),
            height: Length::Px(rows as i32 * grid.cell.height),
            float: Some(grid.at(0, top)),
            ..Spec::default()
        };
        let name_room = layout.width.saturating_sub(ICON + long);
        let now = SystemTime::now();
        let visible_rows = self
            .rows(spec, layout.rows, grid.cell.height, |ui, row| {
                for (column, &start) in layout.starts.iter().enumerate() {
                    let Some(at) = layout.at(row, column) else {
                        continue;
                    };
                    let entry = &entries[at];
                    let lit = lit.as_deref() == Some(entry.name.as_str());
                    let path = view.join(&entry.name);
                    let click = if entry.is_folder() {
                        Click::Cd(path)
                    } else {
                        Click::Choose(path)
                    };
                    ui.keyed(&entry.name, |ui| {
                        if ui.entry_cell(entry, &names[at], start, lit, grid, colors) {
                            clicks.push(click);
                        }
                        if long > 0 {
                            let after = start + ICON + name_room + LONG_GAP;
                            ui.long_details(entry, after, now, grid, colors);
                        }
                    });
                }
            })
            .visible;
        if layout.rows > rows {
            let style = Style::large(&self.palette);
            let width = style.px(self, 4);
            let track = Rect {
                x: grid.columns as i32 * grid.cell.width + style.px(self, style.padding),
                y: grid.at(0, top).y,
                width,
                height: rows as i32 * grid.cell.height,
            };
            let (fill, thumb) = (colors.background, colors.muted);
            self.rows_bar(track, visible_rows.start, rows, layout.rows, fill, thumb);
        }
    }

    /// The filters on the message line, with the words `ls` and `typed`
    /// dim.
    fn filters(&mut self, filters: &str, grid: Grid, colors: Colors) {
        let mut column = 0;
        for part in filters.split(' ') {
            let color = match part {
                "ls" | "typed" => colors.muted,
                _ => colors.light,
            };
            let width = columns(part);
            let at = grid.at(column, MESSAGE_ROW);
            self.cell_text(at, width, part, Face::Menu, color);
            column += width + 1;
        }
    }

    /// One entry's icon and name at column `start`, in the accent while
    /// it is `lit` or under the pointer. Returns whether it was clicked.
    fn entry_cell(
        &mut self,
        entry: &Entry,
        name: &str,
        start: usize,
        lit: bool,
        grid: Grid,
        colors: Colors,
    ) -> bool {
        let id = self.id("entry");
        let width = ICON + columns(name);
        let (icon_color, name_color, face) = if lit || self.route.hovered(id) {
            (colors.accent, colors.accent, Face::MenuBold)
        } else {
            (colors.light, colors.foreground, Face::Menu)
        };
        let spec = Spec {
            id,
            width: Length::Px(width as i32 * grid.cell.width),
            height: Length::Px(grid.cell.height),
            float: Some(grid.at(start, 0)),
            click: true,
            cursor: Some(Cursor::Pointer),
            ..Spec::default()
        };
        self.group(spec, |ui| {
            let icon = icon(entry).to_string();
            ui.cell_text(grid.at(0, 0), 1, &icon, Face::Menu, icon_color);
            ui.cell_text(grid.at(ICON, 0), columns(name), name, face, name_color);
        })
        .clicked
    }

    /// An entry's size, right-aligned in `SIZE` cells from column
    /// `start`, and its age after it, in the long view.
    fn long_details(
        &mut self,
        entry: &Entry,
        start: usize,
        now: SystemTime,
        grid: Grid,
        colors: Colors,
    ) {
        let size = entry.size.map(size_text).unwrap_or_default();
        let width = columns(&size);
        let at = grid.at(start + SIZE.saturating_sub(width), 0);
        self.cell_text(at, width, &size, Face::Menu, colors.light);
        let age = (entry.modified)
            .map(|time| age_text(time, now))
            .unwrap_or_default();
        let at = grid.at(start + SIZE + 1, 0);
        self.cell_text(at, columns(&age), &age, Face::Menu, colors.light);
    }

    /// A scroll bar in `track` for `count` rows, of which `shown` fit
    /// and `first` is at the top.
    fn rows_bar(
        &mut self,
        track: Rect,
        first: usize,
        shown: usize,
        count: usize,
        fill: Rgba,
        thumb: Rgba,
    ) {
        let radius = track.width / 2;
        self.fill_rect(track, fill, radius);
        let along = |rows: usize| (track.height as i64 * rows as i64 / count as i64) as i32;
        let bar = Rect {
            y: track.y + along(first),
            height: along(shown).max(track.width),
            ..track
        };
        self.fill_rect(bar, thumb, radius);
    }
}

/// The rows the open bar's lists take, from the prompt's row down to
/// half the box.
fn list_rows(grid: Grid) -> usize {
    (grid.rows / 2).saturating_sub(PROMPT_ROW).max(1)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::test::{self, Frame, chord, click, frames, frames_sized};
    use super::*;
    use crate::folder::tests::scratch_dir;
    use std::path::Path;

    use crate::input::{Event, Key, Mods};
    use crate::picker::{Memory, PickMode};
    use crate::scene::Shape;

    const WINDOW: Size = Size {
        width: 1200,
        height: 760,
    };

    // at the test's large cell of 12 by 25, the box is 80 by 24 cells
    // with 26 pixels each side and 16 above and below: 1012 by 632,
    // centred at (94, 64), so the grid starts at (120, 80)
    const GRID: Point = Point { x: 120, y: 80 };

    /// A click on the path bar, right of the path.
    fn click_bar() -> Vec<Event> {
        click(cell(79, BAR_ROW), 1)
    }

    fn cell(column: usize, row: usize) -> (f64, f64) {
        let x = GRID.x + column as i32 * 12 + 6;
        let y = GRID.y + row as i32 * 25 + 12;
        (x as f64, y as f64)
    }

    /// A folder holding `a.pdf`, `b.pdf`, `notes.txt` and a folder `drafts`.
    fn fixture(name: &str) -> PathBuf {
        let dir = scratch_dir(name);
        for file in ["a.pdf", "b.pdf", "notes.txt"] {
            fs::write(dir.join(file), "").unwrap();
        }
        fs::create_dir(dir.join("drafts")).unwrap();
        dir
    }

    fn typed(text: &str) -> Vec<Event> {
        vec![Event::Text(text.to_string())]
    }

    fn press(key: Key) -> Vec<Event> {
        vec![Event::Key(test::key(key))]
    }

    fn shift_tab() -> Vec<Event> {
        let mut key = test::key(Key::Tab);
        key.mods = Mods {
            shift: true,
            ..Mods::default()
        };
        vec![Event::Key(key)]
    }

    /// The frames of a picker in `dir` with each step's events, a tenth
    /// of a second apart, and the answers it gave. The picker is asked
    /// for until it answers.
    fn pick(
        dir: &Path,
        mode: PickMode,
        memory: Option<PathBuf>,
        steps: Vec<Vec<Event>>,
    ) -> (Vec<Frame>, Vec<Picked>) {
        pick_in(dir, None, mode, memory, steps)
    }

    /// `pick`, with `home` as the home folder from the second frame on.
    fn pick_in(
        dir: &Path,
        home: Option<&Path>,
        mode: PickMode,
        memory: Option<PathBuf>,
        steps: Vec<Vec<Event>>,
    ) -> (Vec<Frame>, Vec<Picked>) {
        let mut answers = Vec::new();
        let mut first = true;
        let steps = std::iter::once(Vec::new()).chain(steps);
        let steps = steps
            .enumerate()
            .map(|(i, events)| (i as u64 * 100, events));
        let frames = frames(WINDOW, steps.collect(), |ui| {
            if first {
                ui.set_picker_memory(memory.clone());
                first = false;
            }
            if let (Some(home), Some(picking)) = (home, ui.picking.as_mut()) {
                picking.home = Some(home.to_path_buf());
            }
            if !answers.is_empty() {
                return;
            }
            let request = PickFile {
                title: "Pick",
                mode,
                start: dir,
                line: "",
            };
            let id = ui.id("picker");
            answers.extend(ui.pick_file(id, &request));
        });
        (frames, answers)
    }

    fn chosen(paths: &[PathBuf]) -> Vec<Picked> {
        vec![Picked::Chosen(paths.to_vec())]
    }

    /// The colour an entry's name `shown` was drawn in.
    fn color_of(frame: &Frame, shown: &str) -> Rgba {
        let entries = GRID.y + ENTRY_TOP as i32 * 25;
        (frame.scene.shapes.iter())
            .find_map(|shape| match shape {
                Shape::Text {
                    text, color, at, ..
                } if text == shown && at.y >= entries => Some(*color),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no text {shown:?}"))
    }

    #[test]
    fn in_open_a_name_and_enter_chooses_the_file() {
        let dir = fixture("pick-open");
        let steps = vec![typed("a.pdf"), press(Key::Enter)];
        let (_, answers) = pick(&dir, PickMode::Open, None, steps);
        assert_eq!(answers, chosen(&[dir.join("a.pdf")]));
    }

    #[test]
    fn shift_enter_chooses_nothing() {
        let dir = fixture("pick-shift-enter");
        let mut shift_enter = test::key(Key::Enter);
        shift_enter.mods.shift = true;
        let steps = vec![typed("a.pdf"), vec![Event::Key(shift_enter)]];
        let (_, answers) = pick(&dir, PickMode::Open, None, steps);
        assert!(answers.is_empty());
    }

    #[test]
    fn in_open_many_a_glob_chooses_every_matching_file() {
        let dir = fixture("pick-many");
        let steps = vec![typed("*.pdf"), press(Key::Enter)];
        let (_, answers) = pick(&dir, PickMode::OpenMany, None, steps);
        assert_eq!(answers, chosen(&[dir.join("a.pdf"), dir.join("b.pdf")]));
    }

    #[test]
    fn in_folder_a_folder_and_enter_chooses_it_and_a_dot_chooses_the_current_one() {
        let dir = fixture("pick-folder");
        let steps = vec![typed("drafts"), press(Key::Enter)];
        let (_, answers) = pick(&dir, PickMode::Folder, None, steps);
        assert_eq!(answers, chosen(&[dir.join("drafts")]));
        let steps = vec![typed("."), press(Key::Enter)];
        let (_, answers) = pick(&dir, PickMode::Folder, None, steps);
        assert_eq!(answers, chosen(std::slice::from_ref(&dir)));
    }

    #[test]
    fn in_save_an_existing_file_asks_before_it_is_overwritten() {
        let dir = fixture("pick-save");
        let steps = vec![typed("a.pdf"), press(Key::Enter), typed("x"), typed("y")];
        let (frames, answers) = pick(&dir, PickMode::Save, None, steps);
        let question = format!("overwrite {}? [y/N]", dir.join("a.pdf").display());
        assert!(on_row(&frames[2], &question, MESSAGE_ROW).is_some());
        assert!(on_row(&frames[3], &question, MESSAGE_ROW).is_some());
        assert_eq!(answers, chosen(&[dir.join("a.pdf")]));
    }

    #[test]
    fn in_save_a_new_file_asks_on_the_message_line_until_it_is_answered() {
        let dir = fixture("pick-create");
        let steps = vec![typed("new.pdf"), press(Key::Enter), typed("n")];
        let (frames, answers) = pick(&dir, PickMode::Save, None, steps);
        let asked = format!("create {}? [y/N]", dir.join("new.pdf").display());
        assert!(on_row(&frames[2], &asked, MESSAGE_ROW).is_some());
        assert!(!frames[3].shows(&asked));
        assert!(answers.is_empty());
    }

    #[test]
    fn ctrl_c_cancels() {
        let dir = fixture("pick-cancel");
        let steps = vec![typed("a.p"), vec![chord("ctrl+c")]];
        let (_, answers) = pick(&dir, PickMode::Open, None, steps);
        assert_eq!(answers, [Picked::Cancelled]);
    }

    #[test]
    fn escape_cancels() {
        let dir = fixture("pick-escape");
        let steps = vec![typed("a.p"), press(Key::Escape)];
        let (_, answers) = pick(&dir, PickMode::Open, None, steps);
        assert_eq!(answers, [Picked::Cancelled]);
    }

    #[test]
    fn escape_answers_no_to_a_question_and_a_second_escape_cancels() {
        let dir = fixture("pick-escape-ask");
        let steps = vec![typed("a.pdf"), press(Key::Enter), press(Key::Escape)];
        let (frames, answers) = pick(&dir, PickMode::Save, None, steps);
        let question = format!("overwrite {}? [y/N]", dir.join("a.pdf").display());
        assert!(frames[2].shows(&question));
        assert!(!frames[3].shows(&question));
        assert!(answers.is_empty());

        let steps = vec![
            typed("a.pdf"),
            press(Key::Enter),
            press(Key::Escape),
            press(Key::Escape),
        ];
        let (_, answers) = pick(&dir, PickMode::Save, None, steps);
        assert_eq!(answers, [Picked::Cancelled]);
    }

    #[test]
    fn tab_fills_the_prefix_then_cycles_in_the_order_shown_lighting_the_candidate() {
        let dir = scratch_dir("pick-tab");
        for file in ["chapter10.pdf", "chapter2.pdf", "other.txt"] {
            fs::write(dir.join(file), "").unwrap();
        }
        fs::create_dir(dir.join("Chapters")).unwrap();
        let steps = vec![
            typed("cha"),
            press(Key::Tab),
            press(Key::Tab),
            press(Key::Tab),
            press(Key::Tab),
            shift_tab(),
        ];
        let (frames, _) = pick(&dir, PickMode::Open, None, steps);
        let palette = crate::theme::Palette::default();
        assert!(frames[2].shows("Chapter"));
        assert!(frames[3].shows("Chapters/"));
        assert_eq!(color_of(&frames[3], "Chapters/"), palette.accent);
        assert_eq!(color_of(&frames[3], "chapter2.pdf"), palette.foreground);
        assert!(frames[4].shows("chapter2.pdf "));
        assert_eq!(color_of(&frames[4], "chapter2.pdf"), palette.accent);
        assert_eq!(color_of(&frames[5], "chapter10.pdf"), palette.accent);
        assert_eq!(color_of(&frames[6], "chapter2.pdf"), palette.accent);

        // other.txt is filtered out by the prefix, which the message line names
        assert!(!frames[4].shows("other.txt"));
        assert!(frames[4].shows("Chapter"));
    }

    #[test]
    fn a_click_on_a_folder_runs_cd_and_a_click_on_a_file_chooses_it() {
        let dir = fixture("pick-click");
        fs::write(dir.join("drafts/plan.txt"), "").unwrap();

        // drafts/ is the first entry
        let (frames, answers) = pick(
            &dir,
            PickMode::Open,
            None,
            vec![click(cell(3, ENTRY_TOP), 1), click(cell(3, ENTRY_TOP), 900)],
        );
        assert!(on_row(&frames[1], "drafts", BAR_ROW).is_some());
        assert!(frames[1].shows("plan.txt"));
        assert_eq!(answers, chosen(&[dir.join("drafts/plan.txt")]));
    }

    #[test]
    fn up_and_down_recall_history_lines_that_start_with_what_is_typed() {
        let dir = fixture("pick-history");
        let steps = vec![
            typed("ls -l"),
            press(Key::Enter),
            typed("cd drafts"),
            press(Key::Enter),
            typed("l"),
            press(Key::Up),
            press(Key::Up),
            press(Key::Down),
            press(Key::Down),
        ];
        let (frames, _) = pick(&dir, PickMode::Open, None, steps);
        let live = |frame: &Frame, text: &str| {
            (frame.rects_of(text).iter()).any(|rect| rect.y == GRID.y + PROMPT_ROW as i32 * 25)
        };
        assert!(live(&frames[5], "l"));

        // the one line starting with l, which a second Up keeps
        assert!(live(&frames[6], "ls -l"));
        assert!(live(&frames[7], "ls -l"));

        // Down past the newest goes back to what was typed
        assert!(live(&frames[8], "l"));
        assert!(live(&frames[9], "l"));
    }

    #[test]
    fn ls_dash_l_keeps_the_columns_and_adds_each_size_and_age_after_the_name() {
        let dir = scratch_dir("pick-long");
        fs::write(dir.join("a.txt"), "abc").unwrap();
        fs::write(dir.join("b.txt"), vec![0; 4300]).unwrap();
        let steps = vec![typed("ls -l"), press(Key::Enter)];
        let (frames, _) = pick(&dir, PickMode::Open, None, steps);
        let frame = &frames[2];

        // each entry takes 2 + 5 + 2 + 8 + 1 + 11 cells, so two go across
        let (a, b) = (frame.rect_of("a.txt"), frame.rect_of("b.txt"));
        assert_eq!(a.y, b.y);
        assert!(b.x > a.x);

        // the size ends 8 cells after the name's room and a gap, and the
        // age follows it, dimmer than the name
        let size = frame.rect_of("3 B");
        assert_eq!((size.x, size.y), (GRID.x + 14 * 12, a.y));
        assert_eq!(frame.rect_of("(now)").x, GRID.x + 18 * 12);
        assert!(frame.shows("4.2 KiB"));
        let palette = crate::theme::Palette::default();
        assert_eq!(color_of(frame, "3 B"), palette.light_foreground);
        assert_eq!(color_of(frame, "a.txt"), palette.foreground);
    }

    #[test]
    fn a_folder_una_may_not_read_shows_its_error_in_place_of_the_entries() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch_dir("pick-locked");
        let locked = dir.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read_dir(&locked).is_ok() {
            return;
        }
        let steps = vec![typed("cd locked"), press(Key::Enter)];
        let (frames, _) = pick(&dir, PickMode::Open, None, steps);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        let error = format!("ls: cannot read {}: permission denied", locked.display());
        assert!(frames[2].shows(&error));
    }

    #[test]
    fn the_picker_remembers_its_folder_and_history_for_the_next_one() {
        let dir = fixture("pick-memory");
        let memory = dir.join("state/una/picker");
        let steps = vec![typed("cd drafts"), press(Key::Enter), vec![chord("ctrl+c")]];
        pick(&dir, PickMode::Open, Some(memory.clone()), steps);
        let kept = Memory::read(&memory);
        assert_eq!(kept.folder, Some(dir.join("drafts")));
        assert_eq!(kept.history, ["cd drafts"]);

        let (frames, _) = pick(&dir, PickMode::Open, Some(memory), vec![]);
        assert!(on_row(&frames[0], "drafts", BAR_ROW).is_some());
    }

    /// The frames of an `Open` picker in `dir`, one for each window size,
    /// with no events.
    fn sized(dir: &Path, windows: &[Size]) -> Vec<Frame> {
        let steps = (windows.iter().enumerate())
            .map(|(i, &window)| (window, i as u64, Vec::new()))
            .collect();
        frames_sized([None, None], steps, |ui| {
            let request = PickFile {
                title: "Pick",
                mode: PickMode::Open,
                start: dir,
                line: "",
            };
            let id = ui.id("picker");
            ui.pick_file(id, &request);
        })
    }

    /// A folder of `count` PDFs, chapter10.pdf on, each 15 cells wide
    /// with its icon, so 4 go across 80 cells.
    fn chapters(name: &str, count: usize) -> PathBuf {
        let dir = scratch_dir(name);
        for i in 0..count {
            fs::write(dir.join(format!("chapter{}.pdf", 10 + i)), "").unwrap();
        }
        dir
    }

    /// The rows of entries drawn whole above `bottom`, the grid's lower
    /// edge, counted down the first column.
    fn rows_shown(frame: &Frame, count: usize, bottom: i32) -> usize {
        let drawn = |i: usize| {
            let rects = frame.rects_of(&format!("chapter{}.pdf", 10 + i));
            rects.iter().any(|rect| rect.y + 25 <= bottom)
        };
        (0..count).take_while(|&i| drawn(i)).count()
    }

    /// Whether a scroll bar's thumb is drawn at the grid's right, which
    /// starts at `right`.
    fn thumb(frame: &Frame, right: i32) -> bool {
        let muted = crate::theme::Palette::default().muted;
        (frame.scene.shapes.iter()).any(|shape| match shape {
            Shape::Rounded { rect, fill, .. } => *fill == muted && rect.x == right + 16,
            _ => false,
        })
    }

    #[test]
    fn the_entries_fill_every_row_below_the_message_line_and_scroll_past_them() {
        // 24 rows leave 20 for the entries under the message line
        let dir = chapters("pick-rows-fit", 80);
        let bottom = GRID.y + 24 * 25;
        let frame = &sized(&dir, &[WINDOW])[0];
        assert_eq!(rows_shown(frame, 20, bottom), 20);
        assert!(!thumb(frame, GRID.x + 960));

        // 100 names need 25 rows, so 20 show and a scroll bar with them
        let dir = chapters("pick-rows-more", 100);
        let frame = &sized(&dir, &[WINDOW])[0];
        assert_eq!(rows_shown(frame, 25, bottom), 20);
        assert!(thumb(frame, GRID.x + 960));
    }

    #[test]
    fn a_box_shrunk_to_fit_the_window_shows_the_rows_it_has_room_for() {
        // 560 - 64 pixels hold 19 rows of 25, leaving 15 for the
        // entries; the box is 507 high, so the grid starts at 26 + 16
        let small = Size {
            width: 1200,
            height: 560,
        };
        let dir = chapters("pick-rows-small", 80);
        let frame = &sized(&dir, &[small, small])[1];
        assert_eq!(rows_shown(frame, 20, 42 + 19 * 25), 15);
        assert!(thumb(frame, GRID.x + 960));
    }

    #[test]
    fn after_the_window_grows_the_entries_fill_the_new_room_in_that_frame() {
        let small = Size {
            width: 1200,
            height: 480,
        };
        let dir = chapters("pick-rows-grow", 64);
        // 16 rows at 480, 12 of them for the entries, in a grid from 40
        let frames = sized(&dir, &[small, small, WINDOW]);
        assert_eq!(rows_shown(&frames[1], 16, 40 + 16 * 25), 12);
        assert_eq!(rows_shown(&frames[2], 16, GRID.y + 24 * 25), 16);
    }

    /// A home folder holding `notes` with `a.pdf`, `b.txt` and a folder
    /// `sub`, `projects` with `p.txt`, `prose`, and `x.txt`.
    fn home(name: &str) -> PathBuf {
        let home = scratch_dir(name);
        for folder in ["notes/sub", "projects", "prose"] {
            fs::create_dir_all(home.join(folder)).unwrap();
        }
        for file in ["notes/a.pdf", "notes/b.txt", "projects/p.txt", "x.txt"] {
            fs::write(home.join(file), "").unwrap();
        }
        home
    }

    /// The frame after typing each of `lines` in a picker in `start`
    /// under `home`, one picker to a line.
    fn after_typing(home: &Path, start: &str, before: &[&str], line: &str) -> Frame {
        let mut steps = vec![Vec::new()];
        for command in before {
            steps.push(typed(command));
            steps.push(press(Key::Enter));
        }
        steps.push(typed(line));

        steps.push(Vec::new());
        let start = home.join(start);
        let (mut frames, _) = pick_in(&start, Some(home), PickMode::Open, None, steps);
        frames.pop().unwrap()
    }

    fn entries_shown(frame: &Frame, names: &[&str]) -> Vec<bool> {
        let top = GRID.y + ENTRY_TOP as i32 * 25;
        (names.iter())
            .map(|name| (frame.rects_of(name).iter()).any(|rect| rect.y >= top))
            .collect()
    }

    const HOME_NAMES: [&str; 4] = ["notes/", "projects/", "prose/", "x.txt"];

    #[test]
    fn nothing_typed_shows_the_current_folder() {
        let home = home("pick-view-none");
        let frame = after_typing(&home, "notes", &[], "");
        assert_eq!(
            entries_shown(&frame, &["a.pdf", "b.txt", "sub/"]),
            [true; 3]
        );
        assert_eq!(entries_shown(&frame, &HOME_NAMES), [false; 4]);
    }

    #[test]
    fn a_tilde_and_a_slash_show_the_home_folder() {
        let home = home("pick-view-tilde");
        let frame = after_typing(&home, "notes", &[], "~/");
        assert_eq!(entries_shown(&frame, &HOME_NAMES), [true; 4]);
        assert_eq!(entries_shown(&frame, &["a.pdf"]), [false]);
    }

    #[test]
    fn the_part_after_the_slash_filters_the_folder_it_points_into() {
        let home = home("pick-view-prefix");
        let frame = after_typing(&home, "notes", &[], "~/pro");
        let shown = entries_shown(&frame, &HOME_NAMES);
        assert_eq!(shown, [false, true, true, false]);
        assert!(frame.shows("pro"));
    }

    #[test]
    fn an_ls_filter_holds_in_the_folder_a_path_points_into() {
        let home = home("pick-view-ls");
        let frame = after_typing(&home, "", &["ls *.pdf"], "notes/");
        assert_eq!(entries_shown(&frame, &["a.pdf", "b.txt"]), [true, false]);
    }

    #[test]
    fn a_folder_that_does_not_exist_shows_no_such_folder() {
        let home = home("pick-view-missing");
        let frame = after_typing(&home, "notes", &[], "cd ~/nope/");
        assert!(frame.shows("no such folder"));
    }

    #[test]
    fn a_word_that_is_no_commands_argument_leaves_the_current_folder_in_view() {
        let home = home("pick-view-other");
        let frame = after_typing(&home, "notes", &[], "rm ~/");
        assert_eq!(entries_shown(&frame, &["a.pdf"]), [true]);
    }

    #[test]
    fn the_entry_under_the_pointer_turns_to_the_accent() {
        let dir = fixture("pick-hover");
        let palette = crate::theme::Palette::default();
        let steps = vec![
            vec![test::move_to(cell(25, ENTRY_TOP))],
            vec![test::move_to(cell(3, ENTRY_TOP))],
        ];
        let (frames, _) = pick(&dir, PickMode::Open, None, steps);

        // the four entries fit on one row, at columns 0, 23, 46 and 69
        assert_eq!(color_of(&frames[1], "a.pdf"), palette.accent);
        assert_eq!(color_of(&frames[1], "b.pdf"), palette.foreground);
        assert_eq!(color_of(&frames[2], "drafts/"), palette.accent);
        assert_eq!(color_of(&frames[2], "a.pdf"), palette.foreground);
    }

    #[test]
    fn the_pointer_and_the_tab_candidate_are_lit_at_once() {
        let dir = fixture("pick-hover-tab");
        let palette = crate::theme::Palette::default();
        let steps = vec![
            typed("n"),
            press(Key::Tab),
            vec![test::move_to(cell(3, ENTRY_TOP))],
        ];
        let (frames, _) = pick(&dir, PickMode::Open, None, steps);
        let frame = &frames[3];
        assert!(frame.shows("notes.txt "));
        assert_eq!(color_of(frame, "notes.txt"), palette.accent);
        assert_eq!(color_of(frame, "drafts/"), palette.accent);
        assert_eq!(color_of(frame, "a.pdf"), palette.foreground);
    }

    /// The rectangle of the text `shown` drawn on `row` of the grid.
    fn on_row(frame: &Frame, shown: &str, row: usize) -> Option<Rect> {
        let y = GRID.y + row as i32 * 25;
        frame.rects_of(shown).into_iter().find(|rect| rect.y == y)
    }

    /// The texts drawn on `row` of the grid, left to right, each with
    /// its left edge and colour.
    fn texts_on_row(frame: &Frame, row: usize) -> Vec<(i32, String, Rgba)> {
        let y = GRID.y + row as i32 * 25;
        let mut found: Vec<(i32, String, Rgba)> = (frame.scene.shapes.iter())
            .filter_map(|shape| match shape {
                Shape::Text {
                    text, color, at, ..
                } if at.y == y => Some((at.x, text.clone(), *color)),
                _ => None,
            })
            .collect();
        found.sort_by_key(|(x, ..)| *x);
        found
    }

    /// The text of the bar's row, its pieces joined.
    fn bar_text(frame: &Frame) -> String {
        (texts_on_row(frame, BAR_ROW).into_iter())
            .map(|(_, text, _)| text)
            .collect()
    }

    fn wheel(at: (f64, f64), rows: f64) -> Vec<Event> {
        vec![Event::Scroll {
            at,
            rows,
            columns: 0.0,
        }]
    }

    /// A folder `here` in a scratch folder holding `x1`, and the scratch
    /// folder's name.
    fn here(name: &str) -> (PathBuf, String) {
        let dir = scratch_dir(name);
        fs::write(dir.join("x1"), "").unwrap();
        let here = dir.join("here");
        fs::create_dir(&here).unwrap();
        let parent = dir.file_name().unwrap().to_string_lossy().into_owned();
        (here, parent)
    }

    #[test]
    fn the_path_sits_on_top_as_plain_text_with_the_current_folder_in_the_accent() {
        let (here, _) = here("pick-collapsed");
        let (frames, _) = pick(&here, PickMode::Open, None, vec![]);
        let palette = crate::theme::Palette::default();
        let row = texts_on_row(&frames[0], BAR_ROW);
        let plain = format!("{}/", here.parent().unwrap().display());
        assert_eq!(row[0], (GRID.x, plain.clone(), palette.light_foreground));
        let after = GRID.x + columns(&plain) as i32 * 12;
        assert_eq!(row[1], (after, "here".to_string(), palette.accent));
        assert_eq!(row.len(), 2);
        assert!(!frames[0].shows("x1"));
    }

    #[test]
    fn a_rule_runs_under_the_path_whether_the_bar_is_open_or_not() {
        let (here, _) = here("pick-rule");
        let (frames, _) = pick(&here, PickMode::Open, None, vec![click_bar(), vec![]]);
        let border = crate::theme::Palette::default().border;
        let rule = |frame: &Frame| {
            (frame.scene.shapes.iter()).any(|shape| {
                matches!(shape, Shape::Rect { rect, color } if *color == border
                    && rect.x == GRID.x && rect.width == 80 * 12
                    && rect.y == GRID.y + RULE_ROW as i32 * 25 + 12)
            })
        };
        assert!(rule(&frames[0]));
        assert!(frames[2].shows("x1"));
        assert!(rule(&frames[2]));
    }

    /// A folder `here` four folders of 20 letters under a scratch folder,
    /// so its path does not fit 80 cells.
    fn deep(name: &str) -> PathBuf {
        let dir = scratch_dir(name);
        let here = ["a", "b", "c"]
            .iter()
            .fold(dir, |at, letter| at.join(letter.repeat(20)))
            .join("here");
        fs::create_dir_all(&here).unwrap();
        here
    }

    #[test]
    fn a_long_path_drops_the_folders_after_the_root_and_the_wheel_scrolls_it_sideways() {
        let here = deep("pick-wheel");
        let (a, b, c) = ("a".repeat(20), "b".repeat(20), "c".repeat(20));
        let parent = here.ancestors().nth(4).unwrap();
        let scratch = parent.file_name().unwrap().to_string_lossy().into_owned();
        let on = cell(5, BAR_ROW);
        let steps = vec![
            wheel(on, -1.0),
            wheel(on, -1.0),
            wheel(on, -5.0),
            wheel(on, 1.0),
        ];
        let (frames, _) = pick(&here, PickMode::Open, None, steps);

        // tmp and the scratch folder drop out
        assert_eq!(bar_text(&frames[0]), format!("/…/{a}/{b}/{c}/here"));

        // each notch back shows one of them again, and the current
        // folder gives way at the far end
        let back_one = format!("/…/{scratch}/{a}/{b}/…");
        assert_eq!(bar_text(&frames[1]), back_one);
        assert!(bar_text(&frames[2]).starts_with(&format!("/tmp/{scratch}/")));
        assert_eq!(bar_text(&frames[3]), bar_text(&frames[2]));
        assert_eq!(bar_text(&frames[4]), back_one);
    }

    #[test]
    fn the_open_bar_puts_each_folder_in_a_slot_of_ten_cells_and_cuts_a_long_name() {
        let (here, parent) = here("pick-slots");
        let (frames, _) = pick(&here, PickMode::Open, None, vec![click_bar(), vec![]]);
        let palette = crate::theme::Palette::default();
        let row = texts_on_row(&frames[2], BAR_ROW);
        let at = |text: &str| {
            (row.iter())
                .filter(|(_, shown, _)| shown == text)
                .map(|(x, _, color)| ((x - GRID.x) / 12, *color))
                .collect::<Vec<_>>()
        };
        let cut = fit(&parent, NAME);
        assert_eq!(cut, "una-fo…");

        // /, tmp, the scratch folder and here start at 0, 10, 20 and
        // 30, each name after its icon, and a / ends each but the root
        // and the last
        let light = palette.light_foreground;
        assert_eq!(at("tmp"), [(12, light)]);
        assert_eq!(at(&cut), [(22, light)]);
        assert_eq!(at("here"), [(32, palette.accent)]);
        let muted = palette.muted;
        assert_eq!(at("/"), [(0, light), (19, muted), (29, muted)]);
    }

    #[test]
    fn resting_the_pointer_on_a_cut_name_shows_it_whole_in_a_tooltip() {
        let (here, parent) = here("pick-tooltip");
        let mut steps = vec![click_bar(), vec![test::move_to(cell(23, BAR_ROW))]];
        steps.extend(vec![Vec::new(); 7]);
        let (frames, _) = pick(&here, PickMode::Open, None, steps);
        assert!(!frames[2].shows(&parent));
        assert!(frames[9].shows(&parent));
    }

    #[test]
    fn while_the_bar_is_collapsed_only_the_click_that_opens_it_does_anything() {
        let (here, _) = here("pick-collapsed-click");

        // where x1 shows once the bar is open, the shell takes nothing
        let (frames, _) = pick(&here, PickMode::Open, None, vec![click_bar(), vec![]]);
        let x1 = on_row(&frames[2], "x1", PROMPT_ROW + 1).unwrap();
        let at = (x1.x as f64 + 6.0, x1.y as f64 + 12.0);
        let (frames, answers) = pick(&here, PickMode::Open, None, vec![click(at, 1), vec![]]);
        assert!(!frames[2].shows("x1"));
        assert!(answers.is_empty());

        // a click on the path opens the bar and runs no cd
        let steps = vec![click(cell(3, BAR_ROW), 1), vec![]];
        let (frames, _) = pick(&here, PickMode::Open, None, steps);
        assert!(frames[2].shows("x1"));
        assert!(on_row(&frames[2], "here", BAR_ROW).is_some());
    }

    #[test]
    fn each_list_hangs_under_its_slot_with_the_next_folder_brighter() {
        let home = home("pick-lists");
        let start = home.join("notes");
        let steps = vec![
            Vec::new(),
            click_bar(),
            Vec::new(),
            vec![test::move_to(cell(13, PROMPT_ROW + 1))],
        ];
        let (frames, _) = pick_in(&start, Some(&home), PickMode::Open, None, steps);
        let palette = crate::theme::Palette::default();
        let names = |frame: &Frame, row: usize| {
            (texts_on_row(frame, row).into_iter())
                .map(|(x, text, color)| ((x - GRID.x) / 12, text, color))
                .filter(|(_, text, _)| text.chars().count() > 1)
                .collect::<Vec<_>>()
        };

        // ~ lists notes, brighter, then projects cut to 7 cells; notes,
        // the current folder, lists its own contents
        let (light, bright) = (palette.light_foreground, palette.foreground);
        let first = names(&frames[3], PROMPT_ROW);
        assert_eq!(
            first,
            [(2, "notes".into(), bright), (12, "sub".into(), light)]
        );
        let second = names(&frames[3], PROMPT_ROW + 1);
        assert_eq!(
            second,
            [(2, "projec…".into(), light), (12, "a.pdf".into(), light)]
        );

        // the name under the pointer turns to the accent, with no fill
        let second = names(&frames[4], PROMPT_ROW + 1);
        assert_eq!(second[1], (12, "a.pdf".into(), palette.accent));
        let filled = (frames[4].scene.shapes.iter()).any(|shape| {
            matches!(shape, Shape::Rect { rect, color } | Shape::Rounded { rect, fill: color, .. }
                if *color == palette.accent && rect.y == GRID.y + (PROMPT_ROW as i32 + 1) * 25)
        });
        assert!(!filled);

        // lists this short show no scroll bar
        assert!(!list_bar(&frames[3], 9) && !list_bar(&frames[3], 19));
    }

    /// Whether the list under the slot at `column` shows a scroll bar's
    /// thumb.
    fn list_bar(frame: &Frame, column: i32) -> bool {
        let muted = crate::theme::Palette::default().muted;
        (frame.scene.shapes.iter()).any(|shape| match shape {
            Shape::Rounded { rect, fill, .. } => *fill == muted && rect.x == GRID.x + column * 12,
            _ => false,
        })
    }

    #[test]
    fn the_wheel_over_a_list_scrolls_that_list_alone() {
        let home = scratch_dir("pick-list-wheel");
        let many = home.join("many");
        fs::create_dir(&many).unwrap();
        for i in 0..20 {
            fs::write(many.join(format!("f{i:02}.txt")), "").unwrap();
            fs::write(home.join(format!("r{i:02}.txt")), "").unwrap();
        }
        let steps = vec![
            Vec::new(),
            click_bar(),
            Vec::new(),
            wheel(cell(13, PROMPT_ROW + 2), 1.0),
        ];
        let (frames, _) = pick_in(&many, Some(&home), PickMode::Open, None, steps);
        let first = |frame: &Frame, column: usize| {
            (texts_on_row(frame, PROMPT_ROW).into_iter())
                .find(|(x, ..)| *x == GRID.x + column as i32 * 12)
                .map(|(_, text, _)| text)
                .unwrap()
        };
        assert_eq!(first(&frames[3], 2), "many");
        assert_eq!(first(&frames[3], 12), "f00.txt");

        // a notch is 3 rows
        assert_eq!(first(&frames[4], 12), "f03.txt");
        assert_eq!(first(&frames[4], 2), "many");

        // both lists overflow their 6 rows, so both show a scroll bar
        assert!(list_bar(&frames[4], 9) && list_bar(&frames[4], 19));
    }

    #[test]
    fn the_open_lists_cover_the_shell_and_the_entries_down_to_half_the_box() {
        let (here, _) = here("pick-cover");
        for name in ["f1.txt", "f2.txt", "f3.txt", "f4.txt"] {
            fs::write(here.join(name), "").unwrap();
        }

        // f4.txt lies right of the 4 lists, on the band alone
        let (frames, _) = pick(&here, PickMode::Open, None, vec![]);
        let f4 = on_row(&frames[0], "f4.txt", ENTRY_TOP).unwrap();
        assert!(f4.x > GRID.x + 40 * 12);
        let at = (f4.x as f64 + 6.0, f4.y as f64 + 12.0);
        let steps = vec![click_bar(), Vec::new(), click(at, 900), Vec::new()];
        let (frames, answers) = pick(&here, PickMode::Open, None, steps);

        // the lists lie on a band of the box's fill from the prompt's row
        // down to row 12 of 24, drawn after the prompt and the entries
        let fill = crate::theme::Palette::default().dark_background;
        let shapes = &frames[2].scene.shapes;
        let band = (shapes.iter()).position(|shape| {
            matches!(shape, Shape::Rect { rect, color } if *color == fill
                && rect.y == GRID.y + PROMPT_ROW as i32 * 25
                && rect.bottom() == GRID.y + 12 * 25
                && rect.x <= GRID.x && rect.right() >= GRID.x + 80 * 12)
        });
        let drawn = |shown: &str, row: usize| {
            (shapes.iter()).position(|shape| {
                matches!(shape, Shape::Text { text, at, .. } if text == shown
                    && at.y == GRID.y + row as i32 * 25)
            })
        };
        assert!(band.unwrap() > drawn(PROMPT, PROMPT_ROW).unwrap());
        assert!(band.unwrap() > drawn("f4.txt", ENTRY_TOP).unwrap());

        // the band takes the click meant for the entry it covers
        assert!(answers.is_empty());
    }

    #[test]
    fn the_lists_slide_down_over_eighty_milliseconds() {
        let (here, _) = here("pick-slide");
        let steps = vec![
            (0, vec![]),
            (10, click_bar()),
            (50, vec![]),
            (90, vec![]),
            (130, vec![]),
            (300, vec![]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            let request = PickFile {
                title: "Pick",
                mode: PickMode::Open,
                start: &here,
                line: "",
            };
            let id = ui.id("picker");
            ui.pick_file(id, &request);
        });
        let fill = crate::theme::Palette::default().dark_background;
        let band = |frame: &Frame| {
            (frame.scene.shapes.iter())
                .find_map(|shape| match shape {
                    Shape::Rect { rect, color }
                        if *color == fill && rect.y == GRID.y + PROMPT_ROW as i32 * 25 =>
                    {
                        Some(rect.height)
                    }
                    _ => None,
                })
                .unwrap_or(0)
        };
        let heights: Vec<i32> = frames.iter().map(band).collect();
        // half the box's 24 rows, less the bar's and the rule's
        let full = 10 * 25;
        assert!(
            heights.windows(2).all(|pair| pair[0] <= pair[1]),
            "{heights:?}"
        );
        assert!(heights.iter().any(|&height| height > 0 && height < full));
        assert_eq!(heights[5], full);
    }

    #[test]
    fn the_ellipsis_slot_lists_the_folders_that_dropped_out() {
        let dir = scratch_dir("pick-dropped");
        let here = dir.join("a/b/c/d/e/f/g");
        fs::create_dir_all(&here).unwrap();
        let (frames, _) = pick(&here, PickMode::Open, None, vec![click_bar(), vec![]]);
        let frame = &frames[2];

        // /, tmp, the scratch folder, a to g: 10 folders in 8 slots, so
        // tmp, the scratch folder and a share the second
        let row = bar_text(frame);
        assert!(row.starts_with("/…/󰉋b/"), "{row}");
        let column = |row: usize| {
            (texts_on_row(frame, PROMPT_ROW + row).into_iter())
                .find(|(x, ..)| *x == GRID.x + 12 * 12)
                .map(|(_, text, _)| text)
        };
        assert_eq!(column(0).as_deref(), Some("tmp"));
        assert_eq!(column(1).as_deref(), Some("una-fo…"));
        assert_eq!(column(2).as_deref(), Some("a"));
    }

    #[test]
    fn a_click_in_a_list_cds_or_chooses_and_closes_the_bar() {
        let home = home("pick-list-click");
        let start = home.join("notes");
        let steps = vec![
            Vec::new(),
            click_bar(),
            Vec::new(),
            click(cell(3, PROMPT_ROW + 1), 900),
            Vec::new(),
        ];
        let (frames, _) = pick_in(&start, Some(&home), PickMode::Open, None, steps);
        assert_eq!(bar_text(&frames[5]), "~/projects");
        assert!(!frames[5].shows("projec…"));

        let steps = vec![
            Vec::new(),
            click_bar(),
            Vec::new(),
            click(cell(13, PROMPT_ROW + 1), 900),
        ];
        let (_, answers) = pick_in(&start, Some(&home), PickMode::Open, None, steps);
        assert_eq!(answers, chosen(&[start.join("a.pdf")]));
    }

    #[test]
    fn escape_folds_the_open_bar_and_a_second_escape_cancels() {
        let (here, _) = here("pick-escape-bar");
        let steps = vec![click_bar(), Vec::new(), press(Key::Escape), Vec::new()];
        let (frames, answers) = pick(&here, PickMode::Open, None, steps);
        assert!(frames[2].shows("x1"));
        assert!(!frames[4].shows("x1"));
        assert!(answers.is_empty());

        let steps = vec![click_bar(), press(Key::Escape), press(Key::Escape)];
        let (_, answers) = pick(&here, PickMode::Open, None, steps);
        assert_eq!(answers, [Picked::Cancelled]);
    }

    #[test]
    fn the_bar_collapses_on_a_second_click_and_after_any_command() {
        let (here, _) = here("pick-collapse");
        let steps = vec![
            click_bar(),
            Vec::new(),
            click(cell(79, BAR_ROW), 900),
            Vec::new(),
        ];
        let (frames, _) = pick(&here, PickMode::Open, None, steps);
        assert!(frames[2].shows("x1"));
        assert!(!frames[4].shows("x1"));

        // a second click on a slot closes it too
        let steps = vec![
            click_bar(),
            Vec::new(),
            click(cell(12, BAR_ROW), 900),
            Vec::new(),
        ];
        let (frames, _) = pick(&here, PickMode::Open, None, steps);
        assert!(!frames[4].shows("x1"));

        let steps = vec![
            click_bar(),
            Vec::new(),
            typed("ls"),
            press(Key::Enter),
            Vec::new(),
        ];
        let (frames, _) = pick(&here, PickMode::Open, None, steps);
        assert!(frames[2].shows("x1"));
        assert!(!frames[5].shows("x1"));
    }

    #[test]
    fn the_path_follows_what_is_typed_with_the_folder_in_view_in_the_accent() {
        let home = home("pick-view-bar");
        let accent = crate::theme::Palette::default().accent;
        let steps = vec![Vec::new(), typed("cd ~/proj"), press(Key::Tab), Vec::new()];
        let start = home.join("notes");
        let (frames, _) = pick_in(&start, Some(home.as_path()), PickMode::Open, None, steps);
        let frame = &frames[4];
        assert!(frame.shows("cd ~/projects/"));
        assert_eq!(entries_shown(frame, &["p.txt"]), [true]);
        let row = texts_on_row(frame, BAR_ROW);
        assert_eq!(row[1].1, "projects");
        assert_eq!(row[1].2, accent);

        let frame = after_typing(&home, "notes/sub", &[], "cd ../");
        assert_eq!(entries_shown(&frame, &["a.pdf", "sub/"]), [true, true]);
        assert_eq!(bar_text(&frame), "~/notes");
        assert_eq!(texts_on_row(&frame, BAR_ROW)[1].2, accent);
    }

    #[test]
    fn the_prompt_is_a_bare_mark_and_a_cross_after_a_failed_command() {
        let dir = fixture("pick-prompt");
        let steps = vec![typed("cd nope"), press(Key::Enter), typed("l")];
        let (frames, _) = pick(&dir, PickMode::Open, None, steps);
        let palette = crate::theme::Palette::default();
        let first = |frame: &Frame| texts_on_row(frame, PROMPT_ROW).remove(0);
        assert_eq!(first(&frames[0]), (GRID.x, PROMPT.into(), palette.cyan));
        assert_eq!(first(&frames[2]), (GRID.x, FAILED.into(), palette.cyan));
        assert_eq!(first(&frames[3]), (GRID.x, FAILED.into(), palette.cyan));
        let line = on_row(&frames[3], "l", PROMPT_ROW).unwrap();
        assert_eq!(line.x, GRID.x + 2 * 12);
    }

    #[test]
    fn an_error_shows_dim_on_the_message_line_until_the_next_key() {
        let dir = fixture("pick-error");
        let steps = vec![typed("ls *.pdf"), press(Key::Enter)];
        let steps = [steps, vec![typed("cd nope"), press(Key::Enter), typed("l")]].concat();
        let (frames, _) = pick(&dir, PickMode::Open, None, steps);
        let palette = crate::theme::Palette::default();
        let message = |frame: &Frame| texts_on_row(frame, MESSAGE_ROW);
        let error = "cd: no such folder: nope".to_string();
        assert_eq!(message(&frames[4]), [(GRID.x, error, palette.muted)]);

        // the next key brings back the filters
        let header: Vec<String> = (message(&frames[5]).into_iter())
            .map(|(_, text, _)| text)
            .collect();
        assert_eq!(header, ["ls", "*.pdf", "typed", "l"]);
    }
}
