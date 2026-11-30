use std::any::{Any, TypeId};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::Write;
use std::ops::Range;
use std::os::fd::OwnedFd;
use std::path::PathBuf;

use crate::app::Waker;
use crate::grid::{Point, Rect, Size};
use crate::image::{Image, Images};
use crate::input::{Chord, Cursor, Event, KeyEvent, KeyRepeat, Locks, Modifier, Mods};
use crate::scene::{Face, ImageId, Scene};
use crate::text::Fonts;
use crate::theme::{Palette, Rgba, SettingsLayer, mix};

mod bar;
mod chrome;
mod color;
mod command;
mod drag;
mod draw;
mod editor;
mod field;
mod layout;
mod number;
mod overlay;
mod pick;
mod route;
mod scroll;
mod styled;
mod surface;
mod table;
#[cfg(test)]
pub(crate) mod test;
mod tree;
mod widgets;

pub use bar::Span;
pub use chrome::{Mark, PanePart, PanesSignal};
use command::{Command, CommandPalette, Completion, Group};
pub use field::FieldSignal;
pub use overlay::{Answer, Choice, MenuEntry, MenuSignal};
use route::{Route, Typed};
pub use styled::{Line, Run};
use surface::Shown;
pub use table::Column;
pub use tree::{TreeRow, TreeSignal};
pub use widgets::{ListSignal, Style, TabsSignal};

/// The time `animate` takes to cover the range from 0 to 1.
const ANIMATE_MS: f32 = 100.0;

/// The identity of a box from frame to frame.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub struct Id(u64);

impl Id {
    /// A box with this id keeps no state and takes no input. It is the default.
    pub const NONE: Id = Id(0);
}

/// How children are placed inside a box.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Flow {
    /// Left to right.
    Row,

    /// Top to bottom.
    #[default]
    Column,
}

impl Flow {
    /// The axis children are placed along: 0 for x, 1 for y.
    fn axis(self) -> usize {
        match self {
            Flow::Row => 0,
            Flow::Column => 1,
        }
    }
}

/// How long a box is along one axis.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Length {
    /// A count of cells of the box's face.
    Cells(u16),

    /// Pixels, already scaled by the caller.
    Px(i32),

    /// The box's text: its columns wide, or one cell high.
    Text,

    /// The sum of the children along the box's flow, and the largest across it.
    /// A box that does not float is `Fill(1)` instead while a child of it fills.
    #[default]
    Children,

    /// A share of what the parent has left over, by weight.
    Fill(u16),
}

/// Where a box's text sits across its inner width.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Align {
    #[default]
    Start,
    Center,
    End,
}

/// The colours of a box in one state.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Look {
    pub fill: Option<Rgba>,
    pub border: Option<Rgba>,

    /// The text colour, or the palette's `foreground` when `None`.
    pub text: Option<Rgba>,
}

/// What a box is, for one frame.
#[derive(Clone, Copy, Default, Debug)]
pub struct Spec<'a> {
    pub id: Id,
    pub flow: Flow,
    pub width: Length,
    pub height: Length,

    /// Left, top, right and bottom padding inside the box, in pixels.
    pub pad: [i32; 4],

    /// The text shown, up to a `##` mark if it has one.
    pub text: &'a str,

    /// Where the text sits across the box's inner width.
    pub align: Align,
    pub face: Face,
    pub look: Look,

    /// How the box looks while the pointer is over it.
    pub hovered: Option<Look>,

    /// How the box looks while it is pressed.
    pub pressed: Option<Look>,

    /// How the box looks while it has keyboard focus.
    pub focused: Option<Look>,
    pub radius: i32,
    pub clip: bool,

    /// Takes the box out of the flow and puts it at this offset from its parent.
    pub float: Option<Point>,

    /// The box can be clicked.
    pub click: bool,

    /// The box can take keyboard focus.
    pub focus: bool,

    /// The box takes the wheel.
    pub scroll: bool,

    /// The box takes typed text, as a text field does.
    pub types: bool,

    /// The pointer's shape while the box is hovered.
    pub cursor: Option<Cursor>,
}

/// What happened to a box in this frame.
#[derive(Clone, Copy, PartialEq, Default, Debug)]
pub struct Signal {
    pub id: Id,

    /// Where the box was in the last frame.
    pub rect: Rect,
    pub hovered: bool,

    /// The left button went down on the box in this frame.
    pub pressed: bool,

    /// The left button is down and went down on the box.
    pub held: bool,

    /// The left button went down and came up on the box.
    pub clicked: bool,
    pub double_clicked: bool,
    pub right_clicked: bool,
    pub middle_clicked: bool,

    /// Pointer travel in pixels in this frame, while held.
    pub dragged: (f64, f64),

    /// Wheel travel in notches in this frame, across and down.
    pub scrolled: (f64, f64),

    /// The touchpad pinches of this frame, on a box that shows an
    /// app-drawn pane.
    pub pinched: Option<Pinch>,

    /// The pointer in pixels inside the box, while hovered or held.
    pub at: Option<(f64, f64)>,
    pub focused: bool,

    /// Enter or Space while focused.
    pub activated: bool,
}

/// The touchpad pinches of one frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Pinch {
    /// The factor the pinches scaled by, all multiplied together.
    pub scale: f64,

    /// The point the last pinch centred on, in pixels inside the box.
    pub at: (f64, f64),
}

/// What a `rows` box built.
#[derive(Clone, PartialEq, Debug)]
pub struct RowsSignal {
    pub signal: Signal,

    /// The rows in view.
    pub visible: Range<usize>,
}

/// The cell of each font size, in pixels.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Metrics {
    /// The cell of `Face::Chrome`, `Face::ChromeBold` and `Face::Icon`.
    pub cell: Size,

    /// The cell of `Face::Menu` and `Face::MenuBold`.
    pub large_cell: Size,
}

impl Metrics {
    fn cell(&self, face: Face) -> Size {
        match face {
            Face::Chrome | Face::ChromeBold | Face::Icon => self.cell,
            Face::Menu | Face::MenuBold => self.large_cell,
        }
    }
}

/// Everything a frame is built from.
#[derive(Clone, Debug)]
pub struct FrameInput {
    /// The window's size in pixels.
    pub window: Size,

    /// The window's scale in 120ths, so 150 is a scale of 1.25.
    pub scale: u32,
    pub metrics: Metrics,

    /// Milliseconds since the app started.
    pub now_ms: u64,

    /// The refresh rate of the output the window shows on, in millihertz.
    pub refresh_millihertz: Option<u32>,
    pub events: Vec<Event>,

    /// The clipboard's text, as una last read it.
    pub clipboard: Option<String>,

    /// The MIME types of the clipboard's offer.
    pub clipboard_types: Vec<String>,

    /// The primary selection's text, as una last read it.
    pub primary: Option<String>,

    /// The MIME types of the primary selection's offer.
    pub primary_types: Vec<String>,
}

/// What the frame wants from the window. The loop reads it after `end`.
#[derive(Default, Debug)]
pub struct Requests {
    /// The pointer's shape, or `Some(None)` to hide the pointer.
    pub cursor: Option<Option<Cursor>>,
    pub title: Option<String>,

    /// Another frame is wanted at once, as while something animates.
    pub again: bool,

    /// Another frame is wanted at this time.
    pub wake_at: Option<u64>,

    /// Another frame is to be painted at this time, and none built while
    /// the window is hidden, as for an animation that steps slowly.
    pub paint_at: Option<u64>,
    pub close: bool,

    /// The text of `offer_clipboard`, when it came from `Ui::set_clipboard`.
    pub clipboard: Option<String>,

    /// An offer to put on the clipboard.
    pub offer_clipboard: Option<SelectionOffer>,

    /// MIME types to read from the clipboard's offer, each with the file
    /// descriptor its data is written to.
    pub receive_clipboard: Vec<(String, OwnedFd)>,

    /// The text of `offer_primary`, when it came from `Ui::set_primary`.
    pub primary: Option<String>,

    /// An offer to put on the primary selection.
    pub offer_primary: Option<SelectionOffer>,

