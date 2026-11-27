use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::time::SystemTime;

use super::overlay::SCRIM;
use super::{Id, Layer, Length, Look, Spec, Style, Ui, hash};
use crate::folder::Entry;
use crate::grid::{Point, Rect, Size};
use crate::input::Cursor;
use crate::picker::{
    AGE, Columns, ICON, ITEM, Item, ItemKind, LISTED, Mode, NODE, Node, NodeKind, PickFile, Picked,
    SIZE, age_text, ancestors, header, list, prompt_name, shown, size_text, spread, tree,
};
use crate::scene::Face;
use crate::text::{columns, fit};
use crate::theme::Rgba;

mod picking;

pub(super) use picking::Picking;
use picking::{Click, Said};

/// The box's grid, in cells of the menu face, before it shrinks to fit
/// the window.
const COLUMNS: usize = 80;
const ROWS: usize = 24;

/// The tree's row, at the top of the box.
const TREE_ROW: usize = 0;

/// The rows the tree's lists take under its row while it is open: up
/// to three names and a count.
const LIST_ROWS: usize = LISTED + 1;

/// The shell's first row, after the tree's row and a blank row.
const SHELL_TOP: usize = TREE_ROW + 2;

/// The scrollback's rows, with the line being typed on the last.
const SHELL_ROWS: usize = 5;

/// The row of the filters, after the shell and a blank row.
const HEADER_ROW: usize = SHELL_TOP + SHELL_ROWS + 1;

/// How long the tree takes to slide to a new layout.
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
    track: Rgba,
}

/// The border a tree node draws.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Border {
    None,

    /// The current folder, while another is previewed.
    Dim,

    /// The folder the entries show.
    Accent,
}

/// One node of the tree as laid out, with its list.
#[derive(Clone, PartialEq, Debug)]
pub(super) struct Drawn {
    /// The folder the node stands for, or an empty path for `… (N)`.
    key: PathBuf,
    node: Node,

    /// The node's left edge, in pixels from the grid's left.
    left: i32,
    border: Border,

    /// The list's items, each with its row under the tree's row and
    /// what a click on it does.
    items: Vec<(Item, usize, Click)>,
    click: Click,
}

/// The tree as it slides from one layout to the next.
#[derive(Default)]
pub(super) struct Slide {
    /// The layout the tree slides to.
    to: Vec<Drawn>,

    /// Where each node of `to` that was in the layout before starts from.
    from: HashMap<PathBuf, i32>,

    /// The nodes of `to` whose lists did not change.
    steady: HashSet<PathBuf>,

    /// What the layout before had that `to` lacks or changed, fading out.
    gone: Vec<Drawn>,

