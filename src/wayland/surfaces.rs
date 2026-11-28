use std::collections::HashMap;
use std::os::fd::AsFd;

use smithay_client_toolkit::compositor::Region;
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::subcompositor::SubcompositorState;
use wayland_client::protocol::wl_buffer::{self, WlBuffer};
use wayland_client::protocol::wl_shm;
use wayland_client::protocol::wl_subsurface::WlSubsurface;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;

use super::{Silent, Window};
use crate::surface::{
    self, Buffer, Dmabuf, Format, Memory, Placement, Presented, Released, SurfaceFrame,
};

/// The subsurfaces of the app-drawn panes, by the number of their `Surface`.
pub(super) struct Surfaces {
    subcompositor: SubcompositorState,
    viewporter: WpViewporter,
    panes: HashMap<u64, Pane>,
}

/// One pane's subsurface.
struct Pane {
    surface: WlSurface,
    subsurface: WlSubsurface,
    viewport: WpViewport,

    /// The buffer the pane shows when it is shown.
    buffer: Option<Attached>,

    /// `buffer` is not yet attached.
    fresh: bool,

    /// Buffers replaced while the compositor still held them.
    retired: Vec<Attached>,

    /// Where the pane was last committed, or `None` while it is hidden.
    shown: Option<Placement>,
}

/// A buffer the app presented, made into a `wl_buffer`.
struct Attached {
    wl_buffer: WlBuffer,
    backing: Backing,

    /// The compositor holds the buffer, from its attach until its release.
    busy: bool,
}

/// What holds an `Attached` buffer's pixels.
enum Backing {
    Memory(Memory),

    /// A dmabuf, with what runs when una drops it.
    Dmabuf {
        _released: Released,
    },
}

impl Attached {
    /// Destroys the `wl_buffer`, and reuses its memory once the compositor
    /// no longer reads it.
    fn destroy(self) {
        self.wl_buffer.destroy();
        if let Backing::Memory(memory) = self.backing
            && !self.busy
        {
            surface::recycle(memory);
        }
    }
}

impl Surfaces {
    pub fn new(subcompositor: SubcompositorState, viewporter: WpViewporter) -> Surfaces {
        Surfaces {
            subcompositor,
            viewporter,
            panes: HashMap::new(),
        }
    }
}

impl Window {
    /// Places, fills or hides each pane's subsurface and commits it, and
    /// destroys the subsurfaces of dropped panes. Any pane `frames` does
    /// not name is hidden.
    ///
    /// The commits must reach the compositor in the same flush as the
    /// main surface's, since Hyprland applies a subsurface's state when it
    /// commits, so nothing may flush or dispatch between this and the swap.
    pub(crate) fn show_surfaces(&mut self, frames: Vec<SurfaceFrame>) {
        let mut named = Vec::with_capacity(frames.len());
        for frame in frames {
            named.push(frame.number);
            self.show_surface(frame);
        }
        for (number, pane) in &mut self.surfaces.panes {
            if !named.contains(number) {
                pane.apply(None);
            }
        }
        for number in surface::take_dropped() {
            if let Some(pane) = self.surfaces.panes.remove(&number) {
                pane.destroy();
            }
        }
    }

    fn show_surface(&mut self, frame: SurfaceFrame) {
        if !self.surfaces.panes.contains_key(&frame.number) {
            if frame.placement.is_none() && frame.presented.is_none() {
                return;
            }
            let pane = self.make_pane();
            self.surfaces.panes.insert(frame.number, pane);
        }
        let attached = frame.presented.map(|presented| match presented {
            Presented::Shm(buffer) => self.wl_buffer(buffer),
            Presented::Dmabuf(dmabuf, released) => self.dmabuf_buffer(dmabuf, released),
        });
        let pane = (self.surfaces.panes.get_mut(&frame.number)).expect("made above");
        if let Some(attached) = attached {
            if let Some(old) = pane.buffer.take() {
                if old.busy {
                    pane.retired.push(old);
                } else {
                    old.destroy();
                }
            }
            pane.buffer = attached;
            pane.fresh = true;
        }
        let placement = frame.placement.filter(|_| pane.buffer.is_some());
        pane.apply(placement);
    }

    /// A subsurface just below the main surface that takes no input.
    fn make_pane(&self) -> Pane {
        let parent = self.window.wl_surface();
        let (subsurface, surface) =
            (self.surfaces.subcompositor).create_subsurface(parent.clone(), &self.queue);
        subsurface.place_below(parent);
        subsurface.set_sync();
        if let Ok(region) = Region::new(&self.compositor) {
            surface.set_input_region(Some(region.wl_region()));
        }
        let viewport = (self.surfaces.viewporter).get_viewport(&surface, &self.queue, Silent);
        Pane {
            surface,
            subsurface,
            viewport,
            buffer: None,
            fresh: false,
            retired: Vec::new(),
            shown: None,
        }
    }

