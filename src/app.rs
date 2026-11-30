use std::fmt;
use std::time::{Duration, Instant};

use calloop::EventLoop;
use calloop::ping::{Ping, make_ping};

use crate::grid::{Rect, Size};
use crate::paint::Painter;
use crate::picker::Memory;
use crate::scene::{Scene, Shape};
use crate::text::{Font, Fonts};
use crate::theme::{Settings, SettingsLayer, Theme};
use crate::ui::{FrameInput, Metrics, Ui};
use crate::wayland::{CLIPBOARD, Due, PRIMARY, Window};

/// How often the theme and settings files are checked for a change.
const REFRESH_MS: u64 = 1000;

/// Why una could not open its window.
#[derive(Debug)]
pub enum Error {
    /// No compositor to connect to, or the connection failed.
    Connect(String),

    /// The compositor lacks a protocol una needs, named by its global.
    Missing(&'static str),

    /// EGL or OpenGL ES could not be set up.
    Egl(String),

    /// No monospace font is installed.
    NoFont,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Connect(error) => write!(f, "cannot connect to the Wayland compositor: {error}"),
            Error::Missing(global) => write!(f, "the compositor does not offer {global}"),
            Error::Egl(error) => write!(f, "cannot set up OpenGL ES: {error}"),
            Error::NoFont => write!(f, "no monospace font is installed"),
        }
    }
}

impl std::error::Error for Error {}

/// An app's one window, and the loop that runs its frames.
pub struct App {
    // before event_loop, as fields drop in order and EGL sends requests
    // on the window's surface as it is torn down, which needs the event
    // queue the loop owns
    window: Window,
    event_loop: EventLoop<'static, Window>,
    ping: Ping,
    settings: Settings,
    theme: Theme,

    /// The scale the `Ui`'s fonts were loaded at, in 120ths, or `None` when the
    /// settings changed since.
    fonts_scale: Option<u32>,
    ui: Ui,
    start: Instant,
}

impl App {
    /// Connects to the compositor, opens one window, and loads the
    /// settings, the theme and the fonts. `UNA_APP_ID`, when set, replaces
    /// `app_id`.
    pub fn new(app_id: &str) -> Result<App, Error> {
        let event_loop = EventLoop::try_new().map_err(|error| Error::Connect(error.to_string()))?;
        let app_id = std::env::var("UNA_APP_ID").unwrap_or_else(|_| app_id.to_string());
        let window = Window::open(&app_id, &event_loop)?;
        let (ping, source) = make_ping().map_err(|error| Error::Connect(error.to_string()))?;
        (event_loop.handle())
            .insert_source(source, |_, _, window: &mut Window| window.request_frame())
            .map_err(|error| Error::Connect(error.error.to_string()))?;
        let settings = Settings::load();
        let theme = Theme::load(&settings);
        let scale = window.scale();
        let fonts = load_fonts(&settings, scale).ok_or(Error::NoFont)?;
        let mut ui = Ui::new();
        ui.set_fonts(fonts);
        ui.set_waker(Waker(ping.clone()));
        ui.set_picker_memory(Memory::path());
        ui.set_palette(theme.palette.clone());
        ui.set_settings_pane_modifier(settings.pane_modifier);
        ui.set_chords(settings.keys.clone());
        Ok(App {
            window,
            event_loop,
            ping,
            settings,
            theme,
            fonts_scale: Some(scale),
            ui,
            start: Instant::now(),
        })
    }

    pub fn set_title(&mut self, title: &str) {
        self.window.set_title(title);
    }

    /// Asks the compositor to pass every key chord to the window while it
    /// has focus, or to take its own chords again. A compositor without
    /// the protocol for it keeps its chords.
    pub fn inhibit_shortcuts(&mut self, inhibit: bool) {
        self.window.inhibit_shortcuts(inhibit);
    }

    /// Lays `layer` over una's settings, now and after every reload of
    /// una's file.
    pub fn settings_layer(&mut self, layer: SettingsLayer) {
        if self.settings.set_app_layer(layer) {
            self.apply_settings();
        }
    }

