use std::hash::Hash;

use super::widgets::{CLOSE_ICON, PILL_RADIUS};
use super::{Align, Flow, Id, Layer, Length, Look, Spec, Style, Ui};
use crate::grid::{CellRect, Point, Size, scaled};
use crate::input::{Cursor, Event, Modifier};
use crate::panes::{Axis, Direction, Drop, Pane, PaneTree, drop_zones, edge_strips};
use crate::scene::Face;
use crate::theme::{Rgba, mix};

/// How long the pane modifier is held before the bar shows.
const BAR_HOLD_MS: u64 = 50;

/// How long a pulsing mark takes to fade out and back.
const PULSE_PERIOD_MS: u64 = 1200;

/// How often a pulsing mark is painted.
const PULSE_STEP_MS: u64 = 33;

/// The cells each zoom and close button takes on the bar.
const BUTTON_WIDTH: u16 = 4;

/// How far the hover square of a bar button sits inside its cell, for `scaled`.
const BUTTON_INSET: i32 = 2;
const ZOOM_ICON: char = '\u{f0293}';
const UNZOOM_ICON: char = '\u{f0294}';

/// The ghost of a dragged pane is this share of its size, in whole cells.
const GHOST_SHARE: u32 = 5;
const GHOST_MIN: (u32, u32) = (8, 3);

/// The opacity of the fill of the drop zone under the pointer.
const DROP_ALPHA: f32 = 0.35;

/// A pane command's id and title.
type PaneCommand = (&'static str, &'static str);

/// The commands that focus the pane in each direction, and those that
/// move the focused pane there.
const DIRECTIONS: [(Direction, PaneCommand, PaneCommand); 4] = [
    (
        Direction::Left,
        ("pane.focus_left", "Focus the pane to the left"),
        ("pane.move_left", "Move the pane left"),
    ),
    (
        Direction::Down,
        ("pane.focus_down", "Focus the pane below"),
        ("pane.move_down", "Move the pane down"),
    ),
    (
        Direction::Up,
        ("pane.focus_up", "Focus the pane above"),
        ("pane.move_up", "Move the pane up"),
    ),
    (
        Direction::Right,
        ("pane.focus_right", "Focus the pane to the right"),
        ("pane.move_right", "Move the pane right"),
    ),
];

/// Which part of a pane `Ui::panes` asks the app to build.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PanePart {
    /// The buttons and tags the app adds to the pane's bar.
    Bar,

    /// What the pane shows.
    Content,
}

/// A colour an app puts on a pane's outline to draw the eye to it.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mark {
    /// The outline's colour, from `Ui::palette`.
    pub color: Rgba,

    /// The outline fades between `color` and its usual colour, instead of
    /// holding `color`.
    pub pulse: bool,
}

/// What `Ui::panes` did in this frame.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct PanesSignal {
    /// The pane the person asked to close, by its button or by a command.
    /// The app decides whether it closes, and removes it from the tree.
    pub close: Option<usize>,

    /// A pane's rectangle, the focused pane, the tab a pane shows, or the
    /// floating pane changed in this frame.
    pub changed: bool,
}

/// What `PanesSignal::changed` compares.
#[derive(Clone, PartialEq)]
struct Snapshot {
    rects: Vec<CellRect>,
    shown: Vec<usize>,
    focused: usize,
    floating: Option<(usize, u32, u32)>,
}

impl Snapshot {
    fn of(tree: &PaneTree) -> Snapshot {
        Snapshot {
            rects: tree.panes.iter().map(|pane| pane.rect).collect(),
            shown: tree.panes.iter().map(|pane| pane.shown).collect(),
            focused: tree.focused,
            floating: tree.floating(),
        }
    }
}

/// The payload of a drag that moves a pane.
#[derive(Clone, Copy)]
struct PaneDrag {
    /// The id of the `Ui::panes` box the pane is in.
    panes: Id,
    pane: usize,

    /// Where the press was, in window pixels.
    origin: (f64, f64),

    /// Where the pane was grabbed, in pixels from its top left corner.
    grab: (f64, f64),
}

#[derive(Clone, Default)]
struct PanesState {
    /// When the pane modifier went down, while it is held.
    held_since: Option<u64>,

    /// A key was pressed while the pane modifier was down, which keeps the
    /// bar hidden until the modifier goes up.
    chorded: bool,

    /// The window's size in the last build.
    window: Option<Size>,

    /// The tree as the last build left it.
    last: Option<Snapshot>,
}

/// The ids of one pane's boxes.
struct PaneIds {
    pane: Id,
    content: Id,
    bar: Id,
    name: Id,
    zoom: Id,
    close: Id,

    /// The box over the pane while the pane modifier is held.
    grab: Id,
}

impl PaneIds {
    fn new(panes: Id, pane: usize) -> PaneIds {
        let pane = child(panes, ("##pane", pane));
        PaneIds {
            pane,
            content: child(pane, "##content"),
            bar: child(pane, "##bar"),
            name: child(pane, "##name"),
            zoom: child(pane, "##zoom"),
            close: child(pane, "##close"),
            grab: child(pane, "##grab"),
        }
    }

    fn tab(&self, index: usize) -> Id {
        child(self.pane, ("##tab", index))
    }
}

fn child(parent: Id, key: impl Hash) -> Id {
    Id(super::hash(parent.0, key).max(1))
}

/// The id of the box over the slot of a floating pane.
fn slot_id(panes: Id, pane: usize) -> Id {
    child(panes, ("##slot", pane))
}

/// `rect` in pixels from the top left of the panes' box.
fn px(rect: CellRect, cell: Size) -> (Point, Length, Length) {
    let at = Point {
        x: rect.column as i32 * cell.width,
        y: rect.row as i32 * cell.height,
    };
    let width = Length::Px(rect.columns as i32 * cell.width);
    let height = Length::Px(rect.rows as i32 * cell.height);
    (at, width, height)
}

/// The cell under `at`, a point in the window, for panes whose box starts at `origin`.
fn cell_at(at: (f64, f64), origin: Point, cell: Size) -> (u32, u32) {
    let column = (at.0 - origin.x as f64).max(0.0) / cell.width.max(1) as f64;
    let row = (at.1 - origin.y as f64).max(0.0) / cell.height.max(1) as f64;
    (column as u32, row as u32)
}

impl Ui {
    /// Overrides the settings' pane modifier, for an app that hosts una apps.
    pub fn set_pane_modifier(&mut self, modifier: Modifier) {
        self.pane_modifier = Some(modifier);
    }

    /// Whether `Ui::panes` declares `pane.close`. It does by default, and
    /// the choice holds for later frames.
    pub fn set_pane_close_command(&mut self, declared: bool) {
        self.pane_close_command = declared;
    }

    /// Marks `pane` in this frame's `Ui::panes`, which draws its outline
    /// in the mark's colour. Call it before `Ui::panes`, in each frame the
    /// mark is wanted. A second mark on the same pane replaces the first.
    pub fn mark_pane(&mut self, pane: usize, mark: Mark) {
        self.pane_marks.insert(pane, mark);
    }

    pub(crate) fn set_settings_pane_modifier(&mut self, modifier: Modifier) {
        self.settings_pane_modifier = modifier;
    }

    /// The panes of `tree` with their outlines, tab strips and bars, filling
    /// the parent box. `build` is called for each visible pane's content,
    /// and for its bar while the bar shows. The focused pane's commands
    /// are declared with `Ui::command`. The pane `PaneTree::float` names
    /// is built centred over the others, and its slot shows only its name.
    pub fn panes(
        &mut self,
        tree: &mut PaneTree,
        mut build: impl FnMut(&mut Ui, &Pane, PanePart),
    ) -> PanesSignal {
        let id = self.id("##panes");
        let mut state = self.state::<PanesState>(id);
        let bar = self.bar_shown(&mut state);
        let before = state.last.take().unwrap_or_else(|| Snapshot::of(tree));
        let origin = self.fit_area(id, tree, &mut state);
        let mut signal = PanesSignal::default();
        self.pane_clicks(id, tree, &mut signal);
        self.pane_commands(tree, &mut signal);
        self.drag_boundaries(id, tree, origin);
        let dragged = self.drag_pane(id, tree, origin);
        let after = Snapshot::of(tree);
        signal.changed = after != before;
        state.last = Some(after);
        self.set_state(id, state);

        let spec = Spec {
            id,
            width: Length::Fill(1),
            height: Length::Fill(1),
            clip: true,
            look: Look {
                fill: Some(self.palette.background),
                ..Look::default()
            },
            ..Spec::default()
        };
        let tree = &*tree;
        self.group(spec, |ui| {
            for pane in tree.visible() {
                let ids = PaneIds::new(id, pane.id);
                if tree.is_floating(pane.id) {
                    ui.slot(id, tree, pane);
                    continue;
                }
                let moving = dragged.is_some_and(|(drag, _)| drag.pane == pane.id);
                ui.pane(tree, pane, &ids, bar, moving, &mut build);
            }
            ui.boundaries(id, tree);
            if let Some((floating, rect)) = tree.float_rect()
                && let Some(pane) = tree.pane(floating)
            {
                let floated = Pane {
                    rect,
                    ..pane.clone()
                };
                let ids = PaneIds::new(id, floating);
                ui.pane(tree, &floated, &ids, bar, false, &mut build);
            }
            if let Some((drag, Some(cell))) = dragged {
                ui.drop_targets(tree, drag, cell);
            }
        });
        if let Some((drag, _)) = dragged {
            self.ghost(tree, drag);
        }
        signal
    }

