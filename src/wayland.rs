use std::os::fd::OwnedFd;

use calloop::{EventLoop, LoopHandle};
use khronos_egl as egl;
use smithay_client_toolkit::compositor::{
    CompositorHandler, CompositorState, FrameCallbackData, Region,
};
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::seat::keyboard::{
    self, KeyboardHandler, Keysym, Modifiers, RawModifiers, RepeatInfo,
};
use smithay_client_toolkit::seat::pointer::{
    AxisScroll, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, CursorIcon, PointerEvent, PointerEventKind,
    PointerHandler, ThemeSpec, ThemedPointer,
};
use smithay_client_toolkit::seat::{Capability, SeatHandler, SeatState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::window::{
    Window as XdgWindow, WindowConfigure, WindowDecorations, WindowHandler,
};
use smithay_client_toolkit::shm::{Shm, ShmHandler};
use smithay_client_toolkit::subcompositor::SubcompositorState;
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_keyboard::WlKeyboard;
use wayland_client::protocol::wl_output::{Transform, WlOutput};
use wayland_client::protocol::wl_pointer::{AxisRelativeDirection, AxisSource, WlPointer};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy, QueueHandle};
use wayland_egl::WlEglSurface;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    self, WpFractionalScaleV1,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;
use xkbcommon::xkb;

mod dmabuf;
mod pinch;
mod selection;
mod shortcuts;
mod surfaces;
mod text_input;

use dmabuf::Dmabufs;
use pinch::Pinches;
use selection::Selections;
pub(crate) use selection::{CLIPBOARD, PRIMARY};
use shortcuts::Shortcuts;
use surfaces::Surfaces;
use text_input::TextInput;

use crate::app::Error;
use crate::grid::Rect;
use crate::input::{Button, Cursor, Event, Key, KeyEvent, KeyRepeat, Locks, Mods, ScrollSource};
use crate::ui::SelectionOffer;

/// The logical size a window has until the compositor gives it one.
const FIRST_SIZE: (u32, u32) = (800, 500);

/// A scale of 1, in the 120ths `wp_fractional_scale_v1` sends.
const ONE: u32 = 120;

/// The logical distance of wheel travel that counts as one notch.
const NOTCH_DISTANCE: f64 = 15.0;

/// What an xkb key code adds to the evdev code `wl_keyboard` sends.
const XKB_OFFSET: u32 = 8;

/// The one toplevel window una paints, and the connection it lives on.
pub(crate) struct Window {
    // first, as fields drop in order and the EGL surface must go before
    // the wl_surface under it
    gl: Gl,
    connection: Connection,
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    shm: Shm,
    queue: QueueHandle<Window>,
    loop_handle: LoopHandle<'static, Window>,
    compositor: CompositorState,
    _shell: XdgShell,
    window: XdgWindow,

    viewport: WpViewport,
    fractional_scale: Option<WpFractionalScaleV1>,

    /// The logical size, from the last configure.
    size: (u32, u32),

    /// The scale in 120ths.
    scale: u32,

    /// The outputs the window shows on, in the order it entered them.
    entered: Vec<WlOutput>,
    pacing: Pacing,

    /// The events not yet taken by a frame.
    events: Vec<Event>,
    keyboard: Option<WlKeyboard>,

    /// The compositor's keymap, read again to find a key's unmodified
    /// symbol.
    keymap: Option<xkb::Keymap>,

    /// The keymap's active layout.
    layout: u32,
    mods: Mods,
    locks: Locks,
    pointer: Option<ThemedPointer>,
    held: Held,
    pinches: Pinches,

    /// The pointer's shape, or `None` while it is hidden, set again each
    /// time the pointer enters.
    cursor: Option<Cursor>,
    selections: Selections,
    text_input: TextInput,
    shortcuts: Shortcuts,
    surfaces: Surfaces,
    dmabufs: Dmabufs,
}