    /// MIME types to read from the primary selection's offer, each with
    /// the file descriptor its data is written to.
    pub receive_primary: Vec<(String, OwnedFd)>,

    /// An input method is wanted, with the caret at this rectangle.
    pub text_input: Option<Rect>,

    /// The app's settings layer, to replace the one laid over una's file.
    pub settings_layer: Option<SettingsLayer>,

    /// Whether the compositor is to pass every key chord to the window.
    pub inhibit_shortcuts: Option<bool>,
}

/// An offer of a selection in `types`, from `Ui::offer_clipboard` or
/// `Ui::offer_primary`.
pub struct SelectionOffer {
    pub types: Vec<String>,

    /// Writes the data in a type to the write end of a pipe.
    pub source: Source,
}

/// What writes an offer's data, from `Ui::offer_clipboard`.
type Source = Box<dyn FnMut(&str, OwnedFd)>;

impl std::fmt::Debug for SelectionOffer {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("SelectionOffer")
            .field("types", &self.types)
            .finish_non_exhaustive()
    }
}

/// The text types una offers, and reads in this order of preference.
pub(crate) const TEXT_TYPES: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

/// A source that writes `text` in any type, on a thread of its own so a
/// slow reader holds up nothing.
fn text_source(text: &str) -> impl FnMut(&str, OwnedFd) + 'static {
    let bytes: std::sync::Arc<[u8]> = text.as_bytes().into();
    move |_, fd| {
        let bytes = bytes.clone();
        std::thread::spawn(move || {
            // the app that asks may have made the pipe non-blocking
            if rustix::io::ioctl_fionbio(&fd, false).is_ok() {
                let _ = std::fs::File::from(fd).write_all(&bytes);
            }
        });
    }
}

/// A set of boxes drawn above the ones below it, and hit before them.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Layer {
    Window,
    Popup,
    Modal,
    Tooltip,
}

/// What the app draws inside a box, from `Ui::draw`.
type Draw = Box<dyn FnOnce(&mut Scene, Rect)>;

/// One box of a built frame.
struct Node {
    id: Id,
    layer: Layer,
    parent: Option<usize>,
    first_child: Option<usize>,
    last_child: Option<usize>,
    next_sibling: Option<usize>,
    flow: Flow,

    /// The width, then the height.
    length: [Length; 2],
    pad: [i32; 4],
    text: String,
    align: Align,
    face: Face,

    /// The look for this frame, after the fade between states.
    look: Look,
    radius: i32,
    clip: bool,
    float: Option<Point>,
    click: bool,
    focus: bool,
    scroll: bool,
    types: bool,
    cursor: Option<Cursor>,
    rect: Rect,

    /// The part of `rect` no clipping ancestor cuts off.
    visible: Rect,

    /// The app-drawn pane this box shows.
    surface: Option<Shown>,

    /// The image this box shows, and its size.
    image: Option<(ImageId, Size)>,

    /// The box takes every key while focused, Tab and command chords
    /// included, as a terminal does.
    terminal: bool,

    /// The box takes every press and release while focused, Tab
    /// included, and no repeat. A command chord with Ctrl, Alt or Super
    /// still runs its command.
    raw: bool,

    /// A hit search stops at the box, as it does at a box on `Popup`.
    stops: bool,

    /// The box cuts its children along its flow to its inner length, so
    /// text that does not fit ends in an ellipsis.
    cut: bool,

    draw: Option<Draw>,
}

impl Node {
    fn new(layer: Layer, parent: Option<usize>, spec: &Spec, look: Look) -> Node {
        Node {
            id: spec.id,
            layer,
            parent,
            first_child: None,
            last_child: None,
            next_sibling: None,
            flow: spec.flow,
            length: [spec.width, spec.height],
            pad: spec.pad,
            text: shown(spec.text).to_string(),
            align: spec.align,
            face: spec.face,
            look,
            radius: spec.radius,
            clip: spec.clip,
            float: spec.float,
            click: spec.click,
            focus: spec.focus,
            scroll: spec.scroll,
            types: spec.types,
            cursor: spec.cursor,
            rect: Rect::default(),
            visible: Rect::default(),
            surface: None,
            image: None,
            terminal: false,
            raw: false,
            stops: false,
            cut: false,
            draw: None,
        }
    }
}

/// The children of `parent`, in the order they were built.
fn children(boxes: &[Node], parent: usize) -> impl Iterator<Item = usize> + '_ {
    std::iter::successors(boxes[parent].first_child, |&child| {
        boxes[child].next_sibling
    })
}

/// A laid out frame's boxes, kept for hit testing and `rect`.
#[derive(Default)]
struct Tree {
    boxes: Vec<Node>,

    /// The boxes in the order they are drawn: by layer, then as built.
    order: Vec<usize>,
    index: HashMap<Id, usize>,
    roots: [Option<usize>; 4],

    /// The commands the build declared, in the order it declared them.
    commands: Vec<Command>,

    /// The boxes the build called `Ui::take_keys` for.
    key_takers: HashSet<Id>,

    /// The boxes that take Tab in place of moving focus.
    tab_takers: HashSet<Id>,

    /// The boxes the build called `Ui::dropped` for while a drag of
    /// their payload's type went on.
    drop_takers: HashSet<Id>,
}

impl Tree {
    fn find(&self, id: Id) -> Option<&Node> {
        self.index.get(&id).map(|&index| &self.boxes[index])
    }
}

/// State kept for one id, with the build that last touched it.
struct Slot {
    value: Box<dyn Any>,
    touched: Cell<u64>,
}

/// A value stepping toward a target at a steady rate.
#[derive(Clone, Copy)]
struct Anim {
    value: f32,
    target: f32,
    ms: u64,
}

impl Anim {
    /// Steps toward `target`, covering 0 to 1 in `span_ms`.
    fn toward(&mut self, target: f32, now_ms: u64, span_ms: f32) {
        // at rest, the time since the last step passed with
        // nothing to move, and moving starts now
        if self.value == self.target {
            self.ms = now_ms;
        }
        self.target = target;
        let travel = now_ms.saturating_sub(self.ms) as f32 / span_ms;
        self.value = if self.value < target {
            (self.value + travel).min(target)
        } else {
            (self.value - travel).max(target)
        };
        self.ms = now_ms;
    }
}

/// The fade from one look to the next.
#[derive(Clone, Copy)]
struct Fade {
    from: Look,
    to: Look,
    progress: Anim,
}

impl Fade {
    fn shown(&self) -> Look {
        let t = self.progress.value;
        if t >= 1.0 {
            return self.to;
        }
        Look {
            fill: mix_some(self.from.fill, self.to.fill, t),
            border: mix_some(self.from.border, self.to.border, t),
            text: mix_some(self.from.text, self.to.text, t),
        }
    }
}

/// A colour that is missing at one end fades from or to its own clear.
fn mix_some(from: Option<Rgba>, to: Option<Rgba>, t: f32) -> Option<Rgba> {
    let clear = |[red, green, blue, _]: Rgba| [red, green, blue, 0.0];
    match (from, to) {
        (None, None) => None,
        (Some(from), Some(to)) => Some(mix(from, to, t)),
        (Some(from), None) => Some(mix(from, clear(from), t)),
        (None, Some(to)) => Some(mix(clear(to), to, t)),
    }
}

/// The part of a label that is shown: all of it up to a `##` mark.
fn shown(label: &str) -> &str {
    label.find("##").map_or(label, |mark| &label[..mark])
}

fn hash(seed: u64, value: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    seed.hash(&mut hasher);
    value.hash(&mut hasher);
    hasher.finish()
}

/// The tree of boxes of one window, rebuilt every frame.
pub struct Ui {
    palette: Palette,
    window: Size,

    /// The window's scale in 120ths.
    scale: u32,
    metrics: Metrics,
    now_ms: u64,
    refresh_millihertz: Option<u32>,
    events: Vec<Event>,
    clipboard: Option<String>,
    clipboard_types: Vec<String>,
    primary: Option<String>,
    primary_types: Vec<String>,