    fn pane_modifier(&self) -> Modifier {
        self.pane_modifier.unwrap_or(self.settings_pane_modifier)
    }

    /// Whether the pane modifier has been held long enough for the bar to
    /// show, asking for the frame that shows it when it has not.
    fn bar_shown(&mut self, state: &mut PanesState) -> bool {
        let modifier = self.pane_modifier();
        if !self.mods().has(modifier) {
            state.held_since = None;
            state.chorded = false;
            return false;
        }

        // the press of the modifier itself arrives before the modifier
        // is held, so only a key pressed with it held is a chord
        let chord = (self.events().iter())
            .any(|event| matches!(event, Event::Key(key) if key.pressed && key.mods.has(modifier)));
        state.chorded |= chord;
        if state.chorded {
            return false;
        }
        let shows_at = *state.held_since.get_or_insert(self.now_ms) + BAR_HOLD_MS;
        if self.now_ms < shows_at {
            self.wake_at(shows_at);
            return false;
        }
        true
    }

    /// Sets the tree's area from the size of the panes' box in the last
    /// frame, and returns where the box starts in the window.
    fn fit_area(&mut self, id: Id, tree: &mut PaneTree, state: &mut PanesState) -> Point {
        // the box has its size only after layout, so a frame after the
        // window changed size, or the first frame, takes another frame
        // to fit
        let last = self.rect(id);
        if last.is_none() || state.window != Some(self.window) {
            self.requests.again = true;
        }
        state.window = Some(self.window);
        let (origin, width, height) = match last {
            Some(rect) => (
                Point {
                    x: rect.x,
                    y: rect.y,
                },
                rect.width,
                rect.height,
            ),
            None => (Point { x: 0, y: 0 }, self.window.width, self.window.height),
        };
        let cell = self.metrics.cell;
        let area = CellRect {
            column: 0,
            row: 0,
            columns: (width / cell.width.max(1)).max(0) as u32,
            rows: (height / cell.height.max(1)).max(0) as u32,
        };
        if area != tree.area {
            tree.resize(area);
        }
        origin
    }

    /// Focuses the pane a press went to, and follows clicks on tabs and on
    /// the zoom and close buttons.
    fn pane_clicks(&mut self, id: Id, tree: &mut PaneTree, signal: &mut PanesSignal) {
        if let Some(pane) = self.pressed_pane(id, tree) {
            tree.focused = pane;
        }
        let visible: Vec<usize> = tree.visible().map(|pane| pane.id).collect();
        for pane in visible {
            let ids = PaneIds::new(id, pane);
            if self.signal(ids.close).clicked {
                signal.close = Some(pane);
            }
            if let Some(pane) = tree.pane_mut(pane) {
                let clicked = (0..pane.tabs.len()).find(|&tab| self.signal(ids.tab(tab)).clicked);
                if let Some(tab) = clicked {
                    pane.show(tab);
                }
            }
            if self.signal(ids.zoom).clicked {
                tree.toggle_zoom(pane);
            }
        }
    }

    /// Declares the commands for the focused pane, and does the one that ran.
    fn pane_commands(&mut self, tree: &mut PaneTree, signal: &mut PanesSignal) {
        let focused = tree.focused;
        let Some(pane) = tree.pane(focused) else {
            return;
        };
        let tabs = pane.tabs.len();
        let neighbours = DIRECTIONS.map(|(direction, ..)| tree.neighbour(direction));
        let floating = tree.is_floating(focused);
        for ((_, focus, move_to), neighbour) in DIRECTIONS.iter().zip(neighbours) {
            let Some(neighbour) = neighbour else {
                continue;
            };
            if self.command(focus.0, focus.1, None) {
                tree.focused = neighbour;
            }
            if !floating && self.command(move_to.0, move_to.1, None) {
                tree.apply_drop(focused, Drop::Swap(neighbour));
            }
        }
        if self.command("pane.zoom", "Zoom the pane", None) {
            tree.toggle_zoom(focused);
        }
        if self.pane_close_command && self.command("pane.close", "Close the pane", None) {
            signal.close = Some(focused);
        }
        if tabs < 2 {
            return;
        }
        for (forward, id, title) in [
            (true, "pane.next_tab", "Show the next tab"),
            (false, "pane.previous_tab", "Show the previous tab"),
        ] {
            if self.command(id, title, None)
                && let Some(pane) = tree.pane_mut(focused)
            {
                pane.step_tab(forward);
            }
        }
    }

    /// The pane whose box, or a box inside it, the left button went down on
    /// in this build.
    fn pressed_pane(&self, id: Id, tree: &PaneTree) -> Option<usize> {
        let boxes: Vec<(Id, usize)> = (tree.panes.iter())
            .flat_map(|pane| {
                [
                    (PaneIds::new(id, pane.id).pane, pane.id),
                    (slot_id(id, pane.id), pane.id),
                ]
            })
            .collect();
        let mut at = *self.last.index.get(&self.route.pressed)?;
        loop {
            let node = &self.last.boxes[at];
            if let Some(&(_, pane)) = boxes.iter().find(|(id, _)| *id == node.id) {
                return Some(pane);
            }
            at = node.parent?;
        }
    }

    fn drag_boundaries(&mut self, id: Id, tree: &mut PaneTree, origin: Point) {
        let Some(pointer) = self.route.pointer() else {
            return;
        };
        for (boundary, _) in tree.boundaries() {
            let signal = self.signal(child(id, ("##boundary", &boundary.path)));
            if signal.held && signal.dragged != (0.0, 0.0) {
                let (column, row) = cell_at(pointer, origin, self.metrics.cell);
                tree.drag_boundary(&boundary, column, row);
            }
        }
    }

    /// Starts and drops a pane drag, and returns the drag going on with
    /// the cell under the pointer once the pointer has left the press.
    fn drag_pane(
        &mut self,
        id: Id,
        tree: &mut PaneTree,
        origin: Point,
    ) -> Option<(PaneDrag, Option<(u32, u32)>)> {
        let cell = self.metrics.cell;
        let pointer = self.route.pointer();
        if let Some(press) = self.route.press_at {
            for pane in tree.visible().filter(|pane| !tree.is_floating(pane.id)) {
                let ids = PaneIds::new(id, pane.id);
                let corner = px(pane.rect, cell).0;
                let drag = PaneDrag {
                    panes: id,
                    pane: pane.id,
                    origin: press,
                    grab: (
                        press.0 - (origin.x + corner.x) as f64,
                        press.1 - (origin.y + corner.y) as f64,
                    ),
                };

                // a press on the name is a drag only once the pointer
                // moves, so a click on it moves nothing
                self.drag(self.signal(ids.name), drag);
                if self.signal(ids.grab).pressed {
                    self.start_drag(ids.grab, drag);
                }
            }
        }
        let moved = |drag: &PaneDrag| pointer.filter(|&at| at != drag.origin);
        if let Some(drag) = self.dropped::<PaneDrag>(self.signal(id))
            && drag.panes == id
            && tree.pane(drag.pane).is_some()
            && let Some(at) = moved(&drag)
        {
            let (column, row) = cell_at(at, origin, cell);
            if let Some(drop) = tree.drop_at(drag.pane, column, row) {
                tree.apply_drop(drag.pane, drop);
            }
        }
        let drag = (self.dragging::<PaneDrag>().copied())
            .filter(|drag| drag.panes == id && tree.pane(drag.pane).is_some())?;
        Some((drag, moved(&drag).map(|at| cell_at(at, origin, cell))))
    }

