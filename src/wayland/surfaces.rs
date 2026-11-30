use std::collections::HashMap;
use std::os::fd::AsFd;
use std::sync::Mutex;

use smithay_client_toolkit::compositor::Region;
use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::shell::WaylandSurface;
use smithay_client_toolkit::subcompositor::SubcompositorState;
use wayland_client::protocol::wl_buffer::{self, WlBuffer};
use wayland_client::protocol::wl_callback::{self, WlCallback};
use wayland_client::protocol::wl_shm;
use wayland_client::protocol::wl_subsurface::WlSubsurface;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;
use wayland_protocols::wp::viewporter::client::wp_viewporter::WpViewporter;

use super::{Silent, Window};
use crate::surface::{
    self, Asked, Buffer, Dmabuf, Format, Memory, Placement, Presented, Released, SurfaceFrame,
};

/// The subsurfaces of the app-drawn panes, by the number of their `Surface`.
pub(super) struct Surfaces {
    subcompositor: SubcompositorState,
    viewporter: WpViewporter,
    panes: HashMap<u64, Pane>,
    retired: Retired,

    /// The shown panes from the bottom up, as last stacked.
    stack: Vec<u64>,

    /// The `on_frame` callbacks of panes in the build with no buffer to
    /// show, for the window's own frame callback.
    window_frame: Vec<Callback>,
}

/// What `Surface::on_frame` asks to run.
type Callback = Box<dyn FnOnce() + Send>;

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
            stack: Vec::new(),
            window_frame: Vec::new(),
        }
    }
}