    /// The number of builds begun, which stamps the state each touches.
    builds: u64,
    boxes: Vec<Node>,
    roots: [Option<usize>; 4],
    parent: usize,

    /// What the ids made at this point are hashed with: the nearest
    /// ancestor's id, with every `keyed` key since mixed in.
    seeds: Vec<u64>,
    ids: HashSet<Id>,
    last: Tree,
    state: HashMap<(Id, TypeId), Slot>,
    route: Route,
    requests: Requests,
    asked_close: Cell<bool>,

    /// The style widgets are built in, set by `Ui::style`.
    style: Style,

    /// Widgets are built inside `Ui::disabled`.
    disabled: bool,

    /// The modifier for the pane bar and for moving a pane, from the settings.
    settings_pane_modifier: Modifier,

    /// The app's own pane modifier, which overrides the settings'.
    pane_modifier: Option<Modifier>,

    /// Whether `Ui::panes` declares `pane.close`.
    pane_close_command: bool,

    /// The marks the app has set on panes in this build.
    pane_marks: HashMap<usize, Mark>,

    /// The one menu that is open.
    menu: Option<overlay::Menu>,

    /// The commands this build has declared.
    commands: Vec<Command>,

    /// The command groups this build has declared.
    groups: Vec<Group>,

    /// The completions this build has declared.
    completions: Vec<Completion>,

    /// The index in `groups` of the group being built.
    group: Option<usize>,

    /// The number of palette rows declared when the build first read
    /// `Ui::palette_query` inside the group the palette shows.
    query_read: Cell<Option<usize>>,

    /// The boxes this build has called `Ui::take_keys` for.
    key_takers: HashSet<Id>,

    /// The boxes this build has taken Tab for.
    tab_takers: HashSet<Id>,

    /// The drop sites this build has built.
    drop_takers: HashSet<Id>,

    /// Each `text` view of this build, with the width of its cell and
    /// what `Ui::text_columns` gave for it during the build.
    text_widths: Vec<(Id, i32, Option<usize>)>,

    /// The chords the settings give to commands, by id.
    chords: HashMap<String, Option<Chord>>,

    /// The id of the command that runs in this build.
    running: Option<String>,
    command_palette: Option<CommandPalette>,

    /// The palette that ran `running`, for `Ui::palette_query` to read.
    running_from: Option<CommandPalette>,
    images: Images,

    /// The app's waker, which a folder's worker thread wakes the window
    /// with. Without one, folders are listed on the frame's thread.
    waker: Option<Waker>,

    /// The file the file picker remembers its history and folder in, or
    /// `None` to remember nothing past the picker.
    picker_memory: Option<PathBuf>,
    picking: Option<pick::Picking>,

    /// The fonts the window draws with, or `None` until `App` gives them.
    fonts: Option<Fonts>,
}

impl Default for Ui {
    fn default() -> Ui {
        Ui::new()
    }
}

impl Ui {
    /// A `Ui` with the built-in palette, `Palette::default()`.
    pub fn new() -> Ui {
        let none = Size {
            width: 0,
            height: 0,
        };
        Ui {
            palette: Palette::default(),
            window: none,
            scale: 120,
            metrics: Metrics {
                cell: none,
                large_cell: none,
            },
            now_ms: 0,
            refresh_millihertz: None,
            events: Vec::new(),
            clipboard: None,
            clipboard_types: Vec::new(),
            primary: None,
            primary_types: Vec::new(),
            builds: 0,
            boxes: Vec::new(),
            roots: [None; 4],
            parent: 0,
            seeds: Vec::new(),
            ids: HashSet::new(),
            last: Tree::default(),
            state: HashMap::new(),
            route: Route::default(),
            requests: Requests::default(),
            asked_close: Cell::new(false),
            style: Style::small(&Palette::default()),
            disabled: false,
            settings_pane_modifier: Modifier::Ctrl,
            pane_modifier: None,
            pane_close_command: true,
            pane_marks: HashMap::new(),
            menu: None,
            commands: Vec::new(),
            groups: Vec::new(),
            completions: Vec::new(),
            group: None,
            query_read: Cell::new(None),
            key_takers: HashSet::new(),
            tab_takers: HashSet::new(),
            drop_takers: HashSet::new(),
            text_widths: Vec::new(),
            chords: HashMap::new(),
            running: None,
            command_palette: None,
            running_from: None,
            images: Images::default(),
            waker: None,
            picker_memory: None,
            picking: None,
            fonts: None,
        }
    }

    /// Runs one frame of `build` and draws it. A frame with events is
    /// built again with no events, and so is a frame in which an
    /// app-drawn pane or a `text` view changed size, and the last build
    /// is drawn.
    pub fn frame(&mut self, input: FrameInput, mut build: impl FnMut(&mut Ui)) -> Scene {
        let twice = !input.events.is_empty();
        let (window, scale, metrics, now_ms) =
            (input.window, input.scale, input.metrics, input.now_ms);
        self.begin(input);
        build(self);
        self.build_palette();
        self.finish();
        let mut again = |ui: &mut Ui| {
            let input = FrameInput {
                window,
                scale,
                metrics,
                now_ms,
                refresh_millihertz: ui.refresh_millihertz,
                events: Vec::new(),
                clipboard: ui.clipboard.take(),
                clipboard_types: std::mem::take(&mut ui.clipboard_types),
                primary: ui.primary.take(),
                primary_types: std::mem::take(&mut ui.primary_types),
            };
            ui.begin(input);
            build(ui);
            ui.build_palette();
            ui.finish();
        };
        if twice {
            again(self);
        }
        if self.surface_resized() || self.text_resized() {
            again(self);
        }
        self.end()
    }

    /// Starts one build: routes `input`'s events to the last build's boxes
    /// and opens the root box.
    fn begin(&mut self, input: FrameInput) {
        self.window = input.window;
        self.scale = input.scale;
        self.metrics = input.metrics;
        self.now_ms = input.now_ms;
        self.refresh_millihertz = input.refresh_millihertz;
        self.events = input.events;
        self.clipboard = input.clipboard;
        self.clipboard_types = input.clipboard_types;
        self.primary = input.primary;
        self.primary_types = input.primary_types;
        self.builds += 1;
        self.asked_close.set(false);
        self.running = self.route.run.take();
        self.commands.clear();
        self.groups.clear();
        self.completions.clear();
        self.group = None;
        self.query_read.set(None);
        self.pane_marks.clear();
        self.key_takers.clear();
        self.tab_takers.clear();
        self.drop_takers.clear();
        self.text_widths.clear();
        self.route.take(&self.events, &self.last);
        self.boxes.clear();
        self.roots = [None; 4];
        self.ids.clear();
        self.seeds.clear();
        self.seeds.push(0);
        self.style = Style::small(&self.palette);
        self.disabled = false;
        self.parent = self.push_root(Layer::Window);
        self.boxes[self.parent].look.fill = Some(self.palette.background);
    }

    /// Draws the last build.
    fn end(&mut self) -> Scene {
        if self.surface_resized() || self.text_resized() {
            self.requests.again = true;
        }
        self.place_surfaces();
        draw::draw(&mut self.last, self.metrics)
    }

    /// Lays the build out and keeps it as the last build.
    fn finish(&mut self) {
        layout::layout(&mut self.boxes, self.metrics);
        let boxes = std::mem::take(&mut self.boxes);
        let mut order: Vec<usize> = (0..boxes.len()).collect();
        order.sort_by_key(|&i| boxes[i].layer);
        let index = (boxes.iter().enumerate())
            .filter(|(_, node)| node.id != Id::NONE)
            .map(|(i, node)| (node.id, i))
            .collect();
        self.last = Tree {
            boxes,
            order,
            index,
            roots: self.roots,
            commands: std::mem::take(&mut self.commands),
            key_takers: std::mem::take(&mut self.key_takers),
            tab_takers: std::mem::take(&mut self.tab_takers),
            drop_takers: std::mem::take(&mut self.drop_takers),
        };
        let builds = self.builds;
        self.menu.take_if(|menu| menu.built != builds);
        self.picking.take_if(|picking| picking.built != builds);
        self.state.retain(|_, slot| slot.touched.get() == builds);
        self.route.forget_missing(&self.last);
        if let Some(cursor) = self.route.cursor(&self.last) {
            self.requests.cursor = Some(cursor);
        }
        if self.route.close && !self.asked_close.get() {
            self.requests.close = true;
        }
    }