impl Window {
    pub(crate) fn open(
        app_id: &str,
        event_loop: &EventLoop<'static, Window>,
    ) -> Result<Window, Error> {
        let connection =
            Connection::connect_to_env().map_err(|error| Error::Connect(error.to_string()))?;
        let (globals, mut event_queue) =
            registry_queue_init(&connection).map_err(|error| Error::Connect(error.to_string()))?;
        let queue = event_queue.handle();

        let compositor =
            CompositorState::bind(&globals, &queue).map_err(|_| Error::Missing("wl_compositor"))?;
        if compositor.wl_compositor().version() < 4 {
            return Err(Error::Missing("wl_compositor version 4"));
        }
        let shell = XdgShell::bind(&globals, &queue).map_err(|_| Error::Missing("xdg_wm_base"))?;
        let shm = Shm::bind(&globals, &queue).map_err(|_| Error::Missing("wl_shm"))?;
        let subcompositor =
            SubcompositorState::bind(compositor.wl_compositor().clone(), &globals, &queue)
                .map_err(|_| Error::Missing("wl_subcompositor"))?;
        let viewporter: WpViewporter =
            (globals.bind(&queue, 1..=1, Silent)).map_err(|_| Error::Missing("wp_viewporter"))?;
        let fractional_manager: Option<WpFractionalScaleManagerV1> =
            globals.bind(&queue, 1..=1, Silent).ok();

        let surface = compositor.create_surface(&queue);
        let viewport = viewporter.get_viewport(&surface, &queue, Silent);
        let fractional_scale = (fractional_manager.as_ref())
            .map(|manager| manager.get_fractional_scale(&surface, &queue, FractionalScale));
        let window = shell.create_window(surface, WindowDecorations::RequestServer, &queue);
        window.set_app_id(app_id);
        window.commit();

        let selections = Selections::bind(&globals, &queue);
        let text_input = TextInput::bind(&globals, &queue);
        let pinches = Pinches::bind(&globals, &queue);
        let shortcuts = Shortcuts::bind(&globals, &queue);
        let gl = Gl::new(&connection)?;
        let surfaces = Surfaces::new(subcompositor, viewporter);
        let dmabufs = Dmabufs::bind(&globals, &queue);
        let mut window = Window {
            gl,
            connection,
            registry: RegistryState::new(&globals),
            outputs: OutputState::new(&globals, &queue),
            seats: SeatState::new(&globals, &queue),
            shm,
            queue,
            loop_handle: event_loop.handle(),
            compositor,
            _shell: shell,
            window,
            viewport,
            fractional_scale,
            size: FIRST_SIZE,
            scale: ONE,
            entered: Vec::new(),
            pacing: Pacing::default(),
            events: Vec::new(),
            keyboard: None,
            keymap: None,
            layout: 0,
            mods: Mods::default(),
            locks: Locks::default(),
            pointer: None,
            held: Held::default(),
            pinches,
            cursor: Some(Cursor::Default),
            selections,
            text_input,
            shortcuts,
            surfaces,
            dmabufs,
        };

        // a round trip, so the dmabuf formats are known before the
        // app's first frame
        if window.dmabufs.offered() {
            (event_queue.roundtrip(&mut window))
                .map_err(|error| Error::Connect(error.to_string()))?;
            window.dmabufs.take_modifiers();
        }
        WaylandSource::new(window.connection.clone(), event_queue)
            .insert(event_loop.handle())
            .map_err(|error| Error::Connect(error.error.to_string()))?;
        Ok(window)
    }

    /// The formats and modifiers the compositor accepts for a dmabuf.
    pub(crate) fn dmabuf_formats(&self) -> &[(u32, u64)] {
        &self.dmabufs.formats
    }

    pub(crate) fn set_title(&self, title: &str) {
        self.window.set_title(title);
    }

    /// Asks for a frame to be built as soon as it may be, painted or
    /// not.
    pub(crate) fn request_frame(&mut self) {
        self.pacing.wanted = true;
    }

    /// Asks for a frame to be built and painted once the compositor
    /// answers the last frame's callback.
    pub(crate) fn request_paint(&mut self) {
        self.pacing.repaint = true;
    }

    /// What frame should run at `now_ms`, if any.
    pub(crate) fn frame_due(&self, now_ms: u64) -> Option<Due> {
        self.pacing.due(now_ms)
    }

    /// When a wanted frame is built without its paint, if one is wanted
    /// while a callback is out.
    pub(crate) fn build_deadline(&self) -> Option<u64> {
        self.pacing.build_deadline()
    }

    /// The buffer's size in pixels.
    pub(crate) fn buffer_size(&self) -> (i32, i32) {
        let (width, height) = self.size;
        (
            physical(width, self.scale) as i32,
            physical(height, self.scale) as i32,
        )
    }

    /// Makes the window's buffer current at its size, and asks for the
    /// next frame callback. Returns the buffer's size in pixels.
    pub(crate) fn begin_frame(&mut self, now_ms: u64) -> Result<(i32, i32), Error> {
        let (width, height) = self.size;
        self.viewport.set_destination(width as i32, height as i32);
        let buffer = self.buffer_size();
        let surface = self.window.wl_surface();
        surface.frame(&self.queue, FrameCallbackData(surface.clone()));
        self.gl.make_current(surface, buffer)?;
        self.pacing.painted(now_ms);
        Ok(buffer)
    }

    /// Records a frame built and not painted, so one is painted once the
    /// callback arrives.
    pub(crate) fn built_unpainted(&mut self) {
        self.pacing.built();
    }

    /// The scale in 120ths.
    pub(crate) fn scale(&self) -> u32 {
        self.scale
    }

    /// The highest refresh rate in millihertz of the outputs the window
    /// shows on.
    pub(crate) fn refresh_millihertz(&self) -> Option<u32> {
        self.entered
            .iter()
            .filter_map(|output| self.outputs.info(output))
            .filter_map(|info| info.modes.into_iter().find(|mode| mode.current))
            .filter_map(|mode| u32::try_from(mode.refresh_rate).ok())
            .filter(|&refresh| refresh > 0)
            .max()
    }

    /// Hands the GL functions to their new owner.
    ///
    /// # Panics
    ///
    /// Before the first `begin_frame`, or on a second call.
    pub(crate) fn take_gl(&mut self) -> glow::Context {
        self.gl.glow.take().expect("a frame has begun")
    }

    /// The events queued since the last call.
    pub(crate) fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    /// The text of selection `which`, as una last read or set it.
    pub(crate) fn selection_text(&self, which: usize) -> Option<String> {
        self.selections.text(which)
    }

    /// The MIME types of the offer on selection `which`.
    pub(crate) fn selection_types(&self, which: usize) -> Vec<String> {
        self.selections.types(which)
    }

    /// Puts `offer` on selection `which`, with `text` as the text una
    /// keeps for it.
    pub(crate) fn offer_selection(
        &mut self,
        which: usize,
        offer: SelectionOffer,
        text: Option<String>,
    ) {
        self.selections.offer(&self.queue, which, offer, text);
    }