impl Window {
    /// Places, fills or hides each pane's subsurface and commits it, and
    /// destroys the subsurfaces of dropped panes. Any pane `frames` does
    /// not name is hidden. The panes are stacked in the order of `frames`,
    /// the last on top.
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
                pane.apply(None, false);
            }
        }
        for number in surface::take_dropped() {
            if let Some(pane) = self.surfaces.panes.remove(&number) {
                pane.destroy(&mut self.surfaces.retired);
            }
        }
        named.retain(|number| self.surfaces.panes.contains_key(number));
        self.stack_panes(last_of_each(named));
    }

    /// Stacks the panes of `order` below the window, the first lowest, if
    /// the order changed since the last call.
    fn stack_panes(&mut self, order: Vec<u64>) {
        let parent = self.window.wl_surface();
        let panes = &self.surfaces.panes;
        for (number, above) in restack(&self.surfaces.stack, &order) {
            let subsurface = &panes[&number].subsurface;
            match above {
                Some(below) => subsurface.place_above(&panes[&below].surface),
                None => subsurface.place_below(parent),
            }
        }
        self.surfaces.stack = order;
    }

    /// Runs the `on_frame` callbacks handed to the window's frame callback.
    pub(super) fn window_frame_done(&mut self) {
        run(&mut self.surfaces.window_frame);
    }

    fn show_surface(&mut self, frame: SurfaceFrame) {
        if !self.surfaces.panes.contains_key(&frame.number) {
            if frame.placement.is_none() && frame.presented.is_none() {
                hand_on(&frame.asked, false, false, &mut self.surfaces.window_frame);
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
        let window_frame = &mut self.surfaces.window_frame;
        let buffered = pane.buffer.is_some();
        let waiting = hand_on(&frame.asked, placement.is_some(), buffered, window_frame);
        let framed = !waiting.is_empty();
        if framed {
            (pane.surface).frame(&self.queue, PaneFrame(Mutex::new(waiting)));
        }
        pane.apply(placement, framed);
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
    /// if anything changed or a frame callback was asked for.
    fn apply(&mut self, placement: Option<Placement>, framed: bool) {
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
            if framed {
                self.surface.commit();
            }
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

/// Hands on the `on_frame` callbacks waiting in `asked` of a pane in the
/// build. They are returned for the pane's own frame callback while it is
/// placed, and added to `window_frame` while it has no buffer. A pane with
/// a buffer and no placement keeps them waiting.
fn hand_on(
    asked: &Mutex<Asked>,
    placed: bool,
    buffered: bool,
    window_frame: &mut Vec<Callback>,
) -> Vec<Callback> {
    if !placed && buffered {
        return Vec::new();
    }
    let waiting = std::mem::take(&mut surface::lock(asked).on_frame);
    if placed {
        return waiting;
    }
    window_frame.extend(waiting);
    Vec::new()
}

/// `numbers` with each repeated number kept only where it last appears.
fn last_of_each(numbers: Vec<u64>) -> Vec<u64> {
    let mut kept: Vec<u64> = Vec::with_capacity(numbers.len());
    for (at, &number) in numbers.iter().enumerate() {
        if !numbers[at + 1..].contains(&number) {
            kept.push(number);
        }
    }
    kept
}

/// Takes the callbacks out of `callbacks` and runs each.
fn run(callbacks: &mut Vec<Callback>) {
    for done in std::mem::take(callbacks) {
        done();
    }
}

/// The moves that stack `order` from the bottom up below the window, or
/// none when it is `last`: each pane, with the pane it goes just above,
/// or `None` to go just below the window.
fn restack(last: &[u64], order: &[u64]) -> Vec<(u64, Option<u64>)> {
    if last == order {
        return Vec::new();
    }
    let below = std::iter::once(None).chain(order.iter().copied().map(Some));
    order.iter().copied().zip(below).collect()
}

/// The user data of a pane's frame callback: what the app asked to run
/// when it fires.
struct PaneFrame(Mutex<Vec<Callback>>);

impl Dispatch2<WlCallback, Window> for PaneFrame {
    fn event(
        &self,
        _: &mut Window,
        _: &WlCallback,
        event: wl_callback::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        if let wl_callback::Event::Done { .. } = event {
            run(&mut surface::lock(&self.0));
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
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use rustix::fs::{MemfdFlags, memfd_create};
    use wayland_client::protocol::wl_shm::WlShm;

    use super::*;
    use crate::grid::{CellRect, Size};
    use crate::panes::PaneTree;
    use crate::surface::Surface;
    use crate::ui::{FrameInput, PanePart, Ui};

    /// The surfaces one frame of `build` at `now_ms` hands to the window.
    fn surface_frames(ui: &mut Ui, now_ms: u64, build: impl FnMut(&mut Ui)) -> Vec<SurfaceFrame> {
        let input = FrameInput {
            window: Size {
                width: 1000,
                height: 800,
            },
            scale: 120,
            metrics: crate::ui::test::metrics(),
            now_ms,
            refresh_millihertz: None,
            events: Vec::new(),
            clipboard: None,
            clipboard_types: Vec::new(),
            primary: None,
            primary_types: Vec::new(),
        };
        ui.frame(input, build);
        ui.take_surfaces()
    }

    /// A counter, and an `on_frame` callback that adds one to it.
    fn counted() -> (Arc<AtomicUsize>, impl FnOnce() + Send + 'static) {
        let count = Arc::new(AtomicUsize::new(0));
        let added = count.clone();
        (count, move || _ = added.fetch_add(1, Ordering::Relaxed))
    }

    #[test]
    fn on_frame_callbacks_wait_while_the_pane_is_not_in_the_build() {
        let mut surface = Surface::new();
        let (count, done) = counted();
        surface.on_frame(done);
        let mut ui = Ui::new();
        let frames = surface_frames(&mut ui, 0, |ui| ui.label("no pane"));
        assert!(frames.is_empty());
        assert_eq!(surface::lock(&surface.asked()).on_frame.len(), 1);
        assert_eq!(count.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn on_frame_callbacks_are_taken_once_the_pane_is_built_for_the_window_frame_until_it_has_a_buffer()
     {
        let mut surface = Surface::new();
        let (count, done) = counted();
        surface.on_frame(done);
        let mut ui = Ui::new();
        let frames = surface_frames(&mut ui, 0, |ui| _ = ui.surface(&mut surface));
        let mut window_frame = Vec::new();
        let pane_frame = hand_on(&frames[0].asked, false, false, &mut window_frame);
        assert!(pane_frame.is_empty());
        assert_eq!(window_frame.len(), 1);
        assert!(surface::lock(&surface.asked()).on_frame.is_empty());

        let (_, done) = counted();
        surface.on_frame(done);
        let pane_frame = hand_on(&frames[0].asked, true, true, &mut window_frame);
        assert_eq!((pane_frame.len(), window_frame.len()), (1, 1));
        assert_eq!(count.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn on_frame_callbacks_of_a_built_pane_with_a_buffer_and_no_placement_wait() {
        let mut surface = Surface::new();
        let (count, done) = counted();
        surface.on_frame(done);
        let mut window_frame = Vec::new();
        let pane_frame = hand_on(&surface.asked(), false, true, &mut window_frame);
        assert!(pane_frame.is_empty());
        assert!(window_frame.is_empty());
        assert_eq!(surface::lock(&surface.asked()).on_frame.len(), 1);
        assert_eq!(count.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn a_surface_built_twice_in_a_frame_is_stacked_once_where_it_was_last_built() {
        assert_eq!(last_of_each(vec![1, 2, 1, 3, 3]), [2, 1, 3]);
        let order = last_of_each(vec![4, 4]);
        assert_eq!(restack(&[], &order), [(4, None)]);
    }

    #[test]
    fn an_on_frame_callback_runs_once() {
        let (count, done) = counted();
        let mut callbacks: Vec<Callback> = vec![Box::new(done)];
        run(&mut callbacks);
        run(&mut callbacks);
        assert_eq!(count.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn panes_are_restacked_bottom_up_in_build_order_only_when_the_order_changes() {
        let fresh = restack(&[], &[1, 2, 3]);
        assert_eq!(fresh, [(1, None), (2, Some(1)), (3, Some(2))]);
        assert_eq!(restack(&[1, 2, 3], &[1, 2, 3]), []);
        let swapped = restack(&[1, 2, 3], &[1, 3, 2]);
        assert_eq!(swapped, [(1, None), (3, Some(1)), (2, Some(3))]);
    }

    #[test]
    fn a_floated_panes_surface_is_handed_to_the_window_last_so_it_stacks_on_top() {
        let area = CellRect {
            column: 0,
            row: 0,
            columns: 100,
            rows: 40,
        };
        let mut tree = PaneTree::new(area, "chat".to_string());
        tree.add_transient("terminal".to_string());
        tree.add_transient("code".to_string());
        let mut surfaces = [Surface::new(), Surface::new(), Surface::new()];
        let numbers: Vec<u64> = surfaces.iter().map(Surface::number).collect();
        let mut ui = Ui::new();
        let mut order = Vec::new();
        for (now_ms, floated) in [(0, None), (1, None), (2, Some(0)), (3, Some(0))] {
            if let Some(pane) = floated {
                tree.float(pane, 40, 20);
            }
            let frames = surface_frames(&mut ui, now_ms, |ui| {
                ui.panes(&mut tree, |ui, pane, part| {
                    if part == PanePart::Content {
                        ui.surface(&mut surfaces[pane.id]);
                    }
                });
            });
            order = frames.iter().map(|frame| frame.number).collect();
        }
        assert_eq!(order.len(), 3);
        assert_eq!(order.last(), Some(&numbers[0]));
    }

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