    /// The window's scale in 120ths, so 150 is a scale of 1.25.
    pub fn scale(&self) -> u32 {
        self.scale
    }

    pub fn palette(&self) -> &Palette {
        &self.palette
    }

    pub fn set_palette(&mut self, palette: Palette) {
        self.palette = palette;
    }

    fn push_root(&mut self, layer: Layer) -> usize {
        let spec = Spec {
            width: Length::Px(self.window.width),
            height: Length::Px(self.window.height),
            clip: true,
            ..Spec::default()
        };
        self.boxes
            .push(Node::new(layer, None, &spec, Look::default()));
        self.roots[layer as usize] = Some(self.boxes.len() - 1);
        self.boxes.len() - 1
    }

    fn push(&mut self, spec: &Spec) -> usize {
        let mut spec = *spec;
        if spec.id != Id::NONE && !self.ids.insert(spec.id) {
            if cfg!(debug_assertions) {
                panic!("two boxes in one frame have the id {:?}", spec.id);
            }
            spec.id = Id::NONE;
        }
        let look = self.look(&spec);
        let parent = self.parent;
        let index = self.boxes.len();
        let layer = self.boxes[parent].layer;
        self.boxes.push(Node::new(layer, Some(parent), &spec, look));
        match self.boxes[parent].last_child {
            Some(last) => self.boxes[last].next_sibling = Some(index),
            None => self.boxes[parent].first_child = Some(index),
        }
        self.boxes[parent].last_child = Some(index);
        index
    }

    /// The look of a box in its state now, faded from its last, with the
    /// text colour always set.
    fn look(&mut self, spec: &Spec) -> Look {
        let foreground = self.palette.foreground;
        let with_text = |look: Look| Look {
            text: Some(look.text.unwrap_or(foreground)),
            ..look
        };
        let id = spec.id;
        if id == Id::NONE
            || (spec.hovered.is_none() && spec.pressed.is_none() && spec.focused.is_none())
        {
            return with_text(spec.look);
        }
        let states = [
            (self.route.capture == id, spec.pressed),
            (self.route.hovered(id), spec.hovered),
            (self.route.focus == id, spec.focused),
        ];
        let target = (states.into_iter())
            .find_map(|(on, look)| look.filter(|_| on))
            .unwrap_or(spec.look);
        let target = with_text(target);
        let now_ms = self.now_ms;
        let mut fade = self.kept::<Fade>(id).unwrap_or(Fade {
            from: target,
            to: target,
            progress: Anim {
                value: 1.0,
                target: 1.0,
                ms: now_ms,
            },
        });
        if target != fade.to {
            fade.from = fade.shown();
            fade.to = target;
            fade.progress.value = 0.0;
            fade.progress.target = 0.0;
        }
        fade.progress.toward(1.0, now_ms, ANIMATE_MS);
        if fade.progress.value < 1.0 {
            self.requests.again = true;
        }
        self.set_state(id, fade);
        fade.shown()
    }

    fn signal(&self, id: Id) -> Signal {
        if id == Id::NONE {
            return Signal::default();
        }
        self.route.signal(id, self.rect(id).unwrap_or_default())
    }

    pub fn leaf(&mut self, spec: Spec) -> Signal {
        let index = self.push(&spec);
        self.signal(self.boxes[index].id)
    }

    pub fn group(&mut self, spec: Spec, children: impl FnOnce(&mut Ui)) -> Signal {
        let index = self.push(&spec);
        let id = self.boxes[index].id;
        let signal = self.signal(id);
        let parent = std::mem::replace(&mut self.parent, index);
        if id != Id::NONE {
            self.seeds.push(id.0);
        }
        children(self);
        if id != Id::NONE {
            self.seeds.pop();
        }
        self.parent = parent;
        signal
    }

    /// Builds `children` on `layer`, as children of that layer's root,
    /// which is the size of the window.
    pub fn layer(&mut self, layer: Layer, children: impl FnOnce(&mut Ui)) {
        let root = match self.roots[layer as usize] {
            Some(root) => root,
            None => self.push_root(layer),
        };
        let parent = std::mem::replace(&mut self.parent, root);
        children(self);
        self.parent = parent;
    }

    /// An id from the nearest ancestor with an id and `label`. Only the part
    /// of `label` from a `##` mark on is hashed, when it has one.
    pub fn id(&self, label: &str) -> Id {
        let hashed = label.find("##").map_or(label, |mark| &label[mark..]);
        let seed = self.seeds.last().copied().unwrap_or(0);
        Id(hash(seed, hashed).max(1))
    }

    /// Runs `children` with `key` mixed into every id made inside.
    pub fn keyed<K: Hash>(&mut self, key: K, children: impl FnOnce(&mut Ui)) {
        let seed = self.seeds.last().copied().unwrap_or(0);
        self.seeds.push(hash(seed, key));
        children(self);
        self.seeds.pop();
    }

    /// Where the box with this id was in the last frame.
    pub fn rect(&self, id: Id) -> Option<Rect> {
        self.last.find(id).map(|node| node.rect)
    }

    /// Runs `draw` when the box with this id is drawn, with the box's
    /// rectangle in pixels. The shapes it pushes are clipped to the box.
    /// Does nothing when no box built so far in this frame has the id.
    pub fn draw(&mut self, id: Id, draw: impl FnOnce(&mut Scene, Rect) + 'static) {
        if let Some(node) = self.boxes.iter_mut().rev().find(|node| node.id == id) {
            node.draw = Some(Box::new(draw));
        }
    }