    /// Has the offer on selection `which` write its data in `mime` to
    /// `pipe`.
    pub(crate) fn receive_selection(&mut self, which: usize, mime: String, pipe: OwnedFd) {
        self.selections.receive(which, mime, pipe);
    }

    pub(crate) fn set_cursor(&mut self, cursor: Option<Cursor>) {
        if cursor != self.cursor {
            self.cursor = cursor;
            self.show_cursor();
        }
    }

    fn show_cursor(&self) {
        let Some(pointer) = &self.pointer else {
            return;
        };
        match self.cursor {
            // a theme that lacks the shape leaves the last one showing
            Some(cursor) => _ = pointer.set_cursor(&self.connection, cursor_icon(cursor)),
            None => _ = pointer.hide_cursor(),
        }
    }

    fn push(&mut self, event: Event) {
        self.events.push(event);
        self.request_frame();
    }

    fn push_key(&mut self, event: keyboard::KeyEvent, pressed: bool, repeat: bool) {
        let unmodified = (self.keymap.as_ref())
            .and_then(|keymap| {
                let code = keyboard::KeyCode::new(event.raw_code + XKB_OFFSET);
                (keymap.key_get_syms_by_level(code, self.layout, 0).first()).copied()
            })
            .unwrap_or(event.keysym);
        self.push(Event::Key(KeyEvent {
            key: key(unmodified),
            code: event.raw_code,
            text: typed(event.utf8),
            mods: self.mods,
            pressed,
            repeat,
        }));
    }

    /// Marks the window opaque except over `holes`, which are in pixels.
    pub(crate) fn set_opaque_region(&self, holes: impl Iterator<Item = Rect>) {
        let Ok(region) = Region::new(&self.compositor) else {
            return;
        };
        let (width, height) = self.size;
        region.add(0, 0, width as i32, height as i32);
        for hole in holes {
            // grown outward to whole logical units, so the region never
            // covers a clear pixel
            let hole = logical(hole, self.scale);
            region.subtract(hole.x, hole.y, hole.width, hole.height);
        }
        self.window
            .wl_surface()
            .set_opaque_region(Some(region.wl_region()));
    }

    /// Swaps the buffer, which commits the surface.
    pub(crate) fn finish_frame(&mut self) -> Result<(), Error> {
        self.gl.swap()
    }

    fn set_scale(&mut self, scale: u32) {
        if scale != self.scale {
            self.scale = scale;
            self.request_frame();
        }
    }
}

/// How long a frame callback may stay out before a wanted frame is built
/// without waiting for it.
//
// a compositor sends no callback for a window it hides, so past this the
// window counts as hidden. while it shows, callbacks come within a frame
// or two, and input that arrives between them waits for the next one, so
// a mouse that reports at 1000 Hz still builds one frame per callback
const HIDDEN_MS: u64 = 100;

/// What the loop does with a frame that is due.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Due {
    /// Build the frame, paint it and commit it.
    Paint,

    /// Build the frame and apply its requests, and paint nothing.
    Build,
}

/// When the window builds frames and when it paints them.
#[derive(Default)]
struct Pacing {
    configured: bool,

    /// Whether something asked for a frame since the last build.
    wanted: bool,

    /// Whether a frame is to be painted once the last callback arrives.
    repaint: bool,

    /// Whether the last painted frame's callback is still out.
    waiting: bool,

    /// When the last painted frame began.
    painted_ms: u64,
}

impl Pacing {
    fn due(&self, now_ms: u64) -> Option<Due> {
        if !self.configured {
            None
        } else if !self.waiting {
            (self.wanted || self.repaint).then_some(Due::Paint)
        } else {
            self.build_deadline()
                .filter(|&at| now_ms >= at)
                .map(|_| Due::Build)
        }
    }

    fn build_deadline(&self) -> Option<u64> {
        (self.configured && self.wanted && self.waiting).then_some(self.painted_ms + HIDDEN_MS)
    }

    fn painted(&mut self, now_ms: u64) {
        self.wanted = false;
        self.repaint = false;
        self.waiting = true;
        self.painted_ms = now_ms;
    }

    fn built(&mut self) {
        self.wanted = false;
        self.repaint = true;
    }
}

/// `logical` pixels at `scale` 120ths, rounded half away from zero as
/// `wp_fractional_scale_v1` asks.
fn physical(logical: u32, scale: u32) -> u32 {
    (logical * scale + ONE / 2) / ONE
}

/// A rectangle in pixels, in logical units at `scale` 120ths, grown
/// outward to whole units.
fn logical(rect: Rect, scale: u32) -> Rect {
    let scale = scale as i64;
    let down = |px: i32| (px as i64 * ONE as i64).div_euclid(scale) as i32;
    let up = |px: i32| (px as i64 * ONE as i64 + scale - 1).div_euclid(scale) as i32;
    let (left, top) = (down(rect.x), down(rect.y));
    Rect {
        x: left,
        y: top,
        width: up(rect.right()) - left,
        height: up(rect.bottom()) - top,
    }
}

/// A position in logical units at `scale` 120ths, in pixels.
fn physical_at((x, y): (f64, f64), scale: u32) -> (f64, f64) {
    let factor = scale as f64 / ONE as f64;
    (x * factor, y * factor)
}

