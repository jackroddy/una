use std::fmt;

use calloop::EventLoop;
use calloop::ping::{Ping, make_ping};

use crate::theme::Palette;
use crate::wayland::Window;

/// Why una could not open its window.
#[derive(Debug)]
pub enum Error {
    /// No compositor to connect to, or the connection failed.
    Connect(String),

    /// The compositor lacks a protocol una needs, named by its global.
    Missing(&'static str),

    /// EGL or OpenGL ES could not be set up.
    Egl(String),
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Connect(error) => write!(f, "cannot connect to the Wayland compositor: {error}"),
            Error::Missing(global) => write!(f, "the compositor does not offer {global}"),
            Error::Egl(error) => write!(f, "cannot set up OpenGL ES: {error}"),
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
}

impl App {
    /// Connects to the compositor and opens one window.
    pub fn new(app_id: &str) -> Result<App, Error> {
        let event_loop = EventLoop::try_new().map_err(|error| Error::Connect(error.to_string()))?;
        let window = Window::open(app_id, &event_loop)?;
        let (ping, source) = make_ping().map_err(|error| Error::Connect(error.to_string()))?;
        (event_loop.handle())
            .insert_source(source, |_, _, window: &mut Window| window.request_frame())
            .map_err(|error| Error::Connect(error.error.to_string()))?;
        Ok(App {
            window,
            event_loop,
            ping,
        })
    }

    pub fn set_title(&mut self, title: &str) {
        self.window.set_title(title);
    }

    /// Asks for a frame from any thread.
    pub fn waker(&self) -> Waker {
        Waker(self.ping.clone())
    }

    /// Runs until the app closes the window.
    ///
    /// # Panics
    ///
    /// When the connection to the compositor fails, or EGL fails to draw.
    pub fn run(mut self, mut frame: impl FnMut()) {
        let background = Palette::default().background;
        loop {
            if let Err(error) = self.event_loop.dispatch(None, &mut self.window) {
                panic!("una lost the Wayland connection: {error}");
            }
            if self.window.closed {
                return;
            }
            if !self.window.frame_due() {
                continue;
            }
            let (width, height) = self
                .window
                .begin_frame()
                .unwrap_or_else(|error| panic!("{error}"));
            frame();
            let gl = self.window.gl();

            // SAFETY: begin_frame made the context current, and these
            // calls take no pointers
            unsafe {
                use glow::HasContext;
                gl.viewport(0, 0, width, height);
                let [red, green, blue, alpha] = background;
                gl.clear_color(red, green, blue, alpha);
                gl.clear(glow::COLOR_BUFFER_BIT);
            }
            self.window
                .finish_frame()
                .unwrap_or_else(|error| panic!("{error}"));
        }
    }
}

/// A handle that asks the app's loop for a frame, from any thread.
#[derive(Clone)]
pub struct Waker(Ping);

impl Waker {
    pub fn wake(&self) {
        self.0.ping();
    }
}