    fn kept<T: Clone + 'static>(&self, id: Id) -> Option<T> {
        let slot = self.state.get(&(id, TypeId::of::<T>()))?;
        slot.touched.set(self.builds);
        slot.value.downcast_ref::<T>().cloned()
    }

    /// The state kept for this id, or its default.
    pub fn state<T: Clone + Default + 'static>(&self, id: Id) -> T {
        self.kept(id).unwrap_or_default()
    }

    /// Keeps `value` for this id. State lives as long as a frame keeps touching it.
    pub fn set_state<T: Clone + 'static>(&mut self, id: Id, value: T) {
        if id == Id::NONE {
            return;
        }
        let slot = Slot {
            value: Box::new(value),
            touched: Cell::new(self.builds),
        };
        self.state.insert((id, TypeId::of::<T>()), slot);
    }

    /// Steps a value toward `target` and asks for another frame until it arrives.
    pub fn animate(&mut self, id: Id, target: f32) -> f32 {
        self.animate_over(id, target, ANIMATE_MS)
    }

    /// `animate`, covering 0 to 1 in `span_ms`.
    pub(crate) fn animate_over(&mut self, id: Id, target: f32, span_ms: f32) -> f32 {
        let now_ms = self.now_ms;
        let mut anim = self.kept::<Anim>(id).unwrap_or(Anim {
            value: target,
            target,
            ms: now_ms,
        });
        anim.toward(target, now_ms, span_ms);
        if anim.value != target {
            self.requests.again = true;
        }
        self.set_state(id, anim);
        anim.value
    }

    /// The key presses meant for the box with this id, if it has focus. They
    /// are removed, so nothing else sees them. While the box has focus, a
    /// key with no Ctrl, Alt or Super comes here before a command bound to it.
    /// A pane marked by `Surface::set_raw_keys` gets its releases here too.
    pub fn take_keys(&mut self, id: Id) -> Vec<KeyEvent> {
        if id != Id::NONE {
            self.key_takers.insert(id);
        }
        if id == Id::NONE || id != self.route.focus {
            return Vec::new();
        }
        let mut keys = Vec::new();
        self.route.input.retain(|typed| match typed {
            Typed::Key(key) => {
                keys.push(key.clone());
                false
            }
            Typed::Text(_) => true,
        });
        keys
    }

    /// The text typed or committed for the box with this id, if it has focus.
    pub fn take_text(&mut self, id: Id) -> String {
        if id == Id::NONE || id != self.route.focus {
            return String::new();
        }
        let mut text = String::new();
        self.route.input.retain(|typed| match typed {
            Typed::Text(typed) => {
                text.push_str(typed);
                false
            }
            Typed::Key(_) => true,
        });
        text
    }

    /// The key presses and text for the box with this id, if it has focus,
    /// in the order they came. They are removed, so nothing else sees them.
    fn take_typed(&mut self, id: Id) -> Vec<Typed> {
        if id == Id::NONE || id != self.route.focus {
            return Vec::new();
        }
        std::mem::take(&mut self.route.input)
    }

    /// The modifier keys held now.
    pub fn mods(&self) -> Mods {
        self.route.mods
    }

    /// The lock keys that are on now.
    pub fn locks(&self) -> Locks {
        self.route.locks
    }

    /// How the compositor repeats a held key, or `None` when it repeats
    /// none.
    pub fn key_repeat(&self) -> Option<KeyRepeat> {
        self.route.repeat
    }

    /// The raw codes of the keys held now, in the order they went down.
    pub fn held_keys(&self) -> &[u32] {
        &self.route.held
    }

    /// Milliseconds since the app started, as of this frame.
    pub fn now_ms(&self) -> u64 {
        self.now_ms
    }

    /// The refresh rate in millihertz of the output the window shows on,
    /// or `None` until the compositor says which output that is.
    pub fn refresh_millihertz(&self) -> Option<u32> {
        self.refresh_millihertz
    }

    /// Holds an image of `width` by `height` pixels, from straight-alpha
    /// RGBA bytes, until the last clone of the `Image` drops.
    ///
    /// # Panics
    ///
    /// When `rgba` is not four bytes per pixel.
    pub fn load_image(&mut self, width: u32, height: u32, rgba: &[u8]) -> Image {
        self.images.load(width, height, rgba)
    }

    /// The images for the loop to upload to the painter and free.
    pub(crate) fn images(&mut self) -> &mut Images {
        &mut self.images
    }

    pub fn set_title(&mut self, title: &str) {
        self.requests.title = Some(title.to_string());
    }

    /// Asks for a frame at this time, for a rule that waits.
    pub fn wake_at(&mut self, ms: u64) {
        let wake_at = self.requests.wake_at.map_or(ms, |earlier| earlier.min(ms));
        self.requests.wake_at = Some(wake_at);
    }

    /// Asks for a frame to be painted at this time, for an animation.
    pub(crate) fn paint_at(&mut self, ms: u64) {
        let paint_at = self.requests.paint_at.map_or(ms, |earlier| earlier.min(ms));
        self.requests.paint_at = Some(paint_at);
    }

    /// The text an input method is composing for the focused box.
    pub fn composing(&self, id: Id) -> Option<&str> {
        let composing = self.route.composing.as_str();
        (id != Id::NONE && id == self.route.focus && !composing.is_empty()).then_some(composing)
    }

    /// Every event of this build, for an app that wants them raw.
    pub fn events(&self) -> &[Event] {
        &self.events
    }

    pub fn focus(&mut self, id: Id) {
        self.route.focus = id;
    }

    /// Whether the focused box takes typed text, as a field, an editor or
    /// a terminal does. It answers from the last build's boxes, as the keys
    /// of this build were routed.
    pub fn typing(&self) -> bool {
        (self.route.focused(&self.last)).is_some_and(|node| node.types || node.terminal || node.raw)
    }

    /// Whether the last build had boxes on `Layer::Popup` or `Layer::Modal`,
    /// such as an open menu, dialog, palette or file picker.
    pub fn overlay_open(&self) -> bool {
        [Layer::Popup, Layer::Modal].into_iter().any(|layer| {
            self.last.roots[layer as usize]
                .is_some_and(|root| self.last.boxes[root].first_child.is_some())
        })
    }

    /// Whether the compositor asked the window to close in this build.
    /// Calling it keeps una from closing the window on its own.
    pub fn close_requested(&self) -> bool {
        self.asked_close.set(true);
        self.route.close
    }

    /// Replaces the app's settings layer, for an app that watches its own
    /// file. `App` lays it over una's settings after this frame.
    pub fn set_settings_layer(&mut self, layer: SettingsLayer) {
        self.requests.settings_layer = Some(layer);
    }

    /// Asks the compositor to pass every key chord to the window while it
    /// has focus, or to take its own chords again. A compositor without
    /// the protocol for it keeps its chords.
    pub fn inhibit_shortcuts(&mut self, inhibit: bool) {
        self.requests.inhibit_shortcuts = Some(inhibit);
    }

    /// Ends `App::run` after this frame.
    pub fn close(&mut self) {
        self.requests.close = true;
    }

    /// The clipboard's text, as una last read it.
    pub fn clipboard(&self) -> Option<&str> {
        self.clipboard.as_deref()
    }

    pub fn set_clipboard(&mut self, text: &str) {
        let types = TEXT_TYPES.map(str::to_string).to_vec();
        self.offer_clipboard(types, text_source(text));
        self.clipboard = Some(text.to_string());
        self.requests.clipboard = Some(text.to_string());
    }

    /// The MIME types of the clipboard's offer, such as `image/png`.
    pub fn clipboard_types(&self) -> &[String] {
        &self.clipboard_types
    }

    /// The read end of a pipe the clipboard's data in `mime` arrives on,
    /// or `None` when the clipboard has no `mime`.
    pub fn receive_clipboard(&mut self, mime: &str) -> Option<OwnedFd> {
        let (reader, writer) = std::io::pipe().ok()?;
        self.receive_clipboard_into(mime, writer.into())
            .then(|| reader.into())
    }

    /// Has the clipboard's data in `mime` written to `fd`, or closes `fd`
    /// and returns false when the clipboard has no `mime`.
    pub fn receive_clipboard_into(&mut self, mime: &str, fd: OwnedFd) -> bool {
        if !self.clipboard_types.iter().any(|offered| offered == mime) {
            return false;
        }
        self.requests.receive_clipboard.push((mime.to_string(), fd));
        true
    }

    /// Puts an offer of `types` on the clipboard, until another offer
    /// replaces it. una calls `source` with the type another app asks for
    /// and the write end of a pipe to write it to. `source` runs on the
    /// window's thread, so a source that writes more than a pipe holds
    /// writes on another thread.
    pub fn offer_clipboard(
        &mut self,
        types: Vec<String>,
        source: impl FnMut(&str, OwnedFd) + 'static,
    ) {
        self.clipboard = None;
        self.clipboard_types = types.clone();
        self.requests.clipboard = None;
        self.requests.offer_clipboard = Some(SelectionOffer {
            types,
            source: Box::new(source),
        });
    }

    /// The primary selection's text, as una last read it.
    pub fn primary(&self) -> Option<&str> {
        self.primary.as_deref()
    }

    pub fn set_primary(&mut self, text: &str) {
        let types = TEXT_TYPES.map(str::to_string).to_vec();
        self.offer_primary(types, text_source(text));
        self.primary = Some(text.to_string());
        self.requests.primary = Some(text.to_string());
    }

    /// The MIME types of the primary selection's offer.
    pub fn primary_types(&self) -> &[String] {
        &self.primary_types
    }

    /// The read end of a pipe the primary selection's data in `mime`
    /// arrives on, or `None` when the primary selection has no `mime`.
    pub fn receive_primary(&mut self, mime: &str) -> Option<OwnedFd> {
        let (reader, writer) = std::io::pipe().ok()?;
        self.receive_primary_into(mime, writer.into())
            .then(|| reader.into())
    }

    /// `receive_clipboard_into`, for the primary selection.
    pub fn receive_primary_into(&mut self, mime: &str, fd: OwnedFd) -> bool {
        if !self.primary_types.iter().any(|offered| offered == mime) {
            return false;
        }
        self.requests.receive_primary.push((mime.to_string(), fd));
        true
    }

    /// `offer_clipboard`, for the primary selection.
    pub fn offer_primary(
        &mut self,
        types: Vec<String>,
        source: impl FnMut(&str, OwnedFd) + 'static,
    ) {
        self.primary = None;
        self.primary_types = types.clone();
        self.requests.primary = None;
        self.requests.offer_primary = Some(SelectionOffer {
            types,
            source: Box::new(source),
        });
    }

    pub fn take_requests(&mut self) -> Requests {
        std::mem::take(&mut self.requests)
    }

    pub(crate) fn set_fonts(&mut self, fonts: Fonts) {
        self.fonts = Some(fonts);
    }

    /// The fonts `App` gave.
    ///
    /// # Panics
    ///
    /// When no fonts were given.
    pub(crate) fn fonts(&mut self) -> &mut Fonts {
        (self.fonts.as_mut()).expect("App gives the Ui its fonts before the first frame")
    }

    pub(crate) fn set_waker(&mut self, waker: Waker) {
        self.waker = Some(waker);
    }

    pub(crate) fn set_picker_memory(&mut self, path: Option<PathBuf>) {
        self.picker_memory = path;
    }
}