/// The `Key` for a key symbol taken with no modifier applied.
fn key(symbol: Keysym) -> Key {
    let f1 = Keysym::F1.raw();
    if (f1..f1 + 12).contains(&symbol.raw()) {
        return Key::Function((symbol.raw() - f1 + 1) as u8);
    }
    match symbol {
        Keysym::Return | Keysym::KP_Enter => Key::Enter,
        Keysym::Escape => Key::Escape,
        Keysym::Tab => Key::Tab,
        Keysym::space => Key::Space,
        Keysym::BackSpace => Key::Backspace,
        Keysym::Delete | Keysym::KP_Delete => Key::Delete,
        Keysym::Left | Keysym::KP_Left => Key::Left,
        Keysym::Right | Keysym::KP_Right => Key::Right,
        Keysym::Up | Keysym::KP_Up => Key::Up,
        Keysym::Down | Keysym::KP_Down => Key::Down,
        Keysym::Home | Keysym::KP_Home => Key::Home,
        Keysym::End | Keysym::KP_End => Key::End,
        Keysym::Page_Up | Keysym::KP_Page_Up => Key::PageUp,
        Keysym::Page_Down | Keysym::KP_Page_Down => Key::PageDown,
        _ => match symbol.key_char() {
            Some(character) if !character.is_control() => Key::Char(character),
            _ => Key::Other,
        },
    }
}

/// The text a key typed, or `None` for a key that types no printable
/// text, as Escape or Ctrl+A.
fn typed(utf8: Option<String>) -> Option<String> {
    utf8.filter(|text| !text.is_empty() && !text.chars().all(char::is_control))
}

/// Wheel travel on one axis in notches, from the notches a wheel sends
/// in 120ths, in whole notches, or as a distance in logical units.
fn notches(distance: f64, discrete: i32, value120: i32) -> f64 {
    if value120 != 0 {
        value120 as f64 / 120.0
    } else if discrete != 0 {
        discrete as f64
    } else {
        distance / NOTCH_DISTANCE
    }
}

/// The scroll of one pointer frame at `at`, or `None` for a frame with
/// neither travel nor a stop.
fn scroll(
    at: (f64, f64),
    horizontal: AxisScroll,
    vertical: AxisScroll,
    source: Option<AxisSource>,
    scale: u32,
) -> Option<Event> {
    let rows = notches(vertical.absolute, vertical.discrete, vertical.value120);
    let columns = notches(
        horizontal.absolute,
        horizontal.discrete,
        horizontal.value120,
    );
    let stop = (horizontal.stop, vertical.stop);
    if rows == 0.0 && columns == 0.0 && !stop.0 && !stop.1 {
        return None;
    }

    // a compositor before version 8 of wl_pointer sends whole notches
    // and no value120
    let steps = |axis: AxisScroll| match axis.value120 {
        0 => axis.discrete * 120,
        value120 => value120,
    };
    let steps = (steps(horizontal), steps(vertical));
    let source = match source {
        Some(AxisSource::Wheel) => ScrollSource::Wheel,
        Some(AxisSource::Finger) => ScrollSource::Finger,
        Some(AxisSource::WheelTilt) => ScrollSource::WheelTilt,
        Some(_) => ScrollSource::Continuous,
        None if steps != (0, 0) => ScrollSource::Wheel,
        None => ScrollSource::Continuous,
    };
    let inverted = [horizontal, vertical]
        .iter()
        .any(|axis| axis.relative_direction == Some(AxisRelativeDirection::Inverted));
    Some(Event::Scroll {
        at,
        rows,
        columns,
        source,
        steps,
        distance: physical_at((horizontal.absolute, vertical.absolute), scale),
        stop,
        inverted,
    })
}

fn button(code: u32) -> Button {
    match code {
        BTN_LEFT => Button::Left,
        BTN_RIGHT => Button::Right,
        BTN_MIDDLE => Button::Middle,
        _ => Button::Other(code),
    }
}

fn cursor_icon(cursor: Cursor) -> CursorIcon {
    match cursor {
        Cursor::Default => CursorIcon::Default,
        Cursor::ContextMenu => CursorIcon::ContextMenu,
        Cursor::Help => CursorIcon::Help,
        Cursor::Pointer => CursorIcon::Pointer,
        Cursor::Progress => CursorIcon::Progress,
        Cursor::Wait => CursorIcon::Wait,
        Cursor::Cell => CursorIcon::Cell,
        Cursor::Crosshair => CursorIcon::Crosshair,
        Cursor::Text => CursorIcon::Text,
        Cursor::VerticalText => CursorIcon::VerticalText,
        Cursor::Alias => CursorIcon::Alias,
        Cursor::Copy => CursorIcon::Copy,
        Cursor::Move => CursorIcon::Move,
        Cursor::NoDrop => CursorIcon::NoDrop,
        Cursor::NotAllowed => CursorIcon::NotAllowed,
        Cursor::Grab => CursorIcon::Grab,
        Cursor::Grabbing => CursorIcon::Grabbing,
        Cursor::EastResize => CursorIcon::EResize,
        Cursor::NorthResize => CursorIcon::NResize,
        Cursor::NorthEastResize => CursorIcon::NeResize,
        Cursor::NorthWestResize => CursorIcon::NwResize,
        Cursor::SouthResize => CursorIcon::SResize,
        Cursor::SouthEastResize => CursorIcon::SeResize,
        Cursor::SouthWestResize => CursorIcon::SwResize,
        Cursor::WestResize => CursorIcon::WResize,
        Cursor::EastWestResize => CursorIcon::EwResize,
        Cursor::NorthSouthResize => CursorIcon::NsResize,
        Cursor::NorthEastSouthWestResize => CursorIcon::NeswResize,
        Cursor::NorthWestSouthEastResize => CursorIcon::NwseResize,
        Cursor::ColumnResize => CursorIcon::ColResize,
        Cursor::RowResize => CursorIcon::RowResize,
        Cursor::AllScroll => CursorIcon::AllScroll,
        Cursor::ZoomIn => CursorIcon::ZoomIn,
        Cursor::ZoomOut => CursorIcon::ZoomOut,
    }
}