    /// One pane's box: its outline, content, tab strip and bar. While the
    /// pane is `moving`, its slot is covered over.
    fn pane(
        &mut self,
        tree: &PaneTree,
        pane: &Pane,
        ids: &PaneIds,
        bar: bool,
        moving: bool,
        build: &mut impl FnMut(&mut Ui, &Pane, PanePart),
    ) {
        let cell = self.metrics.cell;
        let (at, width, height) = px(pane.rect, cell);
        let spec = Spec {
            id: ids.pane,
            width,
            height,
            float: Some(at),
            click: true,
            ..Spec::default()
        };
        let focused = pane.id == tree.focused;
        let floated = tree.is_floating(pane.id);
        let held = self.mods().has(self.pane_modifier()) && !floated;
        let spec = Spec {
            look: Look {
                fill: floated.then_some(self.palette.background),
                ..Look::default()
            },
            ..spec
        };
        self.group(spec, |ui| {
            ui.boxes[ui.parent].stops = floated;
            let color = ui.outline_color(pane.id, focused);
            ui.outline(tree.area, pane.rect, color);
            let client = pane.client_rect();
            let (mut at, width, height) = px(client, cell);
            if !client.is_empty() {
                at.x -= pane.rect.column as i32 * cell.width;
                at.y -= pane.rect.row as i32 * cell.height;
            }
            let content = Spec {
                id: ids.content,
                width,
                height,
                float: Some(at),
                clip: true,
                ..Spec::default()
            };
            ui.group(content, |ui| build(ui, pane, PanePart::Content));
            let whole = Spec {
                width: Length::Fill(1),
                height: Length::Fill(1),
                float: Some(Point { x: 0, y: 0 }),
                ..Spec::default()
            };
            if moving {
                ui.leaf(Spec {
                    look: Look {
                        fill: Some(ui.palette.background),
                        ..Look::default()
                    },
                    ..whole
                });
                return;
            }
            if held {
                ui.leaf(Spec {
                    id: ids.grab,
                    click: true,
                    cursor: Some(Cursor::Grab),
                    ..whole
                });
            }

            // over the grab box, so a tab takes a click while the
            // modifier is held and the bar has not shown
            ui.tab_strip(pane, ids, focused);
            if bar {
                ui.bar(tree, pane, ids, focused, build);
            }
        });
    }

    /// A floating pane's slot: its outline and its name, with no content.
    fn slot(&mut self, id: Id, tree: &PaneTree, pane: &Pane) {
        let cell = self.metrics.cell;
        let (at, width, height) = px(pane.rect, cell);
        let spec = Spec {
            id: slot_id(id, pane.id),
            width,
            height,
            float: Some(at),
            click: true,
            ..Spec::default()
        };
        let focused = pane.id == tree.focused;
        let inner = pane.rect.inner();
        let (text, face) = if focused {
            (self.palette.foreground, Face::ChromeBold)
        } else {
            (self.palette.light_foreground, Face::Chrome)
        };
        self.group(spec, |ui| {
            let color = if focused {
                ui.palette.cyan
            } else {
                ui.palette.muted
            };
            ui.outline(tree.area, pane.rect, color);
            if inner.columns < 3 || inner.is_empty() {
                return;
            }
            ui.leaf(Spec {
                text: &pane.name,
                width: Length::Px((inner.columns as i32 - 2) * cell.width),
                height: Length::Cells(1),
                pad: [cell.width, 0, cell.width, 0],
                face,
                float: Some(Point {
                    x: cell.width,
                    y: cell.height,
                }),
                look: Look {
                    text: Some(text),
                    ..Look::default()
                },
                ..Spec::default()
            });
        });
    }

    /// The colour of a pane's outline: its mark's, else cyan while it has
    /// focus and muted otherwise. A pulsing mark asks for the frames it
    /// is painted in.
    fn outline_color(&mut self, pane: usize, focused: bool) -> Rgba {
        let Some(mark) = self.pane_marks.get(&pane).copied() else {
            return if focused {
                self.palette.cyan
            } else {
                self.palette.muted
            };
        };
        if !mark.pulse {
            return mark.color;
        }
        self.paint_at(self.now_ms + PULSE_STEP_MS);
        let phase = (self.now_ms % PULSE_PERIOD_MS) as f32 / PULSE_PERIOD_MS as f32;
        let faded = 0.5 - 0.5 * (phase * std::f32::consts::TAU).cos();
        mix(mark.color, self.palette.muted, faded)
    }

    /// The pane's outline, half a cell inside the edge of the area and a
    /// quarter of a cell inside an edge it shares with another pane.
    fn outline(&mut self, area: CellRect, rect: CellRect, color: Rgba) {
        let cell = self.metrics.cell;
        let inset = |outer: bool, cell: i32| if outer { cell / 2 } else { cell / 4 };
        let left = inset(rect.column == area.column, cell.width);
        let top = inset(rect.row == area.row, cell.height);
        let right = inset(
            rect.column + rect.columns == area.column + area.columns,
            cell.width,
        );
        let bottom = inset(rect.row + rect.rows == area.row + area.rows, cell.height);
        self.leaf(Spec {
            width: Length::Px(rect.columns as i32 * cell.width - left - right),
            height: Length::Px(rect.rows as i32 * cell.height - top - bottom),
            float: Some(Point { x: left, y: top }),
            look: Look {
                border: Some(color),
                ..Look::default()
            },
            ..Spec::default()
        });
    }

    /// The row of tab pills inside the top of the outline, when the pane
    /// has more than one tab.
    fn tab_strip(&mut self, pane: &Pane, ids: &PaneIds, focused: bool) {
        let inner = pane.rect.inner();
        if pane.tabs.len() < 2 || inner.is_empty() {
            return;
        }
        let cell = self.metrics.cell;
        let palette = &self.palette;
        let selected = Look {
            fill: Some(palette.selection),
            text: Some(palette.foreground),
            border: None,
        };
        let plain = Look {
            text: Some(palette.light_foreground),
            ..Look::default()
        };
        let strip = Spec {
            width: Length::Px(inner.columns as i32 * cell.width),
            height: Length::Px(cell.height),
            float: Some(Point {
                x: cell.width,
                y: cell.height,
            }),
            look: Look {
                fill: Some(palette.lighter_background),
                ..Look::default()
            },
            ..Spec::default()
        };
        self.group(strip, |ui| {
            let pills = pane.tab_pills(inner);
            for (index, (tab, (column, width))) in pane.tabs.iter().zip(pills).enumerate() {
                let shown = index == pane.shown;
                let (look, face) = match (shown, focused) {
                    (true, true) => (selected, Face::ChromeBold),
                    (true, false) => (selected, Face::Chrome),
                    (false, _) => (plain, Face::Chrome),
                };
                let labelled = width > 2;
                let side = if labelled { cell.width } else { 0 };
                ui.leaf(Spec {
                    id: ids.tab(index),
                    text: if labelled { &tab.label } else { "" },
                    width: Length::Px(width as i32 * cell.width - 2 * side),
                    height: Length::Cells(1),
                    pad: [side, 0, side, 0],
                    face,
                    float: Some(Point {
                        x: (column - inner.column) as i32 * cell.width,
                        y: 0,
                    }),
                    radius: scaled(PILL_RADIUS, cell.height),
                    look,
                    hovered: Some(Look {
                        fill: selected.fill,
                        ..look
                    }),
                    click: true,
                    ..Spec::default()
                });
            }
        });
    }

    /// The bar over the top row inside the outline: the pane's name, what
    /// the app adds, and the zoom and close buttons.
    fn bar(
        &mut self,
        tree: &PaneTree,
        pane: &Pane,
        ids: &PaneIds,
        focused: bool,
        build: &mut impl FnMut(&mut Ui, &Pane, PanePart),
    ) {
        let inner = pane.rect.inner();
        if inner.is_empty() {
            return;
        }
        let cell = self.metrics.cell;
        let (text, face) = if focused {
            (self.palette.foreground, Face::ChromeBold)
        } else {
            (self.palette.light_foreground, Face::Chrome)
        };
        let spec = Spec {
            id: ids.bar,
            flow: Flow::Row,
            width: Length::Px(inner.columns as i32 * cell.width),
            height: Length::Px(cell.height),
            float: Some(Point {
                x: cell.width,
                y: cell.height,
            }),
            clip: true,
            look: Look {
                fill: Some(self.palette.lighter_background),
                ..Look::default()
            },
            ..Spec::default()
        };
        let zoom = if tree.zoom == Some(pane.id) {
            UNZOOM_ICON
        } else {
            ZOOM_ICON
        };
        self.group(spec, |ui| {
            ui.space(Length::Cells(1));
            ui.leaf(Spec {
                id: ids.name,
                text: &pane.name,
                width: Length::Fill(1),
                height: Length::Cells(1),
                face,
                look: Look {
                    text: Some(text),
                    ..Look::default()
                },
                click: true,
                cursor: (!tree.is_floating(pane.id)).then_some(Cursor::Grab),
                ..Spec::default()
            });
            ui.space(Length::Cells(1));

            // rows one cell high, so the app's widgets fit the bar
            let style = Style {
                row: ui.style.mockup,
                ..ui.style
            };
            ui.style(style, |ui| build(ui, pane, PanePart::Bar));
            ui.bar_button(ids.zoom, zoom, text, false);
            ui.bar_button(ids.close, CLOSE_ICON, text, true);
        });
    }