    /// The formats and modifiers the compositor accepts for a dmabuf, as
    /// DRM format codes and modifiers. Empty when the compositor does not
    /// offer `zwp_linux_dmabuf_v1`.
    pub fn dmabuf_formats(&self) -> &[(u32, u64)] {
        self.window.dmabuf_formats()
    }

    /// Asks for a frame from any thread.
    pub fn waker(&self) -> Waker {
        Waker(self.ping.clone())
    }

    /// Runs `frame` to build each frame, until the window closes.
    ///
    /// # Panics
    ///
    /// When the connection to the compositor fails, or EGL fails to draw.
    pub fn run(mut self, mut frame: impl FnMut(&mut Ui)) {
        let mut painter: Option<Painter> = None;
        let mut wake_at: Option<u64> = None;
        let mut paint_at: Option<u64> = None;
        let mut next_refresh = REFRESH_MS;
        loop {
            let now = self.now_ms();
            let next = [wake_at, paint_at, self.window.build_deadline()]
                .into_iter()
                .flatten()
                .fold(next_refresh, u64::min);
            let timeout = Duration::from_millis(next.saturating_sub(now));
            if let Err(error) = self.event_loop.dispatch(Some(timeout), &mut self.window) {
                panic!("una lost the Wayland connection: {error}");
            }
            let now = self.now_ms();
            if now >= next_refresh {
                next_refresh = now + REFRESH_MS;
                self.refresh();
            }
            if wake_at.is_some_and(|at| now >= at) {
                wake_at = None;
                self.window.request_frame();
            }
            if paint_at.is_some_and(|at| now >= at) {
                paint_at = None;
                self.window.request_paint();
            }
            let Some(due) = self.window.frame_due(now) else {
                continue;
            };

            // a frame built while a callback is out runs the app and
            // applies its requests, and leaves the images, the panes'
            // buffers and the surface to the painted frame after it
            let (width, height) = match due {
                Due::Paint => self.window.begin_frame(now),
                Due::Build => {
                    self.window.built_unpainted();
                    Ok(self.window.buffer_size())
                }
            }
            .unwrap_or_else(|error| panic!("{error}"));
            let size = Size { width, height };
            if due == Due::Paint {
                let painter = painter.get_or_insert_with(|| Painter::new(self.window.take_gl()));
                if self.fonts_scale != Some(self.window.scale()) {
                    self.reload_fonts(painter);
                }
            }
            let input = FrameInput {
                window: size,
                scale: self.window.scale(),
                metrics: metrics(self.ui.fonts()),
                now_ms: now,
                refresh_millihertz: self.window.refresh_millihertz(),
                events: self.window.take_events(),
                clipboard: self.window.selection_text(CLIPBOARD),
                clipboard_types: self.window.selection_types(CLIPBOARD),
                primary: self.window.selection_text(PRIMARY),
                primary_types: self.window.selection_types(PRIMARY),
            };
            let scene = self.ui.frame(input, &mut frame);
            let requests = self.ui.take_requests();
            if let Some(title) = &requests.title {
                self.window.set_title(title);
            }
            if let Some(inhibit) = requests.inhibit_shortcuts {
                self.window.inhibit_shortcuts(inhibit);
            }
            if let Some(cursor) = requests.cursor {
                self.window.set_cursor(cursor);
            }
            if let Some(offer) = requests.offer_clipboard {
                self.window
                    .offer_selection(CLIPBOARD, offer, requests.clipboard);
            }
            for (mime, pipe) in requests.receive_clipboard {
                self.window.receive_selection(CLIPBOARD, mime, pipe);
            }
            if let Some(offer) = requests.offer_primary {
                self.window
                    .offer_selection(PRIMARY, offer, requests.primary);
            }
            for (mime, pipe) in requests.receive_primary {
                self.window.receive_selection(PRIMARY, mime, pipe);
            }
            self.window.set_text_input(requests.text_input);
            if let Some(layer) = requests.settings_layer {
                self.settings_layer(layer);
            }
            if requests.again {
                self.window.request_paint();
            }
            if let Some(at) = requests.wake_at {
                wake_at = Some(wake_at.map_or(at, |earlier| earlier.min(at)));
            }
            if let Some(at) = requests.paint_at {
                paint_at = Some(paint_at.map_or(at, |earlier| earlier.min(at)));
            }
            if let Some(painter) = painter.as_mut().filter(|_| due == Due::Paint) {
                self.paint(painter, &scene, size);
            }
            if requests.close {
                return;
            }
        }
    }