/// The pointer buttons held, and where and when the pointer last moved.
#[derive(Default)]
struct Held {
    buttons: Vec<Button>,
    at: (f64, f64),
    time_ms: u32,
}

impl Held {
    fn button(&mut self, button: Button, pressed: bool, time_ms: u32) -> Event {
        self.time_ms = time_ms;
        self.buttons.retain(|&held| held != button);
        if pressed {
            self.buttons.push(button);
        }
        Event::PointerButton {
            button,
            pressed,
            at: self.at,
            time_ms,
        }
    }

    /// The events of the pointer leaving: a release of each button still
    /// held, then `PointerLeft`.
    fn leave(&mut self) -> Vec<Event> {
        let mut events: Vec<Event> = (self.buttons.drain(..))
            .map(|button| Event::PointerButton {
                button,
                pressed: false,
                at: self.at,
                time_ms: self.time_ms,
            })
            .collect();
        events.push(Event::PointerLeft);
        events
    }
}

/// An OpenGL ES 3 context, and the EGL surface it draws to once the
/// window has a size.
struct Gl {
    egl: egl::Instance<egl::Static>,
    display: egl::Display,
    config: egl::Config,
    context: egl::Context,
    surface: Option<(WlEglSurface, egl::Surface)>,

    /// The GL functions, loaded once the context is first current.
    glow: Option<glow::Context>,
}

impl Gl {
    fn new(connection: &Connection) -> Result<Gl, Error> {
        let egl = egl::Instance::new(egl::Static);
        let display_ptr = connection.backend().display_ptr() as egl::NativeDisplayType;

        // SAFETY: the pointer is the live wl_display of `connection`, and
        // Window keeps the connection open for as long as Gl exists
        let display = unsafe { egl.get_display(display_ptr) }
            .ok_or_else(|| Error::Egl("no EGL display for the Wayland connection".to_string()))?;
        egl.initialize(display).map_err(egl_error)?;
        egl.bind_api(egl::OPENGL_ES_API).map_err(egl_error)?;
        let attributes = [
            egl::RED_SIZE,
            8,
            egl::GREEN_SIZE,
            8,
            egl::BLUE_SIZE,
            8,
            egl::ALPHA_SIZE,
            8,
            egl::RENDERABLE_TYPE,
            egl::OPENGL_ES3_BIT,
            egl::SURFACE_TYPE,
            egl::WINDOW_BIT,
            egl::NONE,
        ];
        let config = (egl.choose_first_config(display, &attributes))
            .map_err(egl_error)?
            .ok_or_else(|| Error::Egl("no EGL config with OpenGL ES 3 and alpha".to_string()))?;
        let context_attributes = [egl::CONTEXT_MAJOR_VERSION, 3, egl::NONE];
        let context =
            (egl.create_context(display, config, None, &context_attributes)).map_err(egl_error)?;

        Ok(Gl {
            egl,
            display,
            config,
            context,
            surface: None,
            glow: None,
        })
    }

    /// Makes the context current on `surface`'s EGL window at `size`,
    /// making that window on the first call.
    fn make_current(
        &mut self,
        surface: &WlSurface,
        (width, height): (i32, i32),
    ) -> Result<(), Error> {
        let first = self.surface.is_none();
        let egl_surface = match &self.surface {
            Some((window, egl_surface)) => {
                window.resize(width, height, 0, 0);
                *egl_surface
            }
            None => {
                let window = WlEglSurface::new(surface.id(), width, height)
                    .map_err(|error| Error::Egl(error.to_string()))?;

                // SAFETY: the wl_egl_window outlives the EGL surface,
                // since Drop destroys the EGL surface before the
                // tuple holding both is dropped
                let egl_surface = unsafe {
                    self.egl.create_window_surface(
                        self.display,
                        self.config,
                        window.ptr() as egl::NativeWindowType,
                        None,
                    )
                }
                .map_err(egl_error)?;
                self.surface = Some((window, egl_surface));
                egl_surface
            }
        };
        let current = Some(egl_surface);
        (self
            .egl
            .make_current(self.display, current, current, Some(self.context)))
        .map_err(egl_error)?;
        if first {
            // SAFETY: get_proc_address returns either null or a function
            // of the current context's API, which is all glow loads
            self.glow = Some(unsafe {
                glow::Context::from_loader_function(|name| {
                    (self.egl.get_proc_address(name))
                        .map_or(std::ptr::null(), |function| function as *const _)
                })
            });

            // a swap that waits for the compositor would stall input
            // while the window is hidden, as a hidden window gets no
            // frame callbacks
            self.egl.swap_interval(self.display, 0).map_err(egl_error)?;
        }
        Ok(())
    }

    fn swap(&self) -> Result<(), Error> {
        let Some((_, surface)) = self.surface else {
            return Ok(());
        };
        self.egl
            .swap_buffers(self.display, surface)
            .map_err(egl_error)
    }
}

impl Drop for Gl {
    fn drop(&mut self) {
        let _ = self.egl.make_current(self.display, None, None, None);
        if let Some((_, surface)) = self.surface {
            let _ = self.egl.destroy_surface(self.display, surface);
        }
        let _ = self.egl.destroy_context(self.display, self.context);
        let _ = self.egl.terminate(self.display);
    }
}

