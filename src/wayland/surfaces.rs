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
    retired: Retired,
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
    /// Destroys the `wl_buffer`, and reuses its memory.
    fn destroy(self) {
        self.wl_buffer.destroy();
        if let Backing::Memory(memory) = self.backing {
            surface::recycle(memory);
        }
    }
}

/// Buffers una no longer shows that the compositor still holds.
#[derive(Default)]
struct Retired(Vec<Attached>);

impl Retired {
    /// Destroys `buffer` now, or once the compositor releases it if it
    /// holds it.
    fn add(&mut self, buffer: Attached) {
        if buffer.busy {
            self.0.push(buffer);
        } else {
            buffer.destroy();
        }
    }

    /// Destroys the buffer `wl_buffer` names, if it is here.
    fn release(&mut self, wl_buffer: &WlBuffer) {
        if let Some(index) = (self.0.iter()).position(|old| &old.wl_buffer == wl_buffer) {
            self.0.swap_remove(index).destroy();
        }
    }
}

impl Surfaces {
    pub fn new(subcompositor: SubcompositorState, viewporter: WpViewporter) -> Surfaces {
        Surfaces {
            subcompositor,
            viewporter,
            panes: HashMap::new(),
            retired: Retired::default(),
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
                pane.destroy(&mut self.surfaces.retired);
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
        let presented = (frame.presented).filter(|presented| self.accepts(presented));
        let attached = presented.map(|presented| match presented {
            Presented::Shm(buffer) => self.wl_buffer(buffer),
            Presented::Dmabuf(dmabuf, released) => self.dmabuf_buffer(dmabuf, released),
        });
        let pane = (self.surfaces.panes.get_mut(&frame.number)).expect("made above");
        if let Some(attached) = attached {
            if let Some(old) = pane.buffer.take() {
                self.surfaces.retired.add(old);
            }
            pane.buffer = attached;
            pane.fresh = true;
        }
        let placement = frame.placement.filter(|_| pane.buffer.is_some());
        pane.apply(placement);
    }

    /// Whether the compositor accepts `presented`'s format and modifier,
    /// as it does for every shm buffer.
    fn accepts(&self, presented: &Presented) -> bool {
        let Presented::Dmabuf(dmabuf, _) = presented else {
            return true;
        };
        let (format, modifier) = (dmabuf.format, dmabuf.modifier);
        let accepted = self.dmabufs.formats.contains(&(format, modifier));

        // a compositor at version 4 of zwp_linux_dmabuf_v1
        // ends the connection on a pair it did not list, so
        // una skips the buffer, and panics in a debug build
        // to show the app its mistake
        debug_assert!(
            accepted,
            "the compositor does not accept a dmabuf of format {format:#x} with \
             modifier {modifier:#x}; App::dmabuf_formats lists those it accepts"
        );
        accepted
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

    /// Marks a pane's buffer as released, or destroys a retired one.
    pub(super) fn release(&mut self, wl_buffer: &WlBuffer) {
        for pane in self.surfaces.panes.values_mut() {
            if let Some(buffer) = &mut pane.buffer
                && &buffer.wl_buffer == wl_buffer
            {
                buffer.busy = false;
                return;
            }
        }
        self.surfaces.retired.release(wl_buffer);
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

    fn destroy(self, retired: &mut Retired) {
        self.viewport.destroy();
        self.subsurface.destroy();
        self.surface.destroy();
        if let Some(buffer) = self.buffer {
            retired.add(buffer);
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

#[cfg(test)]
mod tests {
    use std::os::unix::net::UnixStream;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    use rustix::fs::{MemfdFlags, memfd_create};
    use wayland_client::protocol::wl_shm::WlShm;

    use super::*;

    /// A `wl_buffer` on a connection with nothing at its other end.
    fn unread_wl_buffer() -> (Connection, UnixStream, WlBuffer) {
        let (ours, theirs) = UnixStream::pair().unwrap();
        let connection = Connection::from_socket(ours).unwrap();
        let queue = connection.new_event_queue::<Window>();
        let handle = queue.handle();
        let registry = connection.display().get_registry(&handle, Silent);
        let shm: WlShm = registry.bind(1, 1, &handle, Silent);
        let file = memfd_create("una-test", MemfdFlags::CLOEXEC).unwrap();
        let pool = shm.create_pool(file.as_fd(), 4, &handle, Silent);
        let wl_buffer = pool.create_buffer(0, 1, 1, 4, wl_shm::Format::Argb8888, &handle, Silent);
        (connection, theirs, wl_buffer)
    }

    /// A dmabuf's `Attached`, and whether its `released` has run.
    fn dmabuf_attached(wl_buffer: WlBuffer, busy: bool) -> (Attached, Arc<AtomicBool>) {
        let ran = Arc::new(AtomicBool::new(false));
        let flag = ran.clone();
        let attached = Attached {
            wl_buffer,
            backing: Backing::Dmabuf {
                _released: Released::new(move || flag.store(true, Ordering::Relaxed)),
            },
            busy,
        };
        (attached, ran)
    }

    #[test]
    fn a_dmabuf_the_compositor_holds_runs_its_released_only_once_the_compositor_releases_it() {
        let (_connection, _socket, wl_buffer) = unread_wl_buffer();
        let (attached, ran) = dmabuf_attached(wl_buffer.clone(), true);
        let mut retired = Retired::default();
        retired.add(attached);
        assert!(!ran.load(Ordering::Relaxed));
        retired.release(&wl_buffer);
        assert!(ran.load(Ordering::Relaxed));
        assert!(retired.0.is_empty());
    }

    #[test]
    fn a_dmabuf_the_compositor_does_not_hold_runs_its_released_when_retired() {
        let (_connection, _socket, wl_buffer) = unread_wl_buffer();
        let (attached, ran) = dmabuf_attached(wl_buffer, false);
        Retired::default().add(attached);
        assert!(ran.load(Ordering::Relaxed));
    }
}
