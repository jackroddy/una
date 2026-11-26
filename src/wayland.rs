use calloop::EventLoop;
use khronos_egl as egl;
use smithay_client_toolkit::compositor::{
    CompositorHandler, CompositorState, FrameCallbackData, Region,
};
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::output::{OutputHandler, OutputState};
use smithay_client_toolkit::reexports::calloop_wayland_source::WaylandSource;
use smithay_client_toolkit::registry::{ProvidesRegistryState, RegistryState};
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::shell::xdg::XdgShell;
use smithay_client_toolkit::shell::xdg::window::{
    Window as XdgWindow, WindowConfigure, WindowDecorations, WindowHandler,
};
use smithay_client_toolkit::{delegate_dispatch2, delegate_registry, registry_handlers};
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_output::{Transform, WlOutput};
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Proxy, QueueHandle};
use wayland_egl::WlEglSurface;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_manager_v1::WpFractionalScaleManagerV1;
use wayland_protocols::wp::fractional_scale::v1::client::wp_fractional_scale_v1::{
    self, WpFractionalScaleV1,
};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;

use crate::app::Error;
use crate::grid::Rect;
use crate::input::Event;

/// The logical size a window has until the compositor gives it one.
const FIRST_SIZE: (u32, u32) = (800, 500);

/// A scale of 1, in the 120ths `wp_fractional_scale_v1` sends.
const ONE: u32 = 120;

/// The one toplevel window una paints, and the connection it lives on.
pub(crate) struct Window {
    // first, as fields drop in order and the EGL surface must go before
    // the wl_surface under it
    gl: Gl,
    registry: RegistryState,
    outputs: OutputState,
    queue: QueueHandle<Window>,
    compositor: CompositorState,
    _shell: XdgShell,
    window: XdgWindow,

    /// The surface's viewport, or `None` without `wp_viewporter`, in which
    /// case the scale is always a whole number.
    viewport: Option<WpViewport>,
    fractional_scale: Option<WpFractionalScaleV1>,

    /// The logical size, from the last configure.
    size: (u32, u32),

    /// The scale in 120ths.
    scale: u32,
    configured: bool,

    /// Whether something asked for a frame since the last one ran.
    wanted: bool,

    /// Whether the last frame's callback is still out.
    waiting: bool,

    /// The events not yet taken by a frame.
    events: Vec<Event>,
}

impl Window {
    pub(crate) fn open(
        app_id: &str,
        event_loop: &EventLoop<'static, Window>,
    ) -> Result<Window, Error> {
        let connection =
            Connection::connect_to_env().map_err(|error| Error::Connect(error.to_string()))?;
        let (globals, event_queue) =
            registry_queue_init(&connection).map_err(|error| Error::Connect(error.to_string()))?;
        let queue = event_queue.handle();
        WaylandSource::new(connection.clone(), event_queue)
            .insert(event_loop.handle())
            .map_err(|error| Error::Connect(error.error.to_string()))?;

        let compositor =
            CompositorState::bind(&globals, &queue).map_err(|_| Error::Missing("wl_compositor"))?;
        let shell = XdgShell::bind(&globals, &queue).map_err(|_| Error::Missing("xdg_wm_base"))?;
        let viewporter: Option<WpViewporter> = globals.bind(&queue, 1..=1, Silent).ok();

        // a fractional scale needs a viewport to draw at, so without
        // wp_viewporter una takes the whole-number scale
        let fractional_manager: Option<WpFractionalScaleManagerV1> = viewporter
            .as_ref()
            .and_then(|_| globals.bind(&queue, 1..=1, Silent).ok());

        let surface = compositor.create_surface(&queue);
        let viewport = (viewporter.as_ref())
            .map(|viewporter| viewporter.get_viewport(&surface, &queue, Silent));
        let fractional_scale = (fractional_manager.as_ref())
            .map(|manager| manager.get_fractional_scale(&surface, &queue, FractionalScale));
        let window = shell.create_window(surface, WindowDecorations::RequestServer, &queue);
        window.set_app_id(app_id);
        window.commit();

        let gl = Gl::new(&connection)?;
        Ok(Window {
            gl,
            registry: RegistryState::new(&globals),
            outputs: OutputState::new(&globals, &queue),
            queue,
            compositor,
            _shell: shell,
            window,
            viewport,
            fractional_scale,
            size: FIRST_SIZE,
            scale: ONE,
            configured: false,
            wanted: false,
            waiting: false,
            events: Vec::new(),
        })
    }

    pub(crate) fn set_title(&self, title: &str) {
        self.window.set_title(title);
    }

    pub(crate) fn request_frame(&mut self) {
        self.wanted = true;
    }

    /// Whether a frame should run now: one was asked for, and the
    /// compositor has answered the last one's callback.
    pub(crate) fn frame_due(&self) -> bool {
        self.configured && self.wanted && !self.waiting
    }

    /// Makes the window's buffer current at its size, and asks for the
    /// next frame callback. Returns the buffer's size in pixels.
    pub(crate) fn begin_frame(&mut self) -> Result<(i32, i32), Error> {
        let (width, height) = self.size;
        let buffer = match &self.viewport {
            Some(viewport) => {
                viewport.set_destination(width as i32, height as i32);
                (physical(width, self.scale), physical(height, self.scale))
            }
            None => {
                let factor = self.scale / ONE;
                self.window.wl_surface().set_buffer_scale(factor as i32);
                (width * factor, height * factor)
            }
        };
        let buffer = (buffer.0 as i32, buffer.1 as i32);
        let surface = self.window.wl_surface();
        surface.frame(&self.queue, FrameCallbackData(surface.clone()));
        self.gl.make_current(surface, buffer)?;
        self.wanted = false;
        self.waiting = true;
        Ok(buffer)
    }

    /// The scale in 120ths.
    pub(crate) fn scale(&self) -> u32 {
        self.scale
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
            let left = (hole.x as i64 * ONE as i64).div_euclid(self.scale as i64);
            let top = (hole.y as i64 * ONE as i64).div_euclid(self.scale as i64);
            let right = (hole.right() as i64 * ONE as i64 + self.scale as i64 - 1)
                .div_euclid(self.scale as i64);
            let bottom = (hole.bottom() as i64 * ONE as i64 + self.scale as i64 - 1)
                .div_euclid(self.scale as i64);
            region.subtract(
                left as i32,
                top as i32,
                (right - left) as i32,
                (bottom - top) as i32,
            );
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
            self.wanted = true;
        }
    }
}

/// `logical` pixels at `scale` 120ths, rounded half away from zero as
/// `wp_fractional_scale_v1` asks.
fn physical(logical: u32, scale: u32) -> u32 {
    (logical * scale + ONE / 2) / ONE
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
        _: &WlSurface,
        factor: i32,
    ) {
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

    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {
        self.waiting = false;
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl WindowHandler for Window {
    fn request_close(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &XdgWindow) {
        self.events.push(Event::CloseRequested);
        self.wanted = true;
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
        self.configured = true;
        self.wanted = true;
    }
}

impl OutputHandler for Window {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}

impl ProvidesRegistryState for Window {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }

    registry_handlers![OutputState];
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

    #[test]
    fn a_buffer_is_the_logical_size_times_the_scale_rounded_half_up() {
        assert_eq!(physical(800, 150), 1000);
        assert_eq!(physical(33, 150), 41);
        assert_eq!(physical(1, 180), 2);
        assert_eq!(physical(640, ONE), 640);
    }
}