fn egl_error(error: egl::Error) -> Error {
    Error::Egl(error.to_string())
}

impl CompositorHandler for Window {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        factor: i32,
    ) {
        // the cursor's surface reports its own scale here too
        if surface != self.window.wl_surface() {
            return;
        }
        if self.fractional_scale.is_none() {
            self.set_scale(factor.max(1) as u32 * ONE);
        }
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, surface: &WlSurface, _: u32) {
        self.pacing.waiting = false;
        if surface == self.window.wl_surface() {
            self.window_frame_done();
        }
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        output: &WlOutput,
    ) {
        if surface == self.window.wl_surface() && !self.entered.contains(output) {
            self.entered.push(output.clone());
            self.request_frame();
        }
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        surface: &WlSurface,
        output: &WlOutput,
    ) {
        if surface == self.window.wl_surface() {
            self.entered.retain(|entered| entered != output);
            self.request_frame();
        }
    }
}

impl WindowHandler for Window {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &XdgWindow) {
        self.push(Event::CloseRequested);
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &XdgWindow,
        configure: WindowConfigure,
        _: u32,
    ) {
        if let (Some(width), Some(height)) = configure.new_size {
            self.size = (width.get(), height.get());
        }
        self.pacing.configured = true;
        self.request_frame();
    }
}

impl OutputHandler for Window {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        if self.entered.contains(&output) {
            self.request_frame();
        }
    }

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, output: WlOutput) {
        self.entered.retain(|entered| *entered != output);
    }
}

impl ProvidesRegistryState for Window {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers![OutputState, SeatState];
}