    /// A zoom or close button, with a square behind its icon while hovered.
    fn bar_button(&mut self, id: Id, icon: char, text: Rgba, close: bool) {
        let cell = self.metrics.cell;
        let palette = &self.palette;
        let (square, text) = match (self.route.hovered(id), close) {
            (true, true) => (Some(palette.dark_red), palette.light_red),
            (true, false) => (Some(palette.selection), palette.foreground),
            (false, _) => (None, text),
        };
        let inset = scaled(BUTTON_INSET, cell.height);
        let side = cell.height - 2 * inset;
        let spec = Spec {
            id,
            width: Length::Cells(BUTTON_WIDTH),
            height: Length::Cells(1),
            click: true,
            ..Spec::default()
        };
        let mut buffer = [0; 4];
        let icon = icon.encode_utf8(&mut buffer);
        self.group(spec, |ui| {
            if let Some(fill) = square {
                ui.leaf(Spec {
                    width: Length::Px(side),
                    height: Length::Px(side),
                    float: Some(Point {
                        x: cell.width + cell.width / 2 - side / 2,
                        y: inset,
                    }),
                    radius: scaled(PILL_RADIUS, cell.height),
                    look: Look {
                        fill: Some(fill),
                        ..Look::default()
                    },
                    ..Spec::default()
                });
            }
            ui.leaf(Spec {
                text: icon,
                width: Length::Cells(1),
                height: Length::Cells(1),
                face: Face::Icon,
                float: Some(Point {
                    x: cell.width,
                    y: 0,
                }),
                look: Look {
                    text: Some(text),
                    ..Look::default()
                },
                ..Spec::default()
            });
        });
    }

    /// A box on each boundary between panes, which a drag resizes.
    fn boundaries(&mut self, id: Id, tree: &PaneTree) {
        let cell = self.metrics.cell;

        // the outer split is built last, so it is hit first where a
        // split inside it meets it
        for (boundary, cells) in tree.boundaries().into_iter().rev() {
            let (at, width, height) = px(cells, cell);
            let cursor = match boundary.axis {
                Axis::Horizontal => Cursor::ColumnResize,
                Axis::Vertical => Cursor::RowResize,
            };
            self.leaf(Spec {
                id: child(id, ("##boundary", &boundary.path)),
                width,
                height,
                float: Some(at),
                click: true,
                cursor: Some(cursor),
                ..Spec::default()
            });
        }
    }

    /// The five drop zones of the pane under the pointer, unless it is the
    /// dragged one, and the strip along the edge of the area under the
    /// pointer, with the zone the pane would drop on filled.
    fn drop_targets(&mut self, tree: &PaneTree, drag: PaneDrag, (column, row): (u32, u32)) {
        if (tree.float_rect()).is_some_and(|(_, rect)| rect.contains(column, row)) {
            return;
        }
        let active = tree.drop_at(drag.pane, column, row);
        let accent = self.palette.accent;
        let [red, green, blue, _] = accent;
        let cell = self.metrics.cell;
        let zone = |ui: &mut Ui, rect: CellRect, on: bool| {
            let (at, width, height) = px(rect, cell);
            ui.leaf(Spec {
                width,
                height,
                float: Some(at),
                look: Look {
                    fill: on.then_some([red, green, blue, DROP_ALPHA]),
                    border: Some(accent),
                    text: None,
                },
                ..Spec::default()
            });
        };
        let target =
            (tree.pane_at(column, row)).filter(|&id| id != drag.pane && !tree.is_floating(id));
        if let Some(pane) = target.and_then(|id| tree.pane(id)) {
            for (drop, rect) in drop_zones(pane.id, pane.rect) {
                zone(self, rect, active == Some(drop));
            }
        }
        let strips = edge_strips(tree.area).into_iter();
        for (side, rect) in strips.filter(|(_, rect)| rect.contains(column, row)) {
            zone(self, rect, active == Some(Drop::Edge(side)));
        }
    }