#[cfg(test)]
mod tests {
    use super::test::{self, frame, frames};
    use super::*;
    use crate::input::Key;
    use crate::scene::Shape;

    const WINDOW: Size = Size {
        width: 1000,
        height: 800,
    };

    fn text(text: &str) -> Spec<'_> {
        Spec {
            text,
            width: Length::Text,
            height: Length::Text,
            ..Spec::default()
        }
    }

    fn read_all(pipe: OwnedFd) -> String {
        let mut text = String::new();
        std::io::Read::read_to_string(&mut std::fs::File::from(pipe), &mut text).unwrap();
        text
    }

    #[test]
    fn an_offer_with_no_text_lists_its_types_and_leaves_no_clipboard_text() {
        let mut seen = Vec::new();
        let steps = vec![(0, Vec::new()), (1, Vec::new())];
        test::frames_with_selections(WINDOW, [Some("old"), None], steps, |ui| {
            seen.push((
                ui.clipboard().map(str::to_string),
                ui.clipboard_types().len(),
            ));
            if ui.now_ms() == 0 {
                ui.offer_clipboard(vec!["image/png".to_string()], |_, _| {});
            }
        });
        assert_eq!(seen[0], (Some("old".to_string()), 3));
        assert_eq!(seen.last(), Some(&(None, 1)));
    }

    #[test]
    fn a_receive_gives_a_pipe_only_for_a_type_the_clipboard_has() {
        let mut ui = Ui::new();
        ui.clipboard_types = vec!["image/png".to_string()];
        assert!(ui.receive_clipboard("text/plain").is_none());
        let reader = ui.receive_clipboard("image/png").unwrap();
        let (mime, writer) = ui.take_requests().receive_clipboard.pop().unwrap();
        assert_eq!(mime, "image/png");
        std::fs::File::from(writer).write_all(b"png").unwrap();
        assert_eq!(read_all(reader), "png");
    }

    #[test]
    fn a_receive_into_passes_the_apps_fd_on_only_for_a_type_the_selection_has() {
        let mut ui = Ui::new();
        ui.clipboard_types = vec!["image/png".to_string()];
        ui.primary_types = vec!["text/plain".to_string()];
        let (_, writer) = std::io::pipe().unwrap();
        assert!(!ui.receive_clipboard_into("text/plain", writer.into()));
        let (reader, writer) = std::io::pipe().unwrap();
        assert!(ui.receive_clipboard_into("image/png", writer.into()));
        let (primary_reader, primary_writer) = std::io::pipe().unwrap();
        assert!(ui.receive_primary_into("text/plain", primary_writer.into()));
        let mut requests = ui.take_requests();
        let (mime, fd) = requests.receive_clipboard.pop().unwrap();
        assert_eq!(mime, "image/png");
        assert!(requests.receive_clipboard.is_empty());
        std::fs::File::from(fd).write_all(b"png").unwrap();
        assert_eq!(read_all(reader.into()), "png");
        let (mime, fd) = requests.receive_primary.pop().unwrap();
        assert_eq!(mime, "text/plain");
        std::fs::File::from(fd).write_all(b"text").unwrap();
        assert_eq!(read_all(primary_reader.into()), "text");
    }

    #[test]
    fn set_clipboard_offers_the_text_types_and_writes_the_text_to_each_pipe() {
        let mut ui = Ui::new();
        ui.set_clipboard("copied");
        assert_eq!(ui.clipboard(), Some("copied"));
        let requests = ui.take_requests();
        assert_eq!(requests.clipboard.as_deref(), Some("copied"));
        let mut offer = requests.offer_clipboard.unwrap();
        assert_eq!(offer.types, TEXT_TYPES);
        let (reader, writer) = std::io::pipe().unwrap();
        (offer.source)("text/plain", writer.into());
        assert_eq!(read_all(reader.into()), "copied");
    }

    #[test]
    fn scale_is_the_window_scale_in_120ths_the_frame_was_given() {
        let mut ui = Ui::new();
        let mut seen = Vec::new();
        for scale in [120, 150] {
            let input = FrameInput {
                window: WINDOW,
                scale,
                metrics: test::metrics(),
                now_ms: 0,
                refresh_millihertz: None,
                events: Vec::new(),
                clipboard: None,
                clipboard_types: Vec::new(),
                primary: None,
                primary_types: Vec::new(),
            };
            ui.frame(input, |ui| seen.push(ui.scale()));
        }
        assert_eq!(seen, [120, 150]);
    }

    #[test]
    fn draw_runs_with_the_box_rectangle_and_its_shapes_are_clipped_to_the_box() {
        let seen = std::rc::Rc::new(Cell::new(None));
        let frame = frame(WINDOW, |ui| {
            ui.leaf(text("before"));
            let id = ui.id("bar");
            ui.leaf(Spec {
                id,
                width: Length::Px(200),
                height: Length::Px(30),
                ..Spec::default()
            });
            let seen = seen.clone();
            ui.draw(id, move |scene, rect| {
                seen.set(Some(rect));
                scene.shapes.push(Shape::Line {
                    from: Point { x: 0, y: 0 },
                    to: Point { x: 1000, y: 1000 },
                    width: 1,
                    color: [1.0; 4],
                });
            });
        });
        let bar = Rect {
            x: 0,
            y: 20,
            width: 200,
            height: 30,
        };
        assert_eq!(seen.get(), Some(bar));
        let shapes = &frame.scene.shapes;
        let clip = (shapes.iter())
            .position(|shape| matches!(shape, Shape::Clip { rect } if *rect == bar))
            .unwrap();
        assert!(matches!(shapes[clip + 1], Shape::Line { .. }));
        assert!(matches!(shapes[clip + 2], Shape::Unclip));
    }

    #[test]
    fn draw_for_an_id_no_box_has_draws_nothing() {
        let frame = frame(WINDOW, |ui| {
            let id = ui.id("missing");
            ui.draw(id, |scene, _| {
                scene.shapes.push(Shape::Rect {
                    rect: Rect::default(),
                    color: [1.0; 4],
                })
            });
        });
        let empty = super::test::frame(WINDOW, |_| {});
        assert_eq!(frame.scene.shapes.len(), empty.scene.shapes.len());
    }

    #[test]
    fn a_label_with_a_mark_shows_the_part_before_it_and_is_known_by_the_part_after() {
        let mut ids = Vec::new();
        frame(WINDOW, |ui| {
            ids = vec![
                ui.id("Open##file"),
                ui.id("Save##file"),
                ui.id("Open##edit"),
            ];
            ui.leaf(Spec {
                id: ids[0],
                ..text("Open##file")
            });
        });
        assert_eq!(ids[0], ids[1]);
        assert_ne!(ids[0], ids[2]);
        let frame = frame(WINDOW, |ui| {
            ui.leaf(text("Open##file"));
        });
        assert_eq!(frame.rect_of("Open").width, 40);
    }

    #[test]
    fn an_id_is_made_from_the_nearest_ancestor_with_an_id() {
        let mut ids = Vec::new();
        frame(WINDOW, |ui| {
            let outer = ui.id("outer");
            let top = ui.id("item");
            ui.group(
                Spec {
                    id: outer,
                    ..Spec::default()
                },
                |ui| {
                    let inner = ui.id("item");
                    ui.group(Spec::default(), |ui| ids.push(ui.id("item")));
                    ids.extend([top, inner]);
                },
            );
        });
        assert_eq!(ids[0], ids[2]);
        assert_ne!(ids[1], ids[2]);
    }

    #[test]
    fn keyed_gives_the_same_label_a_different_id_per_key() {
        let mut ids = Vec::new();
        frame(WINDOW, |ui| {
            for key in ["a", "b", "a"] {
                ui.keyed(key, |ui| ids.push(ui.id("row")));
            }
            ids.push(ui.id("row"));
        });
        assert_ne!(ids[0], ids[1]);
        assert_eq!(ids[0], ids[2]);
        assert_ne!(ids[0], ids[3]);
    }

    #[test]
    #[should_panic(expected = "two boxes in one frame")]
    fn two_boxes_with_one_id_panic_in_a_debug_build() {
        frame(WINDOW, |ui| {
            let id = ui.id("twice");
            ui.leaf(Spec {
                id,
                ..Spec::default()
            });
            ui.leaf(Spec {
                id,
                ..Spec::default()
            });
        });
    }

    #[test]
    fn state_is_kept_while_frames_touch_it_and_dropped_after_one_that_does_not() {
        let mut seen = Vec::new();
        let mut step = 0;
        frames(WINDOW, vec![(0, vec![]); 4], |ui| {
            let id = ui.id("counter");
            match step {
                0 => ui.set_state(id, 7u32),
                1 => seen.push(ui.state::<u32>(id)),
                2 => {}
                _ => seen.push(ui.state::<u32>(id)),
            }
            step += 1;
        });
        assert_eq!(seen, [7, 0]);
    }

    #[test]
    fn state_of_one_type_does_not_answer_for_another() {
        frame(WINDOW, |ui| {
            let id = ui.id("box");
            ui.set_state(id, 3u32);
            assert_eq!(ui.state::<u32>(id), 3);
            assert_eq!(ui.state::<i64>(id), 0);
            ui.set_state(Id::NONE, 5u32);
            assert_eq!(ui.state::<u32>(Id::NONE), 0);
        });
    }

    #[test]
    fn rect_gives_where_a_box_was_in_the_last_frame() {
        let mut rects = Vec::new();
        frames(WINDOW, vec![(0, vec![]); 2], |ui| {
            let id = ui.id("box");
            rects.push(ui.rect(id));
            ui.leaf(Spec {
                id,
                width: Length::Px(30),
                height: Length::Px(40),
                ..Spec::default()
            });
        });
        let placed = Rect {
            x: 0,
            y: 0,
            width: 30,
            height: 40,
        };
        assert_eq!(rects, [None, Some(placed)]);
    }

    #[test]
    fn animate_covers_the_range_in_a_tenth_of_a_second_and_asks_for_frames_until_it_arrives() {
        let steps = vec![(0, vec![]), (1000, vec![]), (1050, vec![]), (1100, vec![])];
        let mut values = Vec::new();
        let mut target = 0.0;
        let frames = frames(WINDOW, steps, |ui| {
            let id = ui.id("fade");
            values.push(ui.animate(id, target));
            target = 1.0;
        });
        assert_eq!(values, [0.0, 0.0, 0.5, 1.0]);
        let again: Vec<bool> = frames.iter().map(|frame| frame.requests.again).collect();
        assert_eq!(again, [false, true, true, false]);
    }

    #[test]
    fn animate_moves_only_when_the_time_has_moved() {
        let mut values = Vec::new();
        let mut target = 0.0;
        frames(
            WINDOW,
            vec![(0, vec![]), (10, vec![]), (10, vec![])],
            |ui| {
                let id = ui.id("fade");
                values.push(ui.animate(id, target));
                target = 1.0;
            },
        );
        assert_eq!(values, [0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_frame_draws_the_background_then_each_box_in_build_order() {
        let red = [1.0, 0.0, 0.0, 1.0];
        let blue = [0.0, 0.0, 1.0, 1.0];
        let frame = frame(WINDOW, |ui| {
            ui.group(
                Spec {
                    width: Length::Px(200),
                    height: Length::Px(100),
                    pad: [5, 5, 5, 5],
                    look: Look {
                        fill: Some(red),
                        ..Look::default()
                    },
                    radius: 4,
                    clip: true,
                    ..Spec::default()
                },
                |ui| {
                    ui.leaf(Spec {
                        width: Length::Px(50),
                        height: Length::Text,
                        text: "hi",
                        align: Align::End,
                        look: Look {
                            text: Some(blue),
                            ..Look::default()
                        },
                        ..Spec::default()
                    });
                },
            );
        });
        let background = Palette::default().background;
        let shapes = &frame.scene.shapes;
        assert_eq!(shapes.len(), 7);
        assert!(
            matches!(shapes[0], Shape::Clip { rect } if rect.width == 1000 && rect.height == 800)
        );
        assert!(
            matches!(shapes[1], Shape::Rect { rect, color } if rect.width == 1000 && color == background)
        );
        assert!(
            matches!(shapes[2], Shape::Clip { rect } if rect == Rect { x: 0, y: 0, width: 210, height: 110 })
        );
        assert!(matches!(
            shapes[3],
            Shape::Rounded { rect, radius: 4, fill, .. } if rect.width == 210 && fill == red
        ));
        assert!(matches!(
            &shapes[4],
            Shape::Text { at, text, color, .. } if *at == Point { x: 35, y: 5 } && text == "hi" && *color == blue
        ));
        assert!(matches!(shapes[5], Shape::Unclip));
        assert!(matches!(shapes[6], Shape::Unclip));
    }

    #[test]
    fn text_with_the_default_look_is_drawn_in_the_palettes_foreground() {
        let frame = frame(WINDOW, |ui| {
            ui.leaf(text("plain"));
        });
        let foreground = Palette::default().foreground;
        assert!(frame.scene.shapes.iter().any(|shape| matches!(
            shape,
            Shape::Text { text, color, .. } if text == "plain" && *color == foreground
        )));
    }

    #[test]
    fn a_border_without_a_radius_is_drawn_as_four_lines_over_the_fill() {
        let frame = frame(WINDOW, |ui| {
            ui.leaf(Spec {
                width: Length::Px(40),
                height: Length::Px(30),
                look: Look {
                    fill: Some([1.0; 4]),
                    border: Some([0.5; 4]),
                    ..Look::default()
                },
                ..Spec::default()
            });
        });
        let rects: Vec<(Rect, Rgba)> = (frame.scene.shapes.iter())
            .filter_map(|shape| match shape {
                Shape::Rect { rect, color } => Some((*rect, *color)),
                _ => None,
            })
            .skip(1)
            .collect();
        assert_eq!(rects.len(), 5);
        assert_eq!(rects[0].1, [1.0; 4]);
        assert!(rects[1..].iter().all(|(_, color)| *color == [0.5; 4]));
        assert_eq!(rects[1].0.width, 40);
    }

    #[test]
    fn text_wider_than_its_box_is_cut_with_an_ellipsis_and_centred_text_sits_in_the_middle() {
        let frame = frame(WINDOW, |ui| {
            ui.leaf(Spec {
                width: Length::Px(50),
                height: Length::Text,
                text: "a long label",
                ..Spec::default()
            });
            ui.leaf(Spec {
                width: Length::Px(50),
                height: Length::Text,
                text: "ab",
                align: Align::Center,
                ..Spec::default()
            });
        });
        let texts: Vec<(Point, &str)> = (frame.scene.shapes.iter())
            .filter_map(|shape| match shape {
                Shape::Text { at, text, .. } => Some((*at, text.as_str())),
                _ => None,
            })
            .collect();
        assert_eq!(texts[0], (Point { x: 0, y: 0 }, "a lo…"));
        assert_eq!(texts[1], (Point { x: 15, y: 20 }, "ab"));
    }

    #[test]
    fn a_menu_face_is_measured_in_the_large_cell() {
        let frame = frame(WINDOW, |ui| {
            ui.leaf(Spec {
                face: Face::Menu,
                width: Length::Cells(3),
                ..text("menu")
            });
        });
        assert_eq!(frame.rect_of("menu").width, 36);
        assert_eq!(frame.rect_of("menu").height, 25);
    }

    #[test]
    fn requests_gather_the_title_the_earliest_wake_and_a_close() {
        let frames = frames(WINDOW, vec![(0, vec![]), (5, vec![])], |ui| {
            if ui.now_ms() == 0 {
                ui.set_title("una");
                ui.wake_at(500);
                ui.wake_at(300);
            } else {
                ui.close();
            }
        });
        assert_eq!(frames[0].requests.title.as_deref(), Some("una"));
        assert_eq!(frames[0].requests.wake_at, Some(300));
        assert!(!frames[0].requests.close);
        assert_eq!(frames[1].requests.title, None);
        assert!(frames[1].requests.close);
    }

    #[test]
    fn a_shortcuts_request_keeps_the_last_call_of_its_frame_and_no_later_frame_sees_it() {
        let frames = frames(WINDOW, vec![(0, vec![]), (5, vec![])], |ui| {
            if ui.now_ms() == 0 {
                ui.inhibit_shortcuts(false);
                ui.inhibit_shortcuts(true);
            }
        });
        assert_eq!(frames[0].requests.inhibit_shortcuts, Some(true));
        assert_eq!(frames[1].requests.inhibit_shortcuts, None);
    }

    #[test]
    fn una_closes_the_window_unless_the_app_asks_about_a_close_request() {
        let close = vec![(0, vec![Event::CloseRequested])];
        let frames_unasked = frames(WINDOW, close.clone(), |_| {});
        assert!(frames_unasked[0].requests.close);
        let mut asked = Vec::new();
        let frames_asked = frames(WINDOW, close, |ui| asked.push(ui.close_requested()));
        assert!(!frames_asked[0].requests.close);
        assert_eq!(asked, [true, false]);
    }

    /// The fill of the first rectangle drawn at `rect`.
    fn fill_at(frame: &test::Frame, at: Rect) -> Option<Rgba> {
        frame.scene.shapes.iter().find_map(|shape| match shape {
            Shape::Rect { rect, color } if *rect == at => Some(*color),
            _ => None,
        })
    }

    #[test]
    fn the_hover_and_press_looks_fade_in_over_a_tenth_of_a_second() {
        let plain = [0.0, 0.0, 0.0, 1.0];
        let hovered = [1.0, 0.0, 0.0, 1.0];
        let pressed = [0.0, 1.0, 0.0, 1.0];
        let steps = vec![
            (0, vec![]),
            (0, vec![test::move_to((10.0, 10.0))]),
            (50, vec![]),
            (100, vec![]),
            (100, vec![test::press((10.0, 10.0), 100)]),
            (200, vec![]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            let fill = |color| Look {
                fill: Some(color),
                ..Look::default()
            };
            ui.leaf(Spec {
                id: ui.id("button"),
                width: Length::Px(40),
                height: Length::Px(20),
                click: true,
                look: fill(plain),
                hovered: Some(fill(hovered)),
                pressed: Some(fill(pressed)),
                ..Spec::default()
            });
        });
        let at = Rect {
            x: 0,
            y: 0,
            width: 40,
            height: 20,
        };
        let fills: Vec<Option<Rgba>> = frames.iter().map(|frame| fill_at(frame, at)).collect();
        let halfway = mix(plain, hovered, 0.5);
        assert_eq!(
            fills,
            [plain, plain, halfway, hovered, hovered, pressed].map(Some)
        );
        let again: Vec<bool> = frames.iter().map(|frame| frame.requests.again).collect();
        assert_eq!(again, [false, true, true, false, true, false]);
    }

    #[test]
    fn the_focused_look_shows_only_when_no_hover_or_press_look_holds() {
        let focused = [0.0, 0.0, 1.0, 1.0];
        let steps = vec![
            (0, vec![]),
            (0, vec![Event::Key(test::key(crate::input::Key::Tab))]),
            (100, vec![]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.leaf(Spec {
                id: ui.id("field"),
                width: Length::Px(40),
                height: Length::Px(20),
                focus: true,
                focused: Some(Look {
                    border: Some(focused),
                    ..Look::default()
                }),
                ..Spec::default()
            });
        });
        let at = Rect {
            x: 0,
            y: 0,
            width: 40,
            height: 1,
        };
        assert_eq!(fill_at(&frames[0], at), None);
        assert_eq!(fill_at(&frames[2], at), Some(focused));
    }

    #[test]
    fn a_click_changes_what_the_same_frame_draws() {
        let mut count = 0;
        let steps = vec![(0, vec![]), (10, test::click((10.0, 30.0), 10))];
        let frames = frames(WINDOW, steps, |ui| {
            let label = format!("clicked {count} times");
            ui.leaf(text(&label));
            let button = ui.leaf(Spec {
                id: ui.id("Click"),
                click: true,
                ..text("Click")
            });
            if button.clicked {
                count += 1;
            }
        });
        assert_eq!(count, 1);
        frames[0].rect_of("clicked 0 times");
        frames[1].rect_of("clicked 1 times");
        assert!(
            frames[1].scene.shapes.iter().any(
                |shape| matches!(shape, Shape::Text { text, .. } if text == "clicked 1 times")
            )
        );
    }

    #[test]
    fn the_test_frame_has_the_cells_the_issue_names() {
        assert_eq!(
            test::metrics().cell,
            Size {
                width: 10,
                height: 20
            }
        );
        assert_eq!(
            test::metrics().large_cell,
            Size {
                width: 12,
                height: 25
            }
        );
    }

    #[test]
    fn typing_is_true_while_a_field_has_focus_and_false_on_a_button() {
        let tab = Event::Key(test::key(Key::Tab));
        let steps = vec![(0, vec![]), (1, vec![tab.clone()]), (2, vec![tab])];
        let mut seen = Vec::new();
        let mut text = String::new();
        frames(WINDOW, steps, |ui| {
            seen.push((ui.now_ms(), ui.typing()));
            let id = ui.id("field");
            ui.field(id, &mut text, "");
            ui.button("ok");
        });
        assert_eq!(
            seen,
            [(0, false), (1, true), (1, true), (2, false), (2, false)]
        );
    }

    #[test]
    fn the_palette_counts_as_an_open_overlay_and_its_filter_field_as_typing() {
        let steps = vec![
            (0, vec![]),
            (1, vec![test::chord("ctrl+shift+p")]),
            (2, vec![]),
        ];
        let mut seen = Vec::new();
        frames(WINDOW, steps, |ui| {
            seen.push((ui.overlay_open(), ui.typing()));
        });
        assert_eq!(seen.first(), Some(&(false, false)));
        assert_eq!(seen.last(), Some(&(true, true)));
    }

    #[test]
    fn overlay_open_reports_a_menu_from_the_build_after_it_opens_until_it_closes() {
        let escape = Event::Key(test::key(Key::Escape));
        let steps = vec![(0, vec![]), (1, vec![]), (2, vec![escape]), (3, vec![])];
        let mut seen = Vec::new();
        frames(WINDOW, steps, |ui| {
            seen.push(ui.overlay_open());
            let id = ui.id("menu");
            if ui.now_ms() == 0 {
                ui.open_menu(id, Point { x: 10, y: 10 });
            }
            ui.menu(id, &[MenuEntry::new("Cut")]);
        });
        assert_eq!(seen, [false, true, true, false, false]);
    }
}