    /// How far the slide has gone, from 0 to 1.
    progress: f32,
    generation: u64,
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

/// `color` with its opacity scaled by `alpha`.
fn faded([red, green, blue, opacity]: Rgba, alpha: f32) -> Rgba {
    [red, green, blue, opacity * alpha]
}

fn lerp(from: i32, to: i32, progress: f32) -> i32 {
    from + ((to - from) as f32 * progress).round() as i32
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
            track: palette.background,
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
                    ui.picker_tree(picking, grid, colors, &mut clicks);
                    ui.picker_shell(id, picking, grid, colors);
                    ui.picker_entries(id, picking, grid, colors, &mut clicks);

                    // last, so the lists cover the shell and take its clicks
                    ui.tree_lists(picking, grid, colors, fill, &mut clicks);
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

    /// A filled rectangle, for the tree's lines, the caret and the
    /// scroll bar.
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

    /// The scrollback, then the line being typed with its caret.
    fn picker_shell(&mut self, id: Id, picking: &Picking, grid: Grid, colors: Colors) {
        let shown = picking.said.len().min(SHELL_ROWS - 1);
        let first = picking.said.len() - shown;

        // the line being typed keeps the shell's last row, where the
        // tree's lists never reach
        let live = SHELL_TOP + SHELL_ROWS - 1;
        for (index, said) in picking.said[first..].iter().enumerate() {
            let row = live - shown + index;
            match said {
                Said::Command {
                    prompt,
                    failed,
                    text,
                } => {
                    let start = self.prompt(row, prompt, *failed, grid, colors.light, colors);
                    let at = grid.at(start, row);
                    self.cell_text(at, grid.columns - start, text, Face::Menu, colors.light);
                }
                Said::Error(text) => self.cell_text(
                    grid.at(0, row),
                    grid.columns,
                    text,
                    Face::Menu,
                    colors.muted,
                ),
                Said::Asked(text) => self.cell_text(
                    grid.at(0, row),
                    grid.columns,
                    text,
                    Face::Menu,
                    colors.light,
                ),
            }
        }
        self.live_line(id, picking, live, grid, colors);
    }

    /// A prompt on `row`: the folder's name and its mark. Returns the
    /// column the command starts at.
    fn prompt(
        &mut self,
        row: usize,
        name: &str,
        failed: bool,
        grid: Grid,
        color: Rgba,
        colors: Colors,
    ) -> usize {
        let width = columns(name);
        self.cell_text(grid.at(0, row), width, name, Face::Menu, color);
        let mark = if failed { FAILED } else { PROMPT };
        self.cell_text(
            grid.at(width + 1, row),
            1,
            mark,
            Face::MenuBold,
            colors.cyan,
        );
        (width + 3).min(grid.columns)
    }

    /// The line being typed, or the open confirmation, on `row`, scrolled
    /// to keep the caret in view.
    fn live_line(&mut self, id: Id, picking: &Picking, row: usize, grid: Grid, colors: Colors) {
        let composing = self.composing(id).unwrap_or_default().to_string();
        let (start, text, caret) = match &picking.confirm {
            Some(confirm) => {
                let question = format!("{} ", confirm.question(picking.home.as_deref()));
                let caret = question.len();
                (0, question, caret)
            }
            None => {
                let home = picking.home.as_deref();
                let name = prompt_name(&picking.current, home);
                let fg = colors.foreground;
                let start = self.prompt(row, &name, picking.failed, grid, fg, colors);
                let line = &picking.line;
                let text = [
                    &line.text[..line.caret],
                    &composing,
                    &line.text[line.caret..],
                ];
                (start, text.concat(), line.caret + composing.len())
            }
        };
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
        if picking.line.mode == Mode::Normal && picking.confirm.is_none() {
            self.leaf(Spec {
                width: Length::Px(cell.width),
                height: Length::Px(cell.height),
                float: Some(at),
                look: Look {
                    border: Some(colors.accent),
                    ..Look::default()
                },
                ..Spec::default()
            });
        } else {
            self.fill_rect(caret_rect, colors.accent, 0);
        }
    }

    /// The tree's row of folders from the root to the folder the entries
    /// show, sliding to a new layout when it changes. The row takes a
    /// click as a whole to open or close the lists, and while they are
    /// open each node takes its own.
    fn picker_tree(
        &mut self,
        picking: &mut Picking,
        grid: Grid,
        colors: Colors,
        clicks: &mut Vec<Click>,
    ) {
        let layout = tree_layout(picking, grid);
        let slide = &mut picking.slide;
        let mut started = false;
        if layout != slide.to {
            if !slide.to.is_empty() {
                let shown = |drawn: &Drawn| {
                    let from = slide.from.get(&drawn.key).copied().unwrap_or(drawn.left);
                    lerp(from, drawn.left, slide.progress)
                };
                let from: HashMap<PathBuf, i32> = (slide.to.iter())
                    .map(|drawn| (drawn.key.clone(), shown(drawn)))
                    .collect();
                let after = |drawn: &Drawn| layout.iter().find(|new| new.key == drawn.key);
                slide.steady = (slide.to.iter())
                    .filter(|old| after(old).is_some_and(|new| new.items == old.items))
                    .map(|old| old.key.clone())
                    .collect();
                slide.gone = (slide.to.iter())
                    .filter(|old| !slide.steady.contains(&old.key))
                    .map(|old| Drawn {
                        left: from[&old.key],
                        ..old.clone()
                    })
                    .collect();
                slide.from = from;
                slide.generation += 1;
                started = true;
            }
            slide.to = layout;
        }
        let id = Id(hash(picking.id.0, ("slide", slide.generation)).max(1));
        if started {
            self.animate_over(id, 0.0, SLIDE_MS);
        }
        let progress = self.animate_over(id, 1.0, SLIDE_MS);
        let slide = &mut picking.slide;
        slide.progress = progress;

        let cell = grid.cell;
        let row = Spec {
            id: self.id("tree row"),
            width: Length::Px(grid.columns as i32 * cell.width),
            height: Length::Px(cell.height),
            float: Some(grid.at(0, TREE_ROW)),
            click: true,
            cursor: Some(Cursor::Pointer),
            ..Spec::default()
        };
        let open = picking.tree_open;
        let fading = progress < 1.0;
        let lefts = slide_lefts(slide);
        let to = slide.to.clone();
        let slide = &picking.slide;

        // the nodes sit inside the row, so a click on a node that takes
        // none goes to the row
        let mut nodes = Vec::new();
        let signal = self.group(row, |ui| {
            let middle = cell.height / 2;
            let path_line = (3 * ui.scale as i32 / 240).max(1);
            let width = NODE as i32 * cell.width;
            for pair in lefts.windows(2) {
                let line = Rect {
                    x: pair[0] + width + cell.width / 2,
                    y: middle - path_line / 2,
                    width: pair[1] - pair[0] - width - cell.width,
                    height: path_line,
                };
                ui.fill_rect(line, colors.light, 0);
            }
            for (index, drawn) in to.iter().enumerate() {
                let known = slide.from.contains_key(&drawn.key);
                let alpha = if fading && !known { progress } else { 1.0 };
                ui.keyed(("node", &drawn.key), |ui| {
                    let at = lefts[index];
                    nodes.extend(ui.tree_node(drawn, at, alpha, open, grid, colors));
                });
            }
            if !fading {
                return;
            }
            for drawn in &slide.gone {
                if to.iter().any(|new| new.key == drawn.key) {
                    continue;
                }
                ui.keyed(("gone", &drawn.key), |ui| {
                    let alpha = 1.0 - progress;
                    ui.tree_node(drawn, drawn.left, alpha, false, grid, colors);
                });
            }
        });
        clicks.extend(nodes);
        if signal.clicked {
            clicks.push(Click::Tree);
        }
    }

    /// The tree's lists, sliding down under its row over the shell while
    /// it opens and back up while it closes, on the box's `fill` so the
    /// shell does not show through.
    fn tree_lists(
        &mut self,
        picking: &Picking,
        grid: Grid,
        colors: Colors,
        fill: Rgba,
        clicks: &mut Vec<Click>,
    ) {
        let id = Id(hash(picking.id.0, "tree open").max(1));
        let target = if picking.tree_open { 1.0 } else { 0.0 };
        let open = self.animate_over(id, target, SLIDE_MS);
        if open == 0.0 {
            return;
        }
        let cell = grid.cell;
        let band = LIST_ROWS as i32 * cell.height;
        let height = (band as f32 * open).round() as i32;
        let clickable = picking.tree_open;
        let slide = &picking.slide;
        let (progress, fading) = (slide.progress, slide.progress < 1.0);
        let lefts = slide_lefts(slide);
        let spec = Spec {
            width: Length::Px(grid.columns as i32 * cell.width),
            height: Length::Px(height),
            float: Some(grid.at(0, TREE_ROW + 1)),
            clip: true,
            look: Look {
                fill: Some(fill),
                ..Look::default()
            },
            ..Spec::default()
        };
        let inner = Spec {
            width: Length::Px(grid.columns as i32 * cell.width),
            height: Length::Px(band),
            float: Some(Point {
                x: 0,
                y: height - band,
            }),
            ..Spec::default()
        };
        self.group(spec, |ui| {
            ui.group(inner, |ui| {
                for (index, drawn) in slide.to.iter().enumerate() {
                    let steady = slide.steady.contains(&drawn.key);
                    let alpha = if fading && !steady { progress } else { 1.0 };
                    let shift = lefts[index] - drawn.left;
                    ui.keyed(("list", &drawn.key), |ui| {
                        let mut taken = Vec::new();
                        ui.tree_list(drawn, shift, alpha, grid, colors, &mut taken);
                        if clickable {
                            clicks.extend(taken);
                        }
                    });
                }
                if fading {
                    for drawn in &slide.gone {
                        let shift = drawn.left - drawn.node.column as i32 * cell.width;
                        ui.keyed(("gone list", &drawn.key), |ui| {
                            let alpha = 1.0 - progress;
                            ui.tree_list(drawn, shift, alpha, grid, colors, &mut Vec::new());
                        });
                    }
                }
            });
        });
    }

    /// One node of the tree's row with its left edge at `left`. While
    /// the tree is `open`, it takes clicks and shows its whole name in a
    /// tooltip when the name is cut. Returns what a click on it does.
    fn tree_node(
        &mut self,
        drawn: &Drawn,
        left: i32,
        alpha: f32,
        open: bool,
        grid: Grid,
        colors: Colors,
    ) -> Option<Click> {
        let (node, cell) = (&drawn.node, grid.cell);
        let id = if open { self.id("node") } else { Id::NONE };
        let hovered = open && self.route.hovered(id);
        let lit = hovered || drawn.border == Border::Accent;
        let has_icon = node.kind != NodeKind::Collapsed && node.path.start > 0;
        let room = if has_icon { ITEM } else { NODE };
        let face = match node.kind {
            NodeKind::Root | NodeKind::Current => Face::MenuBold,
            _ => Face::Menu,
        };
        let (icon, name) = match (node.kind, lit) {
            (NodeKind::Collapsed, false) => (colors.muted, colors.muted),
            (_, true) => (colors.accent, colors.accent),
            (_, false) => (colors.light, colors.foreground),
        };
        let border = match (drawn.border, node.kind) {
            (Border::Accent, _) => Some(colors.accent),
            (Border::Dim, _) | (_, NodeKind::Collapsed) => Some(colors.muted),
            (Border::None, _) => None,
        };
        let half = cell.width / 2;
        let spec = Spec {
            id,
            width: Length::Px(NODE as i32 * cell.width + cell.width),
            height: Length::Px(cell.height),
            float: Some(Point {
                x: left - half,
                y: 0,
            }),
            radius: Style::large(&self.palette).px(self, 6),
            look: Look {
                border: border.map(|border| faded(border, alpha)),
                ..Look::default()
            },
            click: open,
            cursor: open.then_some(Cursor::Pointer),
            ..Spec::default()
        };
        let text = fit(&node.text, room);
        let signal = self.group(spec, |ui| {
            let mut x = half;
            if has_icon {
                let at = Point { x, y: 0 };
                let icon_color = faded(icon, alpha);
                ui.cell_text(at, 1, &FOLDER_ICON.to_string(), Face::Menu, icon_color);
                x += ICON as i32 * cell.width;
            }
            let at = Point { x, y: 0 };
            ui.cell_text(at, columns(&text), &text, face, faded(name, alpha));
        });
        if text != node.text {
            self.tooltip(signal, &node.text);
        }
        signal.clicked.then(|| drawn.click.clone())
    }

    /// A node's list from the top of its parent, moved `shift` pixels
    /// from where its layout put it: a line down from under the node's
    /// first cell, a tick into each item of the first column, and the
    /// items, each cut to `ITEM` cells.
    fn tree_list(
        &mut self,
        drawn: &Drawn,
        shift: i32,
        alpha: f32,
        grid: Grid,
        colors: Colors,
        clicks: &mut Vec<Click>,
    ) {
        let (items, cell) = (&drawn.items, grid.cell);
        let thin = (self.scale as i32 / 120).max(1);
        let column = drawn.node.column;
        let x = column as i32 * cell.width + cell.width / 2 + shift;
        let first_column = column + ICON;
        let first = (items.iter()).filter(|(item, _, _)| item.column == first_column);
        let Some(last_row) = first.clone().map(|(_, row, _)| *row).max() else {
            return;
        };
        let top = 0;
        let middle = |row: usize| top + row as i32 * cell.height + cell.height / 2;
        let down = Rect {
            x,
            y: top,
            width: thin,
            height: middle(last_row) - top + thin,
        };
        let line = faded(colors.muted, alpha);
        self.fill_rect(down, line, 0);
        for (item, row, _) in first {
            let tick = Rect {
                x,
                y: middle(*row),
                width: item.column as i32 * cell.width - cell.width / 4 + shift - x,
                height: thin,
            };
            self.fill_rect(tick, line, 0);
        }
        for (index, (item, row, click)) in items.iter().enumerate() {
            let text = fit(&item.text, ITEM);
            let width = columns(&text);
            let mut at = grid.at(item.column, *row);
            at.x += shift;
            let mut clicked = false;
            self.keyed(index, |ui| {
                let id = ui.id("item");
                let color = match (item.kind, ui.route.hovered(id)) {
                    (_, true) => colors.accent,
                    (ItemKind::More, false) => colors.muted,
                    _ => colors.light,
                };
                let spec = Spec {
                    id,
                    width: Length::Px(width as i32 * cell.width),
                    height: Length::Px(cell.height),
                    float: Some(at),
                    click: true,
                    cursor: Some(Cursor::Pointer),
                    ..Spec::default()
                };
                let signal = ui.group(spec, |ui| {
                    let origin = Point { x: 0, y: 0 };
                    ui.cell_text(origin, width, &text, Face::Menu, faded(color, alpha));
                });
                if text != item.text {
                    ui.tooltip(signal, &item.text);
                }
                clicked = signal.clicked;
            });
            if clicked {
                clicks.push(click.clone());
            }
        }
    }

    /// The filters' header, then the entries of the folder in view in
    /// columns, or the error that stopped its listing.
    fn picker_entries(
        &mut self,
        id: Id,
        picking: &mut Picking,
        grid: Grid,
        colors: Colors,
        clicks: &mut Vec<Click>,
    ) {
        let typed = picking.typed();
        self.entries_header(&header(&picking.ls, &typed), grid, colors);

        let top = HEADER_ROW + 1;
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
        self.entries_thumb(visible_rows, layout.rows, rows, top, grid, colors);
    }

    /// The filters over the entries, with the words `ls` and `typed` dim.
    fn entries_header(&mut self, filters: &str, grid: Grid, colors: Colors) {
        let mut column = 0;
        for part in filters.split(' ') {
            let color = match part {
                "ls" | "typed" => colors.muted,
                _ => colors.light,
            };
            let width = columns(part);
            let at = grid.at(column, HEADER_ROW);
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

    /// A thumb in the box's padding, right of the entries, when they do
    /// not all fit.
    fn entries_thumb(
        &mut self,
        visible: std::ops::Range<usize>,
        count: usize,
        rows: usize,
        top: usize,
        grid: Grid,
        colors: Colors,
    ) {
        if count <= rows {
            return;
        }
        let cell = grid.cell;
        let style = Style::large(&self.palette);
        let width = style.px(self, 4);
        let x = grid.columns as i32 * cell.width + style.px(self, style.padding);
        let y = grid.at(0, top).y;
        let room = rows as i32 * cell.height;
        let track = Rect {
            x,
            y,
            width,
            height: room,
        };
        self.fill_rect(track, colors.track, width / 2);
        let length = (room as i64 * rows as i64 / count as i64) as i32;
        let thumb = Rect {
            x,
            y: y + (room as i64 * visible.start as i64 / count as i64) as i32,
            width,
            height: length.max(width),
        };
        self.fill_rect(thumb, colors.muted, width / 2);
    }
}

/// Where each node of the slide's layout is drawn now, in pixels.
fn slide_lefts(slide: &Slide) -> Vec<i32> {
    (slide.to.iter())
        .map(|drawn| {
            let from = slide.from.get(&drawn.key).copied().unwrap_or(drawn.left);
            lerp(from, drawn.left, slide.progress)
        })
        .collect()
}

/// The tree's layout for the folder in view: each node with its border,
/// its list and what a click on it does.
fn tree_layout(picking: &Picking, grid: Grid) -> Vec<Drawn> {
    let view = picking.view();
    let chain = ancestors(&view, picking.home.as_deref());
    let names: Vec<&str> = chain.iter().map(|(name, _)| name.as_str()).collect();
    let listings: Vec<&[Entry]> = (chain.iter())
        .map(|(_, path)| {
            picking
                .folder(path)
                .map_or(&[][..], |folder| folder.entries())
        })
        .collect();
    let nodes = tree(&names, &listings, grid.columns);
    let expanded =
        (picking.expanded.as_ref()).and_then(|range| nodes.iter().find(|node| node.path == *range));
    (nodes.iter())
        .map(|node| {
            let path = &chain[node.path.start].1;
            let (key, click) = match node.kind {
                NodeKind::Collapsed => (PathBuf::new(), Click::Expand(node.path.clone())),
                NodeKind::Current if *path == picking.current => (path.clone(), Click::Tree),
                _ => (path.clone(), Click::Cd(path.clone())),
            };
            let border = match node.kind {
                NodeKind::Current => Border::Accent,
                _ if *path == picking.current && node.kind != NodeKind::Collapsed => Border::Dim,
                _ => Border::None,
            };
            let open = expanded.map(|expanded| expanded.path == node.path);
            let items = match open {
                Some(false) => Vec::new(),
                _ => tree_items(picking, node, &chain, &names, open == Some(true), grid),
            };
            Drawn {
                key,
                left: node.column as i32 * grid.cell.width,
                node: node.clone(),
                border,
                items,
                click,
            }
        })
        .collect()
}

/// The items under `node`, each with its row under the tree's row and
/// what a click on it does: up to three, or all of them when the node's
/// list is expanded.
fn tree_items(
    picking: &Picking,
    node: &Node,
    chain: &[(String, PathBuf)],
    names: &[&str],
    expanded: bool,
    grid: Grid,
) -> Vec<(Item, usize, Click)> {
    let start = node.path.start;
    let (items, paths): (Vec<Item>, Vec<PathBuf>) = if node.kind == NodeKind::Collapsed {
        if !expanded {
            return Vec::new();
        }
        (chain[node.path.clone()].iter())
            .map(|(name, path)| {
                let item = Item {
                    column: 0,
                    text: format!("{name}/"),
                    kind: ItemKind::Folder,
                };
                (item, path.clone())
            })
            .unzip()
    } else {
        let items = if expanded {
            let path = &chain[start].1;
            let listing = picking
                .folder(path)
                .map_or(&[][..], |folder| folder.entries());
            list(listing, names[start + 1], usize::MAX)
        } else {
            node.list.clone()
        };
        let paths = (items.iter())
            .map(|item| chain[start].1.join(item.text.trim_end_matches('/')))
            .collect();
        (items, paths)
    };
    let placed = if expanded {
        spread(items, node.column + ICON, LISTED + 1, grid.columns)
    } else {
        (items.into_iter().enumerate())
            .map(|(row, item)| (item, row))
            .collect()
    };
    (placed.into_iter().enumerate())
        .map(|(i, (item, row))| {
            let click = match item.kind {
                ItemKind::Folder => Click::Cd(paths[i].clone()),
                ItemKind::File => Click::Choose(paths[i].clone()),
                ItemKind::More => Click::Expand(node.path.clone()),
            };
            (item, row, click)
        })
        .collect()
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

    /// The first row of entries, under the header.
    const ENTRY_ROW: usize = HEADER_ROW + 1;

    /// The shell's last row, where the line is typed.
    const LIVE_ROW: usize = SHELL_TOP + SHELL_ROWS - 1;

    /// A click on the tree's row, on the current folder's node.
    fn click_row() -> Vec<Event> {
        click(cell(79, TREE_ROW), 1)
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
        let entries = GRID.y + ENTRY_ROW as i32 * 25;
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
        let question = format!("overwrite {}? [y/N] ", dir.join("a.pdf").display());
        assert!(frames[2].shows(&question));
        assert!(frames[3].shows(&question));
        assert_eq!(answers, chosen(&[dir.join("a.pdf")]));
    }

    #[test]
    fn in_save_no_to_a_new_file_leaves_the_question_and_reply_in_the_scrollback() {
        let dir = fixture("pick-create");
        let steps = vec![typed("new.pdf"), press(Key::Enter), typed("n")];
        let (frames, answers) = pick(&dir, PickMode::Save, None, steps);
        let asked = format!("create {}? [y/N] n", dir.join("new.pdf").display());
        assert!(frames[3].shows(&asked));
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

        // other.txt is filtered out by the prefix, which the header names
        assert!(!frames[4].shows("other.txt"));
        assert!(frames[4].shows("Chapter"));
    }

    #[test]
    fn a_click_on_a_folder_runs_cd_in_the_scrollback_and_a_click_on_a_file_chooses_it() {
        let dir = fixture("pick-click");
        fs::write(dir.join("drafts/plan.txt"), "").unwrap();

        // the entries' row is the 14th, and drafts/ is first
        let (frames, answers) = pick(
            &dir,
            PickMode::Open,
            None,
            vec![click(cell(3, ENTRY_ROW), 1), click(cell(3, ENTRY_ROW), 900)],
        );
        assert!(frames[1].shows("cd drafts"));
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
            (frame.rects_of(text).iter()).any(|rect| rect.y == GRID.y + LIVE_ROW as i32 * 25)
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
    fn escape_goes_to_normal_mode_where_vi_keys_edit_the_line() {
        let dir = fixture("pick-vi");
        let steps = vec![
            typed("cd draftsx"),
            press(Key::Escape),
            typed("x"),
            typed("0cwls"),
            press(Key::Escape),
            typed("u"),
        ];
        let (frames, _) = pick(&dir, PickMode::Open, None, steps);
        assert!(frames[3].shows("cd drafts"));
        assert!(frames[4].shows("ls drafts"));
        assert!(frames[6].shows("cd drafts"));
    }

    #[test]
    fn every_tree_node_takes_the_same_cells_and_a_long_name_is_cut() {
        let dir = scratch_dir("pick-layout");
        fs::write(dir.join("x1"), "").unwrap();
        let here = dir.join("here");
        fs::create_dir(&here).unwrap();
        for i in 0..30 {
            fs::write(here.join(format!("f{i:02}.txt")), "").unwrap();
        }
        let (frames, _) = pick(&here, PickMode::Open, None, vec![click_row(), vec![]]);
        let frame = &frames[2];
        let tree_row = GRID.y + TREE_ROW as i32 * 25;
        let in_tree = |text: &str| {
            (frame.rects_of(text).into_iter())
                .find(|rect| rect.y == tree_row)
                .unwrap_or_else(|| panic!("no {text:?} in the tree"))
        };

        // the path from / is 4 nodes of 10 cells, at columns 0, 23, 46
        // and 70, each name after its icon
        let parent = dir.file_name().unwrap().to_string_lossy().into_owned();
        let cut = fit(&parent, ITEM);
        assert_eq!(cut, "una-fol…");
        assert_eq!(in_tree("/").x, GRID.x);
        assert_eq!(in_tree("tmp").x, GRID.x + 25 * 12);
        assert_eq!(in_tree(&cut).x, GRID.x + 48 * 12);
        assert_eq!(in_tree("here").x, GRID.x + 72 * 12);

        // the parent's list starts under its name, on the row below
        let item = frame.rect_of("x1");
        assert_eq!(item.x, GRID.x + 48 * 12);
        assert_eq!(item.y, tree_row + 25);

        // 30 names 9 cells wide fit 7 across in 80 cells, in 5 rows
        // going down each column, so f05 heads the second
        let first = frame.rect_of("f00.txt");
        assert_eq!(
            (first.x, first.y),
            (GRID.x + 24, GRID.y + ENTRY_ROW as i32 * 25)
        );
        let second = frame.rect_of("f05.txt");
        assert_eq!(second.y, first.y);
        assert!(second.x > first.x);
    }

    #[test]
    fn resting_the_pointer_on_a_cut_name_shows_it_whole_in_a_tooltip() {
        let dir = scratch_dir("pick-tooltip");
        let here = dir.join("here");
        fs::create_dir(&here).unwrap();
        let parent = dir.file_name().unwrap().to_string_lossy().into_owned();
        let on = cell(49, TREE_ROW);
        let mut steps = vec![click_row(), vec![test::move_to(on)]];
        steps.extend(vec![Vec::new(); 7]);
        let (frames, _) = pick(&here, PickMode::Open, None, steps);
        assert!(!frames[2].shows(&parent));
        assert!(frames[9].shows(&parent));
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
    fn a_click_on_a_lists_count_shows_the_rest_of_that_folder() {
        let dir = scratch_dir("pick-more");
        for i in 1..=5 {
            fs::write(dir.join(format!("a{i}")), "").unwrap();
        }
        let here = dir.join("here");
        fs::create_dir(&here).unwrap();
        let (frames, _) = pick(&here, PickMode::Open, None, vec![click_row(), vec![]]);
        assert!(!frames[2].shows("a4"));
        let more = frames[2].rect_of("(+2)");
        let at = (more.x as f64 + 6.0, more.y as f64 + 12.0);
        let steps = vec![click_row(), Vec::new(), click(at, 900), Vec::new()];
        let (frames, _) = pick(&here, PickMode::Open, None, steps);
        assert!(frames[3].shows("a4"));
        assert!(frames[3].shows("a5"));

        // the old list fades out over the slide, then is gone
        assert!(!frames[4].shows("(+2)"));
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
        let prompt = GRID.y + LIVE_ROW as i32 * 25;
        let drafts = frames[0].rects_of("drafts");
        assert!(
            drafts
                .iter()
                .any(|rect| rect.x == GRID.x && rect.y == prompt)
        );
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
    fn the_entries_fill_the_rows_under_the_header_and_scroll_past_them() {
        // 24 rows leave 15 for the entries under the header
        let dir = chapters("pick-rows-fit", 60);
        let bottom = GRID.y + 24 * 25;
        let frame = &sized(&dir, &[WINDOW])[0];
        assert_eq!(rows_shown(frame, 15, bottom), 15);
        assert!(!thumb(frame, GRID.x + 960));

        // 80 names need 20 rows, so 15 show and a scroll bar with them
        let dir = chapters("pick-rows-more", 80);
        let frame = &sized(&dir, &[WINDOW])[0];
        assert_eq!(rows_shown(frame, 20, bottom), 15);
        assert!(thumb(frame, GRID.x + 960));
    }

    #[test]
    fn a_box_shrunk_to_fit_the_window_shows_the_rows_it_has_room_for() {
        // 560 - 64 pixels hold 19 rows of 25, leaving 10 for the
        // entries; the box is 507 high, so the grid starts at 26 + 16
        let small = Size {
            width: 1200,
            height: 560,
        };
        let dir = chapters("pick-rows-small", 60);
        let frame = &sized(&dir, &[small, small])[1];
        assert_eq!(rows_shown(frame, 15, 42 + 19 * 25), 10);
        assert!(thumb(frame, GRID.x + 960));
    }

    #[test]
    fn after_the_window_grows_the_entries_fill_the_new_room_in_that_frame() {
        let small = Size {
            width: 1200,
            height: 480,
        };
        let dir = chapters("pick-rows-grow", 44);
        // 16 rows at 480, 7 of them for the entries, in a grid from 40
        let frames = sized(&dir, &[small, small, WINDOW]);
        assert_eq!(rows_shown(&frames[1], 11, 40 + 16 * 25), 7);
        assert_eq!(rows_shown(&frames[2], 11, GRID.y + 24 * 25), 11);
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

        // a frame after the tree's slide has ended
        steps.push(Vec::new());
        let start = home.join(start);
        let (mut frames, _) = pick_in(&start, Some(home), PickMode::Open, None, steps);
        frames.pop().unwrap()
    }

    fn entries_shown(frame: &Frame, names: &[&str]) -> Vec<bool> {
        let top = GRID.y + ENTRY_ROW as i32 * 25;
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
    fn a_tilde_and_a_slash_show_the_home_folder_and_the_prompt_keeps_the_current_one() {
        let home = home("pick-view-tilde");
        let frame = after_typing(&home, "notes", &[], "~/");
        assert_eq!(entries_shown(&frame, &HOME_NAMES), [true; 4]);
        assert_eq!(entries_shown(&frame, &["a.pdf"]), [false]);
        assert_eq!(frame.rect_of("notes").y, GRID.y + LIVE_ROW as i32 * 25);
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
    fn tab_to_a_folder_shows_that_folder_with_the_accent_border_in_the_tree() {
        let home = home("pick-view-tab");
        let steps = vec![Vec::new(), typed("cd ~/proj"), press(Key::Tab), Vec::new()];
        let start = home.join("notes");
        let (frames, _) = pick_in(&start, Some(home.as_path()), PickMode::Open, None, steps);
        let frame = &frames[4];
        assert!(frame.shows("cd ~/projects/"));
        assert_eq!(entries_shown(frame, &["p.txt"]), [true]);
        let palette = crate::theme::Palette::default();
        let tree_row = GRID.y + TREE_ROW as i32 * 25;
        let projects = (frame.rects_of("projects").into_iter())
            .find(|rect| rect.y == tree_row)
            .unwrap();
        assert_eq!(border_at(frame, projects.y), [palette.accent]);
    }

    #[test]
    fn cd_dot_dot_shows_the_parent_and_the_current_folder_keeps_a_dim_border() {
        let home = home("pick-view-parent");
        let frame = after_typing(&home, "notes/sub", &[], "cd ../");
        assert_eq!(entries_shown(&frame, &["a.pdf", "sub/"]), [true, true]);
        let palette = crate::theme::Palette::default();
        let tree_row = GRID.y + TREE_ROW as i32 * 25;
        assert_eq!(border_at(&frame, tree_row), [palette.accent]);

        // previewing a folder inside the current one dims its border
        let frame = after_typing(&home, "notes", &[], "sub/");
        let borders = border_at(&frame, tree_row);
        assert_eq!(borders, [palette.muted, palette.accent]);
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

    /// The borders of the tree's nodes drawn on the row at `y`, left to
    /// right.
    fn border_at(frame: &Frame, y: i32) -> Vec<Rgba> {
        let mut found: Vec<(i32, Rgba)> = (frame.scene.shapes.iter())
            .filter_map(|shape| match shape {
                Shape::Rounded { rect, border, .. } if rect.y == y && border[3] > 0.0 => {
                    Some((rect.x, *border))
                }
                _ => None,
            })
            .collect();
        found.sort_by_key(|(x, _)| *x);
        found.into_iter().map(|(_, border)| border).collect()
    }

    #[test]
    fn the_entry_and_the_tree_folder_under_the_pointer_turn_to_the_accent() {
        let dir = fixture("pick-hover");
        let palette = crate::theme::Palette::default();
        let steps = vec![
            vec![test::move_to(cell(25, ENTRY_ROW))],
            vec![test::move_to(cell(3, ENTRY_ROW))],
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
            vec![test::move_to(cell(3, ENTRY_ROW))],
        ];
        let (frames, _) = pick(&dir, PickMode::Open, None, steps);
        let frame = &frames[3];
        assert!(frame.shows("notes.txt "));
        assert_eq!(color_of(frame, "notes.txt"), palette.accent);
        assert_eq!(color_of(frame, "drafts/"), palette.accent);
        assert_eq!(color_of(frame, "a.pdf"), palette.foreground);
    }

    #[test]
    fn the_tree_slides_its_nodes_to_a_new_layout_over_eighty_milliseconds() {
        let home = home("pick-slide");
        let start = home.join("notes");
        let steps = vec![(0, vec![]), (10, typed("sub/")), (50, vec![]), (90, vec![])];
        let mut picker = |ui: &mut Ui| {
            if let Some(picking) = ui.picking.as_mut() {
                picking.home = Some(home.clone());
            }
            let request = PickFile {
                title: "Pick",
                mode: PickMode::Open,
                start: &start,
                line: "",
            };
            let id = ui.id("picker");
            ui.pick_file(id, &request);
        };
        let frames = frames(WINDOW, steps, &mut picker);
        let tree_row = GRID.y + TREE_ROW as i32 * 25;
        let notes_x = |frame: &Frame| {
            (frame.rects_of("notes").into_iter())
                .find(|rect| rect.y == tree_row)
                .unwrap()
                .x
        };

        // ~, notes; then ~, notes, sub: notes moves from 70 to 35 cells,
        // half way at 50 of 80 milliseconds, and arrives by 90
        let (from, to) = (GRID.x + 72 * 12, GRID.x + 37 * 12);
        assert_eq!(notes_x(&frames[1]), from);
        let half = notes_x(&frames[2]);
        assert!(half < from && half > to, "{half}");
        assert_eq!(notes_x(&frames[3]), to);
        assert!(frames[2].requests.again);
    }

    #[test]
    fn a_tree_folder_and_a_list_item_under_the_pointer_turn_to_the_accent() {
        let home = home("pick-hover-tree");
        let start = home.join("notes/sub");
        // the home folder takes effect in the second frame, and the
        // tree has slid to it by the third
        let steps = vec![
            Vec::new(),
            click_row(),
            Vec::new(),
            vec![test::move_to(cell(3, TREE_ROW + 2))],
            vec![test::move_to(cell(38, TREE_ROW))],
        ];
        let (frames, _) = pick_in(&start, Some(&home), PickMode::Open, None, steps);
        let frames = &frames[3..];
        let color = |frame: &Frame, shown: &str, y: i32| {
            (frame.scene.shapes.iter())
                .find_map(|shape| match shape {
                    Shape::Text {
                        text, color, at, ..
                    } if text == shown && at.y == y => Some(*color),
                    _ => None,
                })
                .unwrap()
        };
        let palette = crate::theme::Palette::default();
        let (row, list) = (GRID.y + TREE_ROW as i32 * 25, GRID.y + 25);

        // ~, notes and sub sit at columns 0, 35 and 70, and ~ lists
        // projects/, cut to 8 cells, then prose/ and x.txt
        assert_eq!(color(&frames[1], "prose/", list + 25), palette.accent);
        assert_eq!(
            color(&frames[1], "project…", list),
            palette.light_foreground
        );
        assert_eq!(color(&frames[2], "notes", row), palette.accent);
        assert_eq!(
            color(&frames[2], "prose/", list + 25),
            palette.light_foreground
        );
    }

    /// The rectangle of the text `shown` drawn on `row` of the grid.
    fn on_row(frame: &Frame, shown: &str, row: usize) -> Option<Rect> {
        let y = GRID.y + row as i32 * 25;
        frame.rects_of(shown).into_iter().find(|rect| rect.y == y)
    }

    #[test]
    fn the_tree_sits_on_top_as_one_row_with_no_lists_until_it_is_clicked() {
        let dir = scratch_dir("pick-collapsed");
        fs::write(dir.join("x1"), "").unwrap();
        let here = dir.join("here");
        fs::create_dir(&here).unwrap();
        let parent = fit(&dir.file_name().unwrap().to_string_lossy(), ITEM);
        let steps = vec![click(cell(25, TREE_ROW), 1), Vec::new()];
        let (frames, _) = pick(&here, PickMode::Open, None, steps);
        assert!(on_row(&frames[0], "here", TREE_ROW).is_some());
        assert!(on_row(&frames[0], &parent, TREE_ROW).is_some());
        assert!(!frames[0].shows("x1"));

        // a click on the node tmp opens the lists and runs no cd
        assert!(frames[2].shows("x1"));
        assert!(!frames[2].shows("cd /tmp"));
        assert!(on_row(&frames[2], "here", LIVE_ROW).is_some());
    }

    #[test]
    fn while_the_tree_is_collapsed_only_the_row_takes_a_click() {
        let dir = scratch_dir("pick-collapsed-click");
        fs::write(dir.join("x1"), "").unwrap();
        let here = dir.join("here");
        fs::create_dir(&here).unwrap();

        // where x1 shows once the tree is open, the shell takes nothing
        let (frames, _) = pick(&here, PickMode::Open, None, vec![click_row(), vec![]]);
        let x1 = frames[2].rect_of("x1");
        let at = (x1.x as f64 + 6.0, x1.y as f64 + 12.0);
        let (frames, answers) = pick(&here, PickMode::Open, None, vec![click(at, 1), vec![]]);
        assert!(!frames[2].shows("x1"));
        assert!(answers.is_empty());
        assert!(!frames[2].shows(&dir.join("x1").display().to_string()));
    }

    #[test]
    fn the_open_lists_cover_the_shell_and_nothing_below_them_moves() {
        let dir = scratch_dir("pick-cover");
        for name in ["x1", "x2", "x3", "x4"] {
            fs::write(dir.join(name), "").unwrap();
        }
        let here = dir.join("here");
        fs::create_dir(&here).unwrap();
        fs::write(here.join("f.txt"), "").unwrap();
        let steps = vec![
            typed("ls"),
            press(Key::Enter),
            typed("ls"),
            press(Key::Enter),
            click_row(),
            Vec::new(),
        ];
        let (frames, _) = pick(&here, PickMode::Open, None, steps);
        let (closed, open) = (&frames[4], &frames[6]);

        // the shell's rows from 2 to 6 hold two commands and the line,
        // and the entries start on row 9
        for frame in [closed, open] {
            assert_eq!(frame.rects_of("ls").len(), 2);
            assert!(on_row(frame, "here", LIVE_ROW).is_some());
            assert!(on_row(frame, "f.txt", ENTRY_ROW).is_some());
        }

        // the lists take rows 1 to 4 on the box's fill, drawn after the
        // shell, so its rows 4 and 5 hide under them and row 6 shows
        assert!(on_row(open, "(+1)", 4).is_some());
        let fill = crate::theme::Palette::default().dark_background;
        let shapes = &open.scene.shapes;
        let band = (shapes.iter()).position(|shape| {
            matches!(shape, Shape::Rect { rect, color } if *color == fill
                && rect.y == GRID.y + 25 && rect.height == 4 * 25)
        });
        let prompt = (shapes.iter()).position(|shape| {
            matches!(shape, Shape::Text { text, at, .. } if text == "ls"
                && at.y == GRID.y + 4 * 25)
        });
        assert!(band.unwrap() > prompt.unwrap());
    }

    #[test]
    fn the_tree_collapses_on_a_second_click_on_its_row() {
        let dir = scratch_dir("pick-second-click");
        fs::write(dir.join("x1"), "").unwrap();
        let here = dir.join("here");
        fs::create_dir(&here).unwrap();
        let steps = vec![
            click_row(),
            Vec::new(),
            click(cell(79, TREE_ROW), 900),
            Vec::new(),
        ];
        let (frames, _) = pick(&here, PickMode::Open, None, steps);
        assert!(frames[2].shows("x1"));
        assert!(!frames[4].shows("x1"));
    }

    #[test]
    fn the_tree_collapses_after_a_command_and_after_the_cd_a_click_in_it_runs() {
        let dir = scratch_dir("pick-after-command");
        fs::create_dir(dir.join("x1")).unwrap();
        let here = dir.join("here");
        fs::create_dir(&here).unwrap();
        let steps = vec![
            click_row(),
            Vec::new(),
            typed("ls"),
            press(Key::Enter),
            Vec::new(),
        ];
        let (frames, _) = pick(&here, PickMode::Open, None, steps);
        assert!(frames[2].shows("x1/"));
        assert!(!frames[5].shows("x1/"));

        let (frames, _) = pick(&here, PickMode::Open, None, vec![click_row(), vec![]]);
        let x1 = frames[2].rect_of("x1/");
        let at = (x1.x as f64 + 6.0, x1.y as f64 + 12.0);
        let steps = vec![click_row(), Vec::new(), click(at, 900), Vec::new()];
        let (frames, _) = pick(&here, PickMode::Open, None, steps);
        assert!(frames[3].shows(&format!("cd {}", dir.join("x1").display())));
        assert!(on_row(&frames[4], "x1", LIVE_ROW).is_some());
        assert_eq!(frames[4].rects_of("x1/").len(), 0);
    }
}