    /// A small box holding the dragged pane's name, which follows the
    /// pointer from where the pane was grabbed.
    fn ghost(&mut self, tree: &PaneTree, drag: PaneDrag) {
        let (Some(pane), Some(pointer)) = (tree.pane(drag.pane), self.route.pointer()) else {
            return;
        };
        let cell = self.metrics.cell;
        let columns = (pane.rect.columns / GHOST_SHARE).max(GHOST_MIN.0);
        let rows = (pane.rect.rows / GHOST_SHARE).max(GHOST_MIN.1);
        let share = |grab: f64, ghost: u32, pane: u32| grab * ghost as f64 / pane.max(1) as f64;
        let at = Point {
            x: (pointer.0 - share(drag.grab.0, columns, pane.rect.columns)).round() as i32,
            y: (pointer.1 - share(drag.grab.1, rows, pane.rect.rows)).round() as i32,
        };
        let above = (rows - 1) / 2;
        let below = rows - 1 - above;
        let spec = Spec {
            text: &pane.name,
            width: Length::Cells((columns - 2) as u16),
            height: Length::Cells(1),
            pad: [
                cell.width,
                above as i32 * cell.height,
                cell.width,
                below as i32 * cell.height,
            ],
            align: Align::Center,
            float: Some(at),
            look: Look {
                fill: Some(self.palette.background),
                border: Some(self.palette.accent),
                text: Some(self.palette.foreground),
            },
            ..Spec::default()
        };
        self.layer(Layer::Tooltip, |ui| {
            ui.leaf(spec);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{Frame, chord, click, frames, move_to, press, release};
    use super::*;
    use crate::grid::Rect;
    use crate::input::Chord;
    use crate::input::{Event, Mods};
    use crate::panes::{ContentId, Tab};
    use crate::scene::Shape;
    use crate::theme::{Palette, mix};

    const WINDOW: Size = Size {
        width: 1000,
        height: 800,
    };

    const AREA: CellRect = CellRect {
        column: 0,
        row: 0,
        columns: 100,
        rows: 40,
    };

    /// chat on the left half, terminal over code on the right, with
    /// terminal focused.
    fn three_anchors() -> PaneTree {
        let mut tree = PaneTree::new(AREA, "chat".to_string());
        tree.add_transient("terminal".to_string());
        tree.add_transient("code".to_string());
        tree.focused = 1;
        tree
    }

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    /// The middle of the cell, in pixels.
    fn px(column: u32, row: u32) -> (f64, f64) {
        (column as f64 * 10.0 + 5.0, row as f64 * 20.0 + 10.0)
    }

    fn held(mods: Mods) -> Event {
        Event::Mods(mods)
    }

    fn ctrl(down: bool) -> Event {
        held(Mods {
            ctrl: down,
            ..Mods::default()
        })
    }

    fn content(ui: &mut Ui, pane: &Pane, part: PanePart) {
        if part == PanePart::Content {
            ui.label(&format!("{} content", pane.name));
        }
    }

    /// The frames of `steps` over `tree`, and the signal of every build.
    fn run(tree: &mut PaneTree, steps: Vec<(u64, Vec<Event>)>) -> (Vec<Frame>, Vec<PanesSignal>) {
        let mut signals = Vec::new();
        let frames = frames(WINDOW, steps, |ui| signals.push(ui.panes(tree, content)));
        (frames, signals)
    }

    fn rects(tree: &PaneTree) -> Vec<CellRect> {
        tree.panes.iter().map(|pane| pane.rect).collect()
    }

    fn has_rect(frame: &Frame, at: Rect, fill: Rgba) -> bool {
        (frame.scene.shapes.iter()).any(
            |shape| matches!(shape, Shape::Rect { rect, color } if *rect == at && *color == fill),
        )
    }

    fn texts(frame: &Frame) -> Vec<(String, Point, Rgba)> {
        (frame.scene.shapes.iter())
            .filter_map(|shape| match shape {
                Shape::Text {
                    text, at, color, ..
                } => Some((text.clone(), *at, *color)),
                _ => None,
            })
            .collect()
    }

    fn drawn(frame: &Frame, text: &str) -> bool {
        texts(frame).iter().any(|(shown, ..)| shown == text)
    }

    #[test]
    fn the_panes_take_their_box_in_whole_cells_and_ask_for_a_frame_until_they_fit_it() {
        let window = Size {
            width: 1005,
            height: 810,
        };
        let mut tree = PaneTree::new(CellRect::EMPTY, "chat".to_string());
        let frames = frames(window, vec![(0, vec![]); 2], |ui| {
            ui.panes(&mut tree, content);
        });
        assert_eq!(tree.area, AREA);
        assert!(frames[0].requests.again);
        assert!(!frames[1].requests.again);
        assert_eq!(frames[1].rect_of("chat content").x, 10);
        assert_eq!(frames[1].rect_of("chat content").y, 20);
        let cyan = Palette::default().cyan;
        assert!(has_rect(&frames[1], rect(5, 10, 990, 1), cyan));
        assert!(has_rect(&frames[1], rect(5, 789, 990, 1), cyan));
    }

    #[test]
    fn build_is_called_for_each_panes_content_and_for_its_bar_only_while_the_bar_shows() {
        let mut tree = three_anchors();
        let mut builds: Vec<Vec<(usize, PanePart)>> = Vec::new();
        let steps = vec![(0, vec![]), (10, vec![ctrl(true)]), (60, vec![])];
        frames(WINDOW, steps, |ui| {
            let mut calls = Vec::new();
            ui.panes(&mut tree, |_, pane, part| calls.push((pane.id, part)));
            builds.push(calls);
        });
        let parts = |calls: &[(usize, PanePart)], wanted: PanePart| -> Vec<usize> {
            (calls.iter())
                .filter(|(_, part)| *part == wanted)
                .map(|(id, _)| *id)
                .collect()
        };
        assert_eq!(builds.len(), 4);
        for calls in &builds {
            assert_eq!(parts(calls, PanePart::Content), [0, 1, 2]);
        }
        assert!(builds[..3].iter().all(|calls| calls.len() == 3));
        assert_eq!(parts(&builds[3], PanePart::Bar), [0, 1, 2]);
    }

    #[test]
    fn the_content_is_the_client_rect_in_pixels_and_a_tab_strip_takes_its_top_row() {
        let mut tree = three_anchors();
        let code = tree.pane_mut(2).unwrap();
        for (index, label) in ["one", "two"].into_iter().enumerate() {
            let content = ContentId(index as u64);
            let label = label.to_string();
            code.add_tab(index, Tab { content, label });
        }
        let (frames, _) = run(&mut tree, vec![(0, vec![])]);
        let at = |text: &str| {
            let rect = frames[0].rect_of(text);
            (rect.x, rect.y)
        };
        assert_eq!(at("chat content"), (10, 20));
        assert_eq!(at("terminal content"), (510, 20));
        assert_eq!(at("code content"), (510, 440));
        assert_eq!(at("one"), (510, 420));
    }

    #[test]
    fn the_focused_pane_is_outlined_in_cyan_and_the_rest_muted_half_a_cell_in_at_the_edge_and_a_quarter_between()
     {
        let mut tree = three_anchors();
        let (frames, _) = run(&mut tree, vec![(0, vec![])]);
        let palette = Palette::default();
        assert!(has_rect(&frames[0], rect(502, 10, 493, 1), palette.cyan));
        assert!(has_rect(&frames[0], rect(5, 10, 493, 1), palette.muted));
        assert!(has_rect(&frames[0], rect(502, 405, 493, 1), palette.muted));
        assert!(has_rect(&frames[0], rect(502, 789, 493, 1), palette.muted));
    }

    #[test]
    fn a_press_on_a_pane_focuses_it_even_when_a_box_inside_takes_the_press() {
        let mut tree = three_anchors();
        let mut clicks = 0;
        let steps = vec![
            (0, vec![]),
            (10, click(px(10, 10), 10)),
            (20, click((515.0, 430.0), 20)),
        ];
        let mut focused = Vec::new();
        frames(WINDOW, steps, |ui| {
            ui.panes(&mut tree, |ui, pane, part| {
                if pane.id == 2 && part == PanePart::Content && ui.button("go").clicked {
                    clicks += 1;
                }
            });
            focused.push(tree.focused);
        });
        assert_eq!(focused, [1, 0, 0, 2, 2]);
        assert_eq!(clicks, 1);
    }

    #[test]
    fn the_bar_shows_once_the_pane_modifier_has_been_held_for_fifty_milliseconds() {
        let mut tree = three_anchors();
        let steps = vec![
            (0, vec![]),
            (100, vec![ctrl(true)]),
            (120, vec![]),
            (150, vec![]),
            (160, vec![ctrl(false)]),
        ];
        let (frames, _) = run(&mut tree, steps);
        let bar: Vec<bool> = frames.iter().map(|frame| drawn(frame, "chat")).collect();
        assert_eq!(bar, [false, false, false, true, false]);
        let wake: Vec<Option<u64>> = frames.iter().map(|frame| frame.requests.wake_at).collect();
        assert_eq!(wake, [None, Some(150), Some(150), None, None]);
    }

    /// Whether the bar shows after `mods` are held for a while, with
    /// `setup` run on the `Ui` first.
    fn bar_after(setup: impl Fn(&mut Ui), mods: Mods) -> bool {
        let mut tree = three_anchors();
        let steps = vec![(0, vec![held(mods)]), (50, vec![])];
        let frames = frames(WINDOW, steps, |ui| {
            setup(ui);
            ui.panes(&mut tree, content);
        });
        drawn(&frames[1], "chat")
    }

    #[test]
    fn the_settings_choose_the_pane_modifier_and_the_app_can_override_them() {
        let ctrl = Mods {
            ctrl: true,
            ..Mods::default()
        };
        let logo = Mods {
            logo: true,
            ..Mods::default()
        };
        let alt = Mods {
            alt: true,
            ..Mods::default()
        };
        assert!(bar_after(|_| {}, ctrl));
        assert!(!bar_after(|_| {}, logo));
        let settings = |ui: &mut Ui| ui.set_settings_pane_modifier(Modifier::Logo);
        assert!(!bar_after(settings, ctrl));
        assert!(bar_after(settings, logo));
        let app = |ui: &mut Ui| {
            ui.set_settings_pane_modifier(Modifier::Logo);
            ui.set_pane_modifier(Modifier::Alt);
        };
        assert!(!bar_after(app, logo));
        assert!(bar_after(app, alt));
    }

    #[test]
    fn a_press_on_a_boundary_drags_it_and_each_motion_changes_the_layout() {
        let mut tree = three_anchors();
        let steps = vec![
            (0, vec![]),
            (1, vec![press(px(50, 10), 1)]),
            (2, vec![move_to(px(30, 10))]),
            (3, vec![release(px(30, 10), 3)]),
            (4, vec![move_to(px(40, 10))]),
        ];
        let mut chat = Vec::new();
        let mut signals = Vec::new();
        let frames = frames(WINDOW, steps, |ui| {
            signals.push(ui.panes(&mut tree, content));
            chat.push(tree.pane(0).unwrap().rect.columns);
        });
        assert_eq!(chat, [50, 50, 50, 30, 30, 30, 30, 30, 30]);
        assert_eq!(tree.pane(1).unwrap().rect.column, 30);
        let changed: Vec<bool> = signals.iter().map(|signal| signal.changed).collect();
        assert_eq!(
            changed,
            [false, false, false, true, false, false, false, false, false]
        );
        assert_eq!(frames[1].requests.cursor, Some(Some(Cursor::ColumnResize)));
        assert_eq!(tree.focused, 1);
    }

    #[test]
    fn a_boundary_dragged_past_a_pane_leaves_it_four_cells() {
        let mut tree = three_anchors();
        let steps = vec![
            (0, vec![]),
            (1, vec![press(px(50, 10), 1)]),
            (2, vec![move_to(px(1, 10))]),
        ];
        run(&mut tree, steps);
        assert_eq!(tree.pane(0).unwrap().rect.columns, 4);
    }

    #[test]
    fn a_modifier_press_on_a_pane_body_drags_the_pane_from_where_it_was_grabbed() {
        let mut tree = three_anchors();
        let at = px(55, 25);
        let steps = vec![
            (0, vec![]),
            (1, click(at, 1)),
            (2, vec![ctrl(true)]),
            (3, vec![press(at, 3)]),
        ];
        let (frames, _) = run(&mut tree, steps);
        assert!(
            frames[1].rects_of("code").is_empty(),
            "without the modifier the press reaches the pane's content"
        );
        assert_eq!(frames[3].rects_of("code"), [rect(544, 488, 100, 80)]);
        assert_eq!(tree.focused, 2);
    }

    /// Steps that hold Ctrl until the bar shows, then `then`, a millisecond apart.
    fn with_bar(then: Vec<Vec<Event>>) -> Vec<(u64, Vec<Event>)> {
        let mut steps = vec![(0, vec![ctrl(true)]), (50, vec![])];
        steps.extend((51..).zip(then));
        steps
    }

    #[test]
    fn a_press_on_a_pane_name_in_the_bar_is_not_a_drag_until_the_pointer_moves_a_few_pixels() {
        let mut tree = three_anchors();
        let at = px(2, 1);
        let steps = with_bar(vec![
            vec![press(at, 51)],
            vec![move_to((at.0 + 1.0, at.1))],
            vec![move_to((at.0 + 20.0, at.1))],
        ]);
        let (frames, _) = run(&mut tree, steps);
        let name = rect(20, 20, 380, 20);
        assert_eq!(frames[2].rects_of("chat"), [name]);
        assert_eq!(frames[3].rects_of("chat"), [name]);
        let ghost = frames[4].rects_of("chat");
        assert_eq!(ghost.len(), 1);
        assert_eq!((ghost[0].width, ghost[0].height), (100, 160));
    }

    #[test]
    fn a_click_on_a_pane_name_drops_nothing() {
        let mut tree = three_anchors();
        let before = rects(&tree);
        let steps = with_bar(vec![click(px(2, 1), 51), vec![move_to(px(75, 30))]]);
        let (frames, signals) = run(&mut tree, steps);
        assert_eq!(rects(&tree), before);
        let changed = signals.iter().filter(|signal| signal.changed).count();
        assert_eq!(changed, 1, "only the focus moved");
        assert_eq!(frames[3].rects_of("chat").len(), 1);
    }

    #[test]
    fn a_release_drops_the_dragged_pane_where_drop_at_says() {
        let mut tree = three_anchors();
        let chat = tree.pane(0).unwrap().rect;
        let code = tree.pane(2).unwrap().rect;
        let steps = vec![
            (0, vec![ctrl(true)]),
            (1, click(px(5, 5), 1)),
            (2, vec![press(px(5, 5), 2)]),
            (3, vec![move_to(px(75, 30))]),
            (4, vec![release(px(75, 30), 4)]),
        ];
        let (_, signals) = run(&mut tree, steps);
        assert_eq!(tree.pane(0).unwrap().rect, code);
        assert_eq!(tree.pane(2).unwrap().rect, chat);
        let changed: Vec<bool> = signals.iter().map(|signal| signal.changed).collect();
        assert_eq!(
            changed.iter().rposition(|&changed| changed),
            Some(8),
            "a pane never moved drops nowhere, and the release after a move swaps"
        );
        assert_eq!(changed.iter().filter(|&&changed| changed).count(), 2);

        let steps = vec![
            (0, vec![ctrl(true)]),
            (1, vec![press(px(5, 5), 1)]),
            (2, vec![move_to(px(53, 30))]),
            (3, vec![release(px(53, 30), 3)]),
        ];
        run(&mut tree, steps);
        let code = tree.pane(2).unwrap().rect;
        let chat = tree.pane(0).unwrap().rect;
        assert_eq!(code.row, chat.row);
        assert_eq!(code.column + code.columns, chat.column);
    }

    #[test]
    fn removing_the_dragged_pane_ends_the_drag_so_its_release_drops_nothing() {
        let mut tree = three_anchors();
        tree.focused = 0;
        let steps = vec![
            (0, vec![ctrl(true)]),
            (1, vec![press(px(5, 5), 1)]),
            (2, vec![move_to(px(75, 30))]),
            (3, vec![release(px(75, 30), 3)]),
        ];
        let mut changed = Vec::new();
        let frames = frames(WINDOW, steps, |ui| {
            if ui.now_ms() == 3 {
                tree.remove(0);
            }
            changed.push(ui.panes(&mut tree, content).changed);
        });
        assert!(tree.pane(0).is_none());
        assert_eq!(tree.panes.len(), 2);
        assert_eq!(
            rects(&tree),
            [rect_cells(0, 0, 100, 20), rect_cells(0, 20, 100, 20)]
        );
        let changes = changed.iter().filter(|&&changed| changed).count();
        assert_eq!(changes, 1, "the app's removal, and no drop");
        assert!(frames[3].rects_of("chat").is_empty());
    }

    fn rect_cells(column: u32, row: u32, columns: u32, rows: u32) -> CellRect {
        CellRect {
            column,
            row,
            columns,
            rows,
        }
    }

    #[test]
    fn a_press_on_a_bar_button_does_what_the_button_does() {
        let mut tree = three_anchors();
        let mut pins = 0;
        let mut steps = vec![(0, vec![]), (1, click(px(46, 1), 1))];
        steps.extend([
            (2, vec![ctrl(true)]),
            (52, vec![]),
            (53, click(px(46, 1), 53)),
            (54, click(px(39, 1), 54)),
            (55, click(px(42, 1), 55)),
        ]);
        let mut signals = Vec::new();
        frames(WINDOW, steps, |ui| {
            let signal = ui.panes(&mut tree, |ui, pane, part| {
                if pane.id == 0
                    && part == PanePart::Bar
                    && ui.icon_button(ui.id("pin"), 'p').clicked
                {
                    pins += 1;
                }
            });
            signals.push(signal);
        });
        let closed: Vec<usize> = signals.iter().filter_map(|signal| signal.close).collect();
        assert_eq!(closed, [0], "without the bar the cell is the pane's");
        assert!(tree.pane(0).is_some(), "the app removes a closed pane");
        assert_eq!(pins, 1);
        assert_eq!(tree.zoom, Some(0));
        assert_eq!(tree.visible().count(), 1);
        assert_eq!(tree.pane(0).unwrap().rect, AREA);
        assert!(signals.last().is_some_and(|signal| !signal.changed));
        assert!(signals[signals.len() - 2].changed);
    }

    #[test]
    fn the_bar_holds_the_name_up_to_the_zoom_and_close_buttons_on_the_top_row_inside_the_outline() {
        let mut tree = three_anchors();
        let (frames, _) = run(&mut tree, with_bar(vec![]));
        let bar = &frames[1];
        assert_eq!(bar.rect_of("chat"), rect(20, 20, 380, 20));
        assert_eq!(bar.rect_of(&ZOOM_ICON.to_string()), rect(420, 20, 10, 20));
        assert_eq!(bar.rect_of(&CLOSE_ICON.to_string()), rect(460, 20, 10, 20));
        let palette = Palette::default();
        assert!(has_rect(
            bar,
            rect(10, 20, 480, 20),
            palette.lighter_background
        ));
        let name = |name: &str| {
            let (_, _, color) = texts(bar)
                .into_iter()
                .find(|(text, ..)| text == name)
                .unwrap();
            color
        };
        assert_eq!(name("terminal"), palette.foreground);
        assert_eq!(name("chat"), palette.light_foreground);
    }

    #[test]
    fn a_long_name_on_the_bar_is_cut_before_the_buttons() {
        let mut tree = PaneTree::new(AREA, "x".repeat(200));
        let (frames, _) = run(&mut tree, with_bar(vec![]));
        let (name, at, _) = (texts(&frames[1]).into_iter())
            .find(|(text, ..)| text.starts_with('x') && !text.ends_with("content"))
            .unwrap();
        assert!(name.ends_with('…'));
        let zoom = frames[1].rect_of(&ZOOM_ICON.to_string()).x - 10;
        assert!(at.x + name.chars().count() as i32 * 10 < zoom);
    }

    #[test]
    fn a_hovered_close_button_is_a_dark_red_square_inside_its_cell() {
        let mut tree = PaneTree::new(AREA, "terminal".to_string());
        let (frames, _) = run(&mut tree, with_bar(vec![vec![move_to(px(96, 1))]]));
        let palette = Palette::default();
        let squares: Vec<(Rect, Rgba)> = (frames[2].scene.shapes.iter())
            .filter_map(|shape| match shape {
                Shape::Rounded { rect, fill, .. } => Some((*rect, *fill)),
                _ => None,
            })
            .collect();
        assert_eq!(squares, [(rect(957, 22, 16, 16), palette.dark_red)]);
        let close = CLOSE_ICON.to_string();
        let (.., color) = (texts(&frames[2]).into_iter())
            .find(|(text, ..)| *text == close)
            .unwrap();
        assert_eq!(color, palette.light_red);
    }

    #[test]
    fn tab_pills_are_as_wide_as_their_labels_and_a_click_between_them_picks_none() {
        let mut tree = PaneTree::new(AREA, "terminal".to_string());
        let pane = tree.pane_mut(0).unwrap();
        for (index, label) in ["abcd", "efg", "hijklm"].into_iter().enumerate() {
            let content = ContentId(index as u64);
            let label = label.to_string();
            pane.add_tab(index, Tab { content, label });
        }
        pane.show(0);
        let mut shown = Vec::new();
        let steps = vec![
            (0, vec![]),
            (1, click(px(7, 1), 1)),
            (2, click(px(9, 1), 2)),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.panes(&mut tree, content);
            shown.push(tree.pane(0).unwrap().shown);
        });
        assert_eq!(frames[0].rect_of("abcd"), rect(10, 20, 60, 20));
        assert_eq!(frames[0].rect_of("efg"), rect(80, 20, 50, 20));
        assert_eq!(frames[0].rect_of("hijklm"), rect(140, 20, 80, 20));
        assert_eq!(frames[0].rect_of("terminal content").y, 40);
        assert_eq!(shown, [0, 0, 0, 1, 1]);
    }

    #[test]
    fn a_tab_takes_a_click_while_the_modifier_is_held_and_the_bar_has_not_shown() {
        let mut tree = PaneTree::new(AREA, "terminal".to_string());
        let pane = tree.pane_mut(0).unwrap();
        for (index, label) in ["one", "two"].into_iter().enumerate() {
            let content = ContentId(index as u64);
            let label = label.to_string();
            pane.add_tab(index, Tab { content, label });
        }
        pane.show(0);
        let steps = vec![(0, vec![ctrl(true)]), (10, click(px(8, 1), 10))];
        let (frames, _) = run(&mut tree, steps);
        assert_eq!(tree.pane(0).unwrap().shown, 1);
        assert!(frames[1].rects_of("terminal").is_empty());
    }

    #[test]
    fn a_dragged_pane_leaves_its_slot_empty_and_its_ghost_holds_its_name() {
        let mut tree = three_anchors();
        let steps = vec![(0, vec![ctrl(true)]), (1, vec![press(px(5, 5), 1)])];
        let (frames, _) = run(&mut tree, steps);
        let shapes = &frames[1].scene.shapes;
        let content = (shapes.iter())
            .position(|shape| matches!(shape, Shape::Text { text, .. } if text == "chat content"))
            .expect("the dragged pane's content is still built");
        let background = Palette::default().background;
        let cover = (shapes.iter()).position(|shape| {
            matches!(shape, Shape::Rect { rect: at, color } if *at == rect(0, 0, 500, 800) && *color == background)
        });
        assert!(cover.is_some_and(|cover| cover > content));
        let ghost = frames[1].rects_of("chat");
        assert_eq!(ghost.len(), 1);
        assert_eq!((ghost[0].width, ghost[0].height), (100, 160));
    }

    #[test]
    fn the_edge_strips_are_hit_where_they_are_drawn_when_the_panes_are_inset() {
        let window = Size {
            width: 1200,
            height: 820,
        };
        let mut tree = PaneTree::new(rect_cells(0, 0, 96, 40), "terminal".to_string());
        tree.add_transient("code".to_string());
        let steps = vec![
            (0, vec![]),
            (1, vec![ctrl(true)]),
            (2, vec![press((945.0, 230.0), 2)]),
            (3, vec![move_to((245.0, 430.0))]),
            (4, vec![release((245.0, 430.0), 4)]),
        ];
        let frames = frames(window, steps, |ui| {
            let inset = Spec {
                width: Length::Fill(1),
                height: Length::Fill(1),
                pad: [240, 20, 0, 0],
                ..Spec::default()
            };
            ui.group(inset, |ui| {
                ui.panes(&mut tree, content);
            });
        });
        let [red, green, blue, _] = Palette::default().accent;
        let active = [red, green, blue, DROP_ALPHA];
        assert!(has_rect(&frames[3], rect(240, 20, 20, 800), active));
        assert_eq!(tree.pane(1).unwrap().rect, rect_cells(0, 0, 32, 40));
    }

    /// The rectangles drawn with a border in the accent colour, by their top line.
    fn accent_boxes(frame: &Frame) -> Vec<Rect> {
        let accent = Palette::default().accent;
        let lines: Vec<Rect> = (frame.scene.shapes.iter())
            .filter_map(|shape| match shape {
                Shape::Rect { rect, color } if *color == accent => Some(*rect),
                _ => None,
            })
            .collect();
        lines.chunks(4).map(|four| four[0]).collect()
    }

    #[test]
    fn a_drag_over_a_pane_shows_that_panes_five_drop_zones_and_no_other_panes() {
        let mut tree = three_anchors();
        let steps = vec![
            (0, vec![ctrl(true)]),
            (1, vec![press(px(5, 5), 1)]),
            (2, vec![move_to(px(75, 30))]),
            (3, vec![move_to(px(75, 10))]),
            (4, vec![move_to(px(1, 30))]),
            (5, vec![release(px(1, 30), 5)]),
        ];
        let (frames, _) = run(&mut tree, steps);
        let boxes: Vec<Vec<Rect>> = frames.iter().map(accent_boxes).collect();
        assert!(boxes[0].is_empty());
        assert_eq!(
            boxes[1].len(),
            1,
            "before the pointer moves only the ghost shows"
        );

        // the five zones of code, at rows 20 to 39, and the ghost
        assert_eq!(boxes[2].len(), 6);
        assert!(boxes[2][..5].iter().all(|top| top.x >= 500 && top.y >= 400));

        // the five zones of terminal, at rows 0 to 19
        assert_eq!(boxes[3].len(), 6);
        assert!(boxes[3][..5].iter().all(|top| top.x >= 500 && top.y < 400));

        // over the dragged pane itself in the left edge strip: the strip alone
        assert_eq!(boxes[4][..boxes[4].len() - 1], [rect(0, 0, 20, 1)]);
        assert!(boxes[5].is_empty());
    }

    #[test]
    fn the_pane_commands_focus_move_zoom_close_and_step_through_tabs() {
        let mut tree = three_anchors();
        for (index, label) in ["one", "two"].into_iter().enumerate() {
            let tab = Tab {
                content: ContentId(index as u64),
                label: label.to_string(),
            };
            tree.pane_mut(2).unwrap().add_tab(index, tab);
        }
        let bound = [
            ("pane.focus_down", "alt+j"),
            ("pane.move_left", "alt+shift+h"),
            ("pane.next_tab", "alt+n"),
            ("pane.zoom", "alt+m"),
            ("pane.close", "alt+w"),
        ];
        let keys: Vec<(String, Option<Chord>)> = (bound.iter())
            .map(|(id, text)| (id.to_string(), Chord::parse(text)))
            .collect();
        let pressed = ["", "alt+j", "alt+shift+h", "alt+n", "alt+m", "alt+w"];
        let steps = (pressed.iter().enumerate())
            .map(|(ms, text)| {
                let events = (!text.is_empty()).then(|| chord(text));
                (ms as u64, events.into_iter().collect())
            })
            .collect();
        let mut seen = Vec::new();
        let mut closed = Vec::new();
        frames(WINDOW, steps, |ui| {
            ui.set_chords(keys.clone());
            closed.extend(ui.panes(&mut tree, content).close);
            let left = tree.pane(2).unwrap().rect.column == 0;
            seen.push((tree.focused, left, tree.pane(2).unwrap().shown));
        });
        assert_eq!(seen[2], (2, false, 1), "focus moved down from terminal");
        assert_eq!(seen[4], (2, true, 1), "code swapped with chat");
        assert_eq!(seen[6], (2, true, 0), "the next tab wraps to the first");
        assert_eq!(tree.zoom, Some(2));
        assert_eq!(closed, [2]);
    }

    #[test]
    fn a_pane_command_with_nowhere_to_go_is_not_declared() {
        let mut tree = three_anchors();
        let steps = vec![(0, vec![]), (1, vec![chord("ctrl+shift+p")])];
        let frames = frames(WINDOW, steps, |ui| {
            ui.panes(&mut tree, content);
        });
        assert!(frames[1].shows("Focus the pane to the left"));
        assert!(frames[1].shows("Focus the pane below"));
        assert!(!frames[1].shows("Focus the pane above"));
        assert!(!frames[1].shows("Move the pane right"));
        assert!(frames[1].shows("Zoom the pane"));
        assert!(!frames[1].shows("Show the next tab"));
    }

    #[test]
    fn a_chord_on_the_pane_modifier_hides_the_bars_until_the_modifier_goes_up() {
        let mut tree = three_anchors();
        let steps = vec![
            (0, vec![]),
            (10, vec![ctrl(true)]),
            (60, vec![]),
            (100, vec![chord("ctrl+c")]),
            (110, vec![]),
            (120, vec![ctrl(false)]),
            (130, vec![ctrl(true)]),
            (140, vec![]),
            (200, vec![]),
        ];
        let (frames, _) = run(&mut tree, steps);
        let bar: Vec<bool> = frames.iter().map(|frame| drawn(frame, "chat")).collect();
        assert_eq!(
            bar,
            [false, false, true, false, false, false, false, false, true]
        );
    }

    #[test]
    fn a_click_on_another_pane_a_change_of_tab_and_a_tab_command_each_set_changed() {
        let mut tree = three_anchors();
        let code = tree.pane_mut(2).unwrap();
        for (index, label) in ["one", "two"].into_iter().enumerate() {
            let content = ContentId(index as u64);
            let label = label.to_string();
            code.add_tab(index, Tab { content, label });
        }
        let keys = vec![("pane.next_tab".to_string(), Chord::parse("alt+n"))];
        let steps = vec![
            (0, vec![]),
            (1, click(px(10, 10), 1)),
            (2, vec![]),
            (3, click(px(70, 30), 3)),
            (4, vec![]),
            (5, click(px(52, 21), 5)),
            (6, vec![]),
            (7, vec![chord("alt+n")]),
            (8, vec![]),
        ];
        let changed = changes(&mut tree, &keys, steps);
        assert_eq!(changed.iter().filter(|&&changed| changed).count(), 4);
        assert_eq!(tree.focused, 2);
        assert_eq!(tree.pane(2).unwrap().shown, 1);
    }

    /// Whether each build of `steps` set `changed`.
    fn changes(
        tree: &mut PaneTree,
        keys: &[(String, Option<Chord>)],
        steps: Vec<(u64, Vec<Event>)>,
    ) -> Vec<bool> {
        let mut changed = Vec::new();
        frames(WINDOW, steps, |ui| {
            ui.set_chords(keys.to_vec());
            changed.push(ui.panes(tree, content).changed);
        });
        changed
    }

    #[test]
    fn a_float_and_an_unfloat_made_by_the_app_between_frames_each_set_changed() {
        let mut tree = three_anchors();
        let mut changed = Vec::new();
        frames(WINDOW, (0..5).map(|i| (i, vec![])).collect(), |ui| {
            match ui.now_ms {
                1 => tree.float(1, 40, 20),
                3 => tree.unfloat(),
                _ => {}
            }
            changed.push((ui.now_ms, ui.panes(&mut tree, content).changed));
        });
        changed.dedup_by_key(|(now_ms, _)| *now_ms);
        let changed: Vec<bool> = changed.iter().map(|&(_, changed)| changed).collect();
        assert_eq!(changed, [false, true, false, true, false]);
    }

    #[test]
    fn a_click_that_changes_nothing_leaves_changed_unset() {
        let mut tree = three_anchors();
        let steps = vec![(0, vec![]), (1, click(px(70, 10), 1)), (2, vec![])];
        let (_, signals) = run(&mut tree, steps);
        assert!(signals.iter().all(|signal| !signal.changed));
    }

    #[test]
    fn leaving_pane_close_out_hides_it_from_the_palette_and_chords_but_not_from_the_x() {
        let keys = vec![("pane.close".to_string(), Chord::parse("alt+w"))];
        for declared in [true, false] {
            let mut tree = three_anchors();
            let steps = vec![
                (0, vec![]),
                (1, vec![chord("alt+w")]),
                (2, vec![]),
                (3, vec![chord("ctrl+shift+p")]),
            ];
            let mut closed = Vec::new();
            let frames = frames(WINDOW, steps, |ui| {
                ui.set_chords(keys.clone());
                ui.set_pane_close_command(declared);
                closed.extend(ui.panes(&mut tree, content).close);
            });
            assert!(frames[3].shows("Zoom the pane"));
            assert_eq!(frames[3].shows("Close the pane"), declared);
            assert_eq!(closed, if declared { vec![1] } else { vec![] });
        }
        let mut tree = three_anchors();
        let mut closed = Vec::new();
        frames(WINDOW, with_bar(vec![click(px(46, 1), 51)]), |ui| {
            ui.set_pane_close_command(false);
            closed.extend(ui.panes(&mut tree, content).close);
        });
        assert_eq!(closed, [0]);
    }

    #[test]
    fn a_steady_mark_colours_the_outline_in_place_of_cyan_and_the_last_mark_wins() {
        let palette = Palette::default();
        let mut tree = three_anchors();
        let frames = frames(WINDOW, vec![(0, vec![]), (50, vec![])], |ui| {
            let steady = Mark {
                color: palette.red,
                pulse: false,
            };
            let other = Mark {
                color: palette.yellow,
                ..steady
            };
            ui.mark_pane(1, steady);
            ui.mark_pane(1, other);
            ui.mark_pane(0, steady);
            ui.panes(&mut tree, content);
        });
        assert!(has_rect(&frames[1], rect(502, 10, 493, 1), palette.yellow));
        assert!(!has_rect(&frames[1], rect(502, 10, 493, 1), palette.cyan));
        assert!(has_rect(&frames[1], rect(5, 10, 493, 1), palette.red));
        assert!(has_rect(&frames[1], rect(502, 405, 493, 1), palette.muted));
        assert_eq!(frames[1].requests.paint_at, None);
    }

    #[test]
    fn a_pulsing_mark_fades_to_muted_and_back_and_asks_for_paints_only_while_marked() {
        let palette = Palette::default();
        let mut tree = three_anchors();
        let steps = vec![(0, vec![]), (300, vec![]), (600, vec![]), (1200, vec![])];
        let frames = frames(WINDOW, steps, |ui| {
            if ui.now_ms() < 1200 {
                let pulse = Mark {
                    color: palette.red,
                    pulse: true,
                };
                ui.mark_pane(0, pulse);
            }
            ui.panes(&mut tree, content);
        });
        let top = rect(5, 10, 493, 1);
        let colour = |frame: &Frame| {
            frame.scene.shapes.iter().find_map(|shape| match shape {
                Shape::Rect { rect, color } if *rect == top => Some(*color),
                _ => None,
            })
        };
        assert_eq!(colour(&frames[0]), Some(palette.red));
        let faded = mix(palette.red, palette.muted, 0.5);
        let middle = colour(&frames[1]).unwrap();
        assert!((0..3).all(|i| (middle[i] - faded[i]).abs() < 0.01));
        let bottom = colour(&frames[2]).unwrap();
        assert!((0..3).all(|i| (bottom[i] - palette.muted[i]).abs() < 0.01));
        assert_eq!(frames[0].requests.paint_at, Some(PULSE_STEP_MS));
        assert_eq!(colour(&frames[3]), Some(palette.muted));
        assert_eq!(frames[3].requests.paint_at, None);
    }

    fn floated() -> PaneTree {
        let mut tree = three_anchors();
        tree.float(1, 40, 20);
        tree
    }

    #[test]
    fn a_floated_pane_is_built_centred_over_the_split_and_its_slot_shows_only_its_name() {
        let mut tree = floated();
        let mut builds = Vec::new();
        let steps = vec![(0, vec![]), (1, vec![])];
        let frames = frames(WINDOW, steps, |ui| {
            builds.clear();
            ui.panes(&mut tree, |ui, pane, part| {
                builds.push((pane.id, part));
                content(ui, pane, part);
            });
        });
        builds.sort_by_key(|(id, _)| *id);
        let content = PanePart::Content;
        assert_eq!(builds, [(0, content), (1, content), (2, content)]);
        let frame = &frames[1];
        let at = frame.rect_of("terminal content");
        assert_eq!((at.x, at.y), (310, 220));
        assert_eq!(frame.rects_of("terminal content").len(), 1);
        assert!(drawn(frame, "terminal"));
        let palette = Palette::default();
        assert!(has_rect(frame, rect(302, 205, 396, 1), palette.cyan));
        assert!(has_rect(frame, rect(502, 10, 493, 1), palette.cyan));
    }

    #[test]
    fn a_press_over_the_floated_pane_focuses_it_and_so_does_one_on_its_slot() {
        let mut tree = floated();
        tree.focused = 0;
        let steps = vec![(0, vec![]), (1, click(px(40, 15), 1))];
        run(&mut tree, steps);
        assert_eq!(tree.focused, 1);
        tree.focused = 0;
        let steps = vec![(0, vec![]), (1, click(px(80, 5), 1))];
        run(&mut tree, steps);
        assert_eq!(tree.focused, 1);
    }

    #[test]
    fn a_pane_drag_that_starts_on_the_floated_pane_moves_nothing() {
        let mut tree = floated();
        let before = rects(&tree);
        let then = vec![
            vec![press(px(40, 11), 51)],
            vec![move_to(px(80, 30))],
            vec![release(px(80, 30), 53)],
        ];
        run(&mut tree, with_bar(then));
        assert_eq!(rects(&tree), before);
    }

    #[test]
    fn a_wheel_or_pinch_on_the_floated_panes_frame_stops_there_and_a_wheel_on_its_content_reaches_it()
     {
        let mut tree = floated();
        let mut chat = crate::surface::Surface::new();
        let edge = px(30, 15);
        let pinch = Event::Pinch {
            at: edge,
            scale: 2.0,
        };
        let steps = vec![
            (0, vec![]),
            (1, vec![crate::ui::test::wheel(edge, 1.0), pinch]),
            (2, vec![crate::ui::test::wheel(px(40, 15), 1.0)]),
        ];
        let mut under = Vec::new();
        let frames = frames(WINDOW, steps, |ui| {
            ui.panes(&mut tree, |ui, pane, part| {
                if part != PanePart::Content {
                    return;
                }
                if pane.id == 0 {
                    let signal = ui.surface(&mut chat).signal;
                    under.push((signal.scrolled, signal.pinched));
                    return;
                }
                let text = format!("{} list", pane.name);
                let list = Spec {
                    id: ui.id(&text),
                    width: Length::Fill(1),
                    height: Length::Fill(1),
                    scroll: true,
                    text: &text,
                    ..Spec::default()
                };
                ui.leaf(list);
            });
        });
        assert!(under.iter().all(|&seen| seen == ((0.0, 0.0), None)));
        assert_eq!(frames[1].signal_of("terminal list").scrolled, (0.0, 0.0));
        assert_eq!(frames[2].signal_of("terminal list").scrolled, (0.0, 1.0));
    }

    #[test]
    fn the_focus_commands_skip_the_floated_pane_and_zooming_it_unfloats_it_and_sets_changed() {
        let keys = vec![
            ("pane.focus_up".to_string(), Chord::parse("alt+k")),
            ("pane.zoom".to_string(), Chord::parse("alt+m")),
        ];
        let mut tree = floated();
        tree.focused = 2;
        let steps = vec![(0, vec![]), (1, vec![chord("alt+k")])];
        changes(&mut tree, &keys, steps);
        assert_eq!(tree.focused, 0, "chat, not the floated terminal above");

        tree.focused = 1;
        let steps = vec![(0, vec![]), (1, vec![chord("alt+m")])];
        let changed = changes(&mut tree, &keys, steps);
        assert_eq!(tree.floating(), None);
        assert_eq!(tree.zoom, Some(1));
        assert!(changed.iter().any(|&changed| changed));
    }
}