impl ShmHandler for Window {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl SeatHandler for Window {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        queue: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard {
            self.selections.add_seat(queue, &seat);
            self.text_input.add_seat(queue, &seat);
            self.add_shortcuts_seat(&seat);
        }
        if capability == Capability::Keyboard && self.keyboard.is_none() {
            self.keyboard = (self.seats)
                .get_keyboard_with_repeat(
                    queue,
                    &seat,
                    None,
                    self.loop_handle.clone(),
                    Box::new(|window: &mut Window, _, event| window.push_key(event, true, true)),
                )
                .ok();
        }
        if capability == Capability::Pointer && self.pointer.is_none() {
            let surface = self.compositor.create_surface(queue);
            self.pointer = (self.seats)
                .get_pointer_with_theme::<Window, ()>(
                    queue,
                    &seat,
                    self.shm.wl_shm(),
                    surface,
                    ThemeSpec::System,
                )
                .ok();
            if let Some(pointer) = &self.pointer {
                self.pinches.add_pointer(queue, pointer.pointer());
            }
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: WlSeat,
        capability: Capability,
    ) {
        if capability == Capability::Keyboard
            && let Some(keyboard) = self.keyboard.take()
        {
            keyboard.release();
            self.remove_shortcuts_seat();
        }
        if capability == Capability::Pointer {
            self.pinches.remove_pointer();
            self.pointer = None;
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}

impl KeyboardHandler for Window {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        serial: u32,
        held: &[u32],
        _: &[Keysym],
    ) {
        self.selections.serial = Some(serial);
        self.push(Event::Focus(true));
        self.push(Event::KeysHeld(held.to_vec()));
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
    ) {
        self.mods = Mods::default();
        self.push(Event::Focus(false));
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        serial: u32,
        event: keyboard::KeyEvent,
    ) {
        self.selections.serial = Some(serial);
        self.push_key(event, true, false);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: keyboard::KeyEvent,
    ) {
        self.push_key(event, true, true);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: keyboard::KeyEvent,
    ) {
        self.push_key(event, false, false);
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        layout: u32,
    ) {
        self.layout = layout;
        let mods = Mods {
            ctrl: modifiers.ctrl,
            shift: modifiers.shift,
            alt: modifiers.alt,
            logo: modifiers.logo,
        };
        if mods != self.mods {
            self.mods = mods;
            self.push(Event::Mods(mods));
        }
        let locks = Locks {
            caps: modifiers.caps_lock,
            num: modifiers.num_lock,
        };
        if locks != self.locks {
            self.locks = locks;
            self.push(Event::Locks(locks));
        }
    }

    fn update_repeat_info(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        info: RepeatInfo,
    ) {
        let repeat = match info {
            RepeatInfo::Repeat { rate, delay } => Some(KeyRepeat {
                rate: rate.get(),
                delay_ms: delay,
            }),
            RepeatInfo::Disable => None,
        };
        self.push(Event::KeyRepeat(repeat));
    }

    fn update_keymap(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        keymap: keyboard::Keymap<'_>,
    ) {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        self.keymap = xkb::Keymap::new_from_string(
            &context,
            keymap.as_string(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::COMPILE_NO_FLAGS,
        );
    }
}

impl PointerHandler for Window {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            if &event.surface != self.window.wl_surface() {
                continue;
            }
            self.held.at = physical_at(event.position, self.scale);
            let at = self.held.at;
            match event.kind {
                PointerEventKind::Enter { .. } => {
                    self.show_cursor();
                    self.push(Event::PointerMoved { at });
                }
                PointerEventKind::Leave { .. } => {
                    for event in self.held.leave() {
                        self.push(event);
                    }
                }
                PointerEventKind::Motion { time } => {
                    self.held.time_ms = time;
                    self.push(Event::PointerMoved { at });
                }
                PointerEventKind::Press {
                    time,
                    button: code,
                    serial,
                } => {
                    self.selections.serial = Some(serial);
                    let event = self.held.button(button(code), true, time);
                    self.push(event);
                }
                PointerEventKind::Release {
                    time, button: code, ..
                } => {
                    let event = self.held.button(button(code), false, time);
                    self.push(event);
                }
                PointerEventKind::Axis {
                    horizontal,
                    vertical,
                    source,
                    ..
                } => {
                    if let Some(event) = scroll(at, horizontal, vertical, source, self.scale) {
                        self.push(event);
                    }
                }
            }
        }
    }
}

delegate_registry!(Window);
delegate_dispatch2!(Window);

/// The user data of an object whose events una ignores.
struct Silent;

impl<I: Proxy, D> Dispatch2<I, D> for Silent {
    fn event(&self, _: &mut D, _: &I, _: I::Event, _: &Connection, _: &QueueHandle<D>) {}
}

/// The user data of the window's `wp_fractional_scale_v1`.
struct FractionalScale;

impl Dispatch2<WpFractionalScaleV1, Window> for FractionalScale {
    fn event(
        &self,
        window: &mut Window,
        _: &WpFractionalScaleV1,
        event: wp_fractional_scale_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        if let wp_fractional_scale_v1::Event::PreferredScale { scale } = event {
            window.set_scale(scale);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::CURSOR_NAMES;

    #[test]
    fn every_cursor_maps_to_the_icon_of_its_protocol_name() {
        for (name, cursor) in CURSOR_NAMES {
            assert_eq!(cursor_icon(cursor).name(), name);
        }
    }

    fn shown() -> Pacing {
        let mut pacing = Pacing {
            configured: true,
            wanted: true,
            ..Pacing::default()
        };
        pacing.painted(1000);
        pacing
    }

    #[test]
    fn a_wanted_frame_is_painted_when_no_callback_is_out() {
        let mut pacing = shown();
        pacing.waiting = false;
        assert_eq!(pacing.due(1000), None);
        pacing.wanted = true;
        assert_eq!(pacing.due(1000), Some(Due::Paint));
    }

    #[test]
    fn no_frame_runs_before_the_first_configure() {
        let pacing = Pacing {
            wanted: true,
            ..Pacing::default()
        };
        assert_eq!(pacing.due(5000), None);
    }

    #[test]
    fn a_wanted_frame_waits_for_a_late_callback_and_is_then_built_unpainted() {
        let mut pacing = shown();
        pacing.wanted = true;
        assert_eq!(pacing.due(1000 + HIDDEN_MS - 1), None);
        assert_eq!(pacing.build_deadline(), Some(1000 + HIDDEN_MS));
        assert_eq!(pacing.due(1000 + HIDDEN_MS), Some(Due::Build));
    }

    #[test]
    fn a_frame_built_unpainted_is_built_again_and_painted_when_the_callback_arrives() {
        let mut pacing = shown();
        pacing.wanted = true;
        pacing.built();
        assert_eq!(pacing.due(9000), None);
        pacing.waiting = false;
        assert_eq!(pacing.due(9000), Some(Due::Paint));
    }

    #[test]
    fn a_hidden_window_builds_only_when_something_asks_for_a_frame() {
        let mut pacing = shown();
        pacing.repaint = true;
        assert_eq!(pacing.due(9000), None);
        assert_eq!(pacing.build_deadline(), None);
        pacing.wanted = true;
        assert_eq!(pacing.due(9000), Some(Due::Build));
        pacing.built();
        assert_eq!(pacing.due(9000), None);
        assert_eq!(pacing.build_deadline(), None);
    }

    #[test]
    fn a_buffer_is_the_logical_size_times_the_scale_rounded_half_up() {
        assert_eq!(physical(800, 150), 1000);
        assert_eq!(physical(33, 150), 41);
        assert_eq!(physical(1, 180), 2);
        assert_eq!(physical(640, ONE), 640);
    }

    #[test]
    fn a_rectangle_in_pixels_becomes_logical_units_grown_outward() {
        let caret = Rect {
            x: 15,
            y: 31,
            width: 2,
            height: 20,
        };
        assert_eq!(logical(caret, ONE), caret);
        let halved = Rect {
            x: 7,
            y: 15,
            width: 2,
            height: 11,
        };
        assert_eq!(logical(caret, 240), halved);
    }

    #[test]
    fn a_pointer_position_is_the_logical_position_times_the_scale() {
        assert_eq!(physical_at((10.0, 20.5), ONE), (10.0, 20.5));
        assert_eq!(physical_at((10.0, 20.0), 180), (15.0, 30.0));
        assert_eq!(physical_at((3.0, 0.5), 240), (6.0, 1.0));
    }

    #[test]
    fn a_frame_with_only_a_stop_is_a_scroll_with_no_travel() {
        let stopped = AxisScroll {
            stop: true,
            ..AxisScroll::default()
        };
        let event = scroll(
            (5.0, 6.0),
            AxisScroll::default(),
            stopped,
            Some(AxisSource::Finger),
            ONE,
        );
        let Some(Event::Scroll {
            rows,
            columns,
            source,
            stop,
            ..
        }) = event
        else {
            panic!("no scroll: {event:?}");
        };
        assert_eq!((rows, columns), (0.0, 0.0));
        assert_eq!(source, ScrollSource::Finger);
        assert_eq!(stop, (false, true));
        let none = AxisScroll::default();
        assert_eq!(scroll((5.0, 6.0), none, none, None, ONE), None);
    }

    #[test]
    fn a_scroll_carries_its_steps_its_distance_in_pixels_and_its_direction() {
        let vertical = AxisScroll {
            absolute: 10.0,
            value120: 60,
            relative_direction: Some(AxisRelativeDirection::Inverted),
            ..AxisScroll::default()
        };
        let horizontal = AxisScroll {
            absolute: -4.0,
            discrete: -1,
            ..AxisScroll::default()
        };
        let event = scroll((0.0, 0.0), horizontal, vertical, None, 180).unwrap();
        let expected = Event::Scroll {
            at: (0.0, 0.0),
            rows: 0.5,
            columns: -1.0,
            source: ScrollSource::Wheel,
            steps: (-120, 60),
            distance: (-6.0, 15.0),
            stop: (false, false),
            inverted: true,
        };
        assert_eq!(event, expected);
    }

    #[test]
    fn a_scroll_without_steps_or_a_named_source_is_continuous() {
        let vertical = AxisScroll {
            absolute: 3.0,
            ..AxisScroll::default()
        };
        let event = scroll((0.0, 0.0), AxisScroll::default(), vertical, None, ONE);
        assert!(matches!(
            event,
            Some(Event::Scroll {
                source: ScrollSource::Continuous,
                steps: (0, 0),
                inverted: false,
                ..
            })
        ));
    }

    #[test]
    fn a_letter_key_is_its_unmodified_character() {
        assert_eq!(key(Keysym::p), Key::Char('p'));
        assert_eq!(key(Keysym::_1), Key::Char('1'));
        assert_eq!(key(Keysym::minus), Key::Char('-'));
        assert_eq!(key(Keysym::eacute), Key::Char('é'));
    }

    #[test]
    fn named_keys_and_their_keypad_twins_map_to_the_same_key() {
        let named = [
            (Keysym::Return, Key::Enter),
            (Keysym::KP_Enter, Key::Enter),
            (Keysym::Escape, Key::Escape),
            (Keysym::Tab, Key::Tab),
            (Keysym::space, Key::Space),
            (Keysym::BackSpace, Key::Backspace),
            (Keysym::Delete, Key::Delete),
            (Keysym::KP_Delete, Key::Delete),
            (Keysym::Left, Key::Left),
            (Keysym::KP_Up, Key::Up),
            (Keysym::Home, Key::Home),
            (Keysym::End, Key::End),
            (Keysym::Page_Up, Key::PageUp),
            (Keysym::KP_Page_Down, Key::PageDown),
        ];
        for (symbol, expected) in named {
            assert_eq!(key(symbol), expected, "{symbol:?}");
        }
    }

    #[test]
    fn f1_to_f12_are_function_keys_and_f13_is_not() {
        assert_eq!(key(Keysym::F1), Key::Function(1));
        assert_eq!(key(Keysym::F12), Key::Function(12));
        assert_eq!(key(Keysym::F13), Key::Other);
    }

    #[test]
    fn a_symbol_una_has_no_name_for_is_other() {
        assert_eq!(key(Keysym::Control_L), Key::Other);
        assert_eq!(key(Keysym::dead_acute), Key::Other);
        assert_eq!(key(Keysym::Print), Key::Other);
    }

    #[test]
    fn text_with_only_control_characters_is_none() {
        assert_eq!(typed(Some("P".into())), Some("P".into()));
        assert_eq!(typed(Some("é".into())), Some("é".into()));
        assert_eq!(typed(Some("\r".into())), None);
        assert_eq!(typed(Some("\u{1b}".into())), None);
        assert_eq!(typed(Some(String::new())), None);
        assert_eq!(typed(None), None);
    }

    #[test]
    fn one_wheel_notch_is_one_and_fifteen_logical_units_are_one() {
        assert_eq!(notches(10.0, 0, 120), 1.0);
        assert_eq!(notches(10.0, 0, -60), -0.5);
        assert_eq!(notches(10.0, 2, 0), 2.0);
        assert_eq!(notches(30.0, 0, 0), 2.0);
        assert_eq!(notches(-7.5, 0, 0), -0.5);
        assert_eq!(notches(0.0, 0, 0), 0.0);
    }

    #[test]
    fn evdev_button_codes_map_to_buttons() {
        assert_eq!(button(BTN_LEFT), Button::Left);
        assert_eq!(button(BTN_RIGHT), Button::Right);
        assert_eq!(button(BTN_MIDDLE), Button::Middle);
        assert_eq!(button(0x113), Button::Other(0x113));
    }

    #[test]
    fn a_leave_during_a_press_releases_each_held_button_before_pointer_left() {
        let mut held = Held {
            at: (5.0, 6.0),
            ..Held::default()
        };
        held.button(Button::Left, true, 100);
        held.button(Button::Middle, true, 110);
        let release = |button| Event::PointerButton {
            button,
            pressed: false,
            at: (5.0, 6.0),
            time_ms: 110,
        };
        assert_eq!(
            held.leave(),
            [
                release(Button::Left),
                release(Button::Middle),
                Event::PointerLeft
            ]
        );
        assert_eq!(held.leave(), [Event::PointerLeft]);
    }

    #[test]
    fn a_released_button_is_not_released_again_on_leave() {
        let mut held = Held::default();
        held.button(Button::Left, true, 100);
        held.button(Button::Left, false, 200);
        assert_eq!(held.leave(), [Event::PointerLeft]);
    }
}