    /// `buffer` as a `wl_buffer` on `wl_shm`, or `None` for an empty one.
    fn wl_buffer(&self, mut buffer: Buffer) -> Option<Attached> {
        let (width, height) = (buffer.width() as i32, buffer.height() as i32);
        let stride = buffer.stride() as i32;
        if width == 0 || height == 0 {
            return None;
        }
        let rgba = self.shm.formats().contains(&wl_shm::Format::Abgr8888);
        if buffer.format() == Format::Rgba && !rgba {
            buffer.swap_red_blue();
        }

        // little-endian names: abgr8888 is the bytes red, green, blue,
        // alpha, and argb8888 is blue, green, red, alpha
        let format = match buffer.format() {
            Format::Rgba => wl_shm::Format::Abgr8888,
            Format::Bgra => wl_shm::Format::Argb8888,
        };
        let memory = buffer.into_memory();
        let pool = (self.shm.wl_shm()).create_pool(
            memory.file(),
            memory.len() as i32,
            &self.queue,
            Silent,
        );
        let wl_buffer = pool.create_buffer(0, width, height, stride, format, &self.queue, Release);
        pool.destroy();
        Some(Attached {
            wl_buffer,
            backing: Backing::Memory(memory),
            busy: false,
        })
    }

    /// `dmabuf` as a `wl_buffer` on `zwp_linux_dmabuf_v1`, or `None` for an
    /// empty one.
    fn dmabuf_buffer(&self, dmabuf: Dmabuf, released: Released) -> Option<Attached> {
        if dmabuf.width == 0 || dmabuf.height == 0 {
            return None;
        }
        let params = self.dmabufs.state.create_params(&self.queue).ok()?;
        for (index, plane) in dmabuf.planes.iter().enumerate() {
            let fd = plane.fd.as_fd();
            params.add(
                fd,
                index as u32,
                plane.offset,
                plane.stride,
                dmabuf.modifier,
            );
        }
        let (width, height) = (dmabuf.width as i32, dmabuf.height as i32);
        let flags = zwp_linux_buffer_params_v1::Flags::empty();
        let (wl_buffer, params) =
            params.create_immed(width, height, dmabuf.format, flags, &self.queue);
        params.destroy();
        Some(Attached {
            wl_buffer,
            backing: Backing::Dmabuf {
                _released: released,
            },
            busy: false,
        })
    }

    /// Marks a pane's buffer as released, and reuses a replaced one.
    pub(super) fn release(&mut self, wl_buffer: &WlBuffer) {
        for pane in self.surfaces.panes.values_mut() {
            if let Some(buffer) = &mut pane.buffer
                && &buffer.wl_buffer == wl_buffer
            {
                buffer.busy = false;
                return;
            }
            if let Some(index) = (pane.retired.iter()).position(|old| &old.wl_buffer == wl_buffer) {
                let mut old = pane.retired.swap_remove(index);
                old.busy = false;
                old.destroy();
                return;
            }
        }
    }
}

impl Pane {
    /// Moves, fills or hides the pane to match `placement`, and commits
    /// if anything changed.
    fn apply(&mut self, placement: Option<Placement>) {
        let Some(placement) = placement else {
            if self.shown.take().is_some() {
                self.surface.attach(None, 0, 0);
                self.surface.commit();
            }
            return;
        };
        let Some(buffer) = &mut self.buffer else {
            return;
        };
        if self.fresh || self.shown.is_none() {
            self.surface.attach(Some(&buffer.wl_buffer), 0, 0);
            self.surface.damage_buffer(0, 0, i32::MAX, i32::MAX);
            buffer.busy = true;
            self.fresh = false;
        } else if self.shown == Some(placement) {
            return;
        }
        let shown = self.shown.replace(placement);
        if shown.map(|shown| shown.at) != Some(placement.at) {
            let (x, y) = placement.at;
            self.subsurface.set_position(x, y);
        }
        if shown.is_none_or(|shown| {
            shown.source != placement.source || shown.destination != placement.destination
        }) {
            let [x, y, width, height] = placement.source;
            self.viewport.set_source(x, y, width, height);
            let (width, height) = placement.destination;
            self.viewport.set_destination(width, height);
        }
        self.surface.commit();
    }

    fn destroy(self) {
        self.viewport.destroy();
        self.subsurface.destroy();
        self.surface.destroy();
        for buffer in self.buffer.into_iter().chain(self.retired) {
            buffer.destroy();
        }
    }
}

/// The user data of a pane's `wl_buffer`.
struct Release;

impl Dispatch2<WlBuffer, Window> for Release {
    fn event(
        &self,
        window: &mut Window,
        wl_buffer: &WlBuffer,
        event: wl_buffer::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        if let wl_buffer::Event::Release = event {
            window.release(wl_buffer);
        }
    }
}