    /// Paints `scene` and commits it with the panes' buffers.
    fn paint(&mut self, painter: &mut Painter, scene: &Scene, size: Size) {
        for load in self.ui.images().take_loaded() {
            painter.upload_image(load.id, load.width, load.height, &load.pixels);
        }
        painter.paint(scene, size, self.ui.fonts());

        // after the paint, as an image whose last handle dropped
        // during the build can still be in this frame's scene
        for image in self.ui.images().take_dropped() {
            painter.drop_image(image);
        }
        self.window.set_opaque_region(holes(scene));
        self.window.show_surfaces(self.ui.take_surfaces());
        (self.window.finish_frame()).unwrap_or_else(|error| panic!("{error}"));
    }

    fn now_ms(&self) -> u64 {
        self.start.elapsed().as_millis() as u64
    }

    /// Reads the theme and settings files again, and asks for a frame
    /// when either changed.
    fn refresh(&mut self) {
        if self.settings.refresh() {
            self.apply_settings();
        } else if self.theme.refresh(&self.settings) {
            self.ui.set_palette(self.theme.palette.clone());
            self.window.request_paint();
        }
    }

    /// Gives the `Ui` the settings in force, and reads the colours file
    /// they name.
    fn apply_settings(&mut self) {
        self.ui
            .set_settings_pane_modifier(self.settings.pane_modifier);
        self.ui.set_chords(self.settings.keys.clone());
        self.fonts_scale = None;
        if self.theme.refresh(&self.settings) {
            self.ui.set_palette(self.theme.palette.clone());
        }
        self.window.request_paint();
    }

    /// Loads the fonts at the window's scale and empties the glyph atlas,
    /// keeping the old fonts when the new ones cannot be loaded.
    fn reload_fonts(&mut self, painter: &mut Painter) {
        let scale = self.window.scale();
        if let Some(fonts) = load_fonts(&self.settings, scale) {
            self.ui.set_fonts(fonts);
            painter.reset_glyphs();
        }
        self.fonts_scale = Some(scale);
    }
}

/// The settings' font at the settings' sizes, times `scale` 120ths.
fn load_fonts(settings: &Settings, scale: u32) -> Option<Fonts> {
    let px = |size: f32| size * scale as f32 / 120.0;
    Fonts::load(&settings.font, px(settings.size), px(settings.large_size))
}

fn metrics(fonts: &Fonts) -> Metrics {
    let cell = |font: &Font| Size {
        width: font.cell_width as i32,
        height: font.cell_height as i32,
    };
    Metrics {
        cell: cell(&fonts.chrome),
        large_cell: cell(&fonts.menu),
    }
}

fn holes(scene: &Scene) -> impl Iterator<Item = Rect> + '_ {
    scene.shapes.iter().filter_map(|shape| match shape {
        &Shape::Hole { rect } => Some(rect),
        _ => None,
    })
}

/// A handle that asks the app's loop for a frame, from any thread.
#[derive(Clone)]
pub struct Waker(Ping);

impl Waker {
    pub fn wake(&self) {
        self.0.ping();
    }
}

/// A waker with no loop behind it, for tests.
#[cfg(test)]
pub(crate) fn test_waker() -> Waker {
    Waker(make_ping().expect("an eventfd").0)
}
