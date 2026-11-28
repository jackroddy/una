use std::fmt;
use std::os::fd::{AsFd, BorrowedFd, OwnedFd};
use std::ptr::NonNull;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

use rustix::fs::{MemfdFlags, ftruncate, memfd_create};
use rustix::mm::{MapFlags, ProtFlags, mmap, munmap};

use crate::grid::Rect;
use crate::input::Cursor;
use crate::text::Glyph;
use crate::theme::Rgba;
use crate::ui::Signal;

/// A scale of 1, in 120ths.
const ONE: u32 = 120;

/// How many released buffers the free list keeps for reuse.
const FREE_KEPT: usize = 8;

/// Memory the compositor released, kept for the next `Buffer::new` of its
/// size.
static FREE: Mutex<Vec<Memory>> = Mutex::new(Vec::new());

/// The numbers of the surfaces the app dropped, for the `wayland` module
/// to destroy.
static DROPPED: Mutex<Vec<u64>> = Mutex::new(Vec::new());

static NEXT_NUMBER: AtomicU64 = AtomicU64::new(1);

/// The formats and modifiers the compositor accepts for a dmabuf, or
/// `None` while it does not offer `zwp_linux_dmabuf_v1`.
static DMABUF_FORMATS: Mutex<Option<Vec<(u32, u64)>>> = Mutex::new(None);

/// The order of the bytes of one pixel.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    /// Bytes in the order red, green, blue, alpha, with alpha premultiplied.
    /// Where the compositor lacks this order, una swaps the red and blue
    /// bytes before it shows the buffer.
    Rgba,

    /// Bytes in the order blue, green, red, alpha, with alpha premultiplied.
    Bgra,
}

/// Pixels in shared memory. It is `Send`, so a worker thread can fill it.
pub struct Buffer {
    memory: Memory,
    width: u32,
    height: u32,
    format: Format,
}

impl Buffer {
    /// A buffer of `width` by `height` pixels. Memory reused from a buffer
    /// the compositor released still holds that buffer's pixels.
    ///
    /// # Panics
    ///
    /// When the system cannot make or map the memory.
    pub fn new(width: u32, height: u32, format: Format) -> Buffer {
        let len = width as usize * 4 * height as usize;
        let reused = {
            let mut free = lock(&FREE);
            let found = free.iter().position(|memory| memory.len == len);
            found.map(|index| free.swap_remove(index))
        };
        let memory = reused.unwrap_or_else(|| {
            Memory::new(len).unwrap_or_else(|error| panic!("cannot make a pixel buffer: {error}"))
        });
        Buffer {
            memory,
            width,
            height,
            format,
        }
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// The bytes from one row to the next.
    pub fn stride(&self) -> usize {
        self.width as usize * 4
    }

    pub fn pixels(&mut self) -> &mut [u8] {
        self.memory.bytes()
    }

    pub(crate) fn format(&self) -> Format {
        self.format
    }

    /// Swaps the first and third byte of every pixel, which turns `Rgba`
    /// into `Bgra` and back.
    pub(crate) fn swap_red_blue(&mut self) {
        for pixel in self.memory.bytes().as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        self.format = match self.format {
            Format::Rgba => Format::Bgra,
            Format::Bgra => Format::Rgba,
        };
    }

    /// Blends `color` over the buffer by `glyph`'s coverage, with the
    /// glyph's cell at `x`, `y`, and leaves out what falls off the buffer.
    pub(crate) fn blend_glyph(&mut self, x: i32, y: i32, glyph: &Glyph, color: Rgba) {
        let (left, top) = (x + glyph.left, y + glyph.top);
        let columns = left.max(0)..(left + glyph.width as i32).min(self.width as i32);
        let rows = top.max(0)..(top + glyph.height as i32).min(self.height as i32);
        let order = match self.format {
            Format::Rgba => [0, 1, 2],
            Format::Bgra => [2, 1, 0],
        };
        let stride = self.stride();
        let pixels = self.memory.bytes();
        for row in rows {
            let mask = (row - top) as usize * glyph.width as usize;
            for column in columns.clone() {
                let coverage = glyph.coverage[mask + (column - left) as usize];
                if coverage == 0 {
                    continue;
                }
                let alpha = color[3] * coverage as f32 / 255.0;
                let at = row as usize * stride + column as usize * 4;
                let pixel = &mut pixels[at..at + 4];
                for (channel, byte) in order.into_iter().enumerate() {
                    pixel[byte] = (color[channel] * alpha * 255.0
                        + pixel[byte] as f32 * (1.0 - alpha))
                        .round() as u8;
                }
                pixel[3] = (alpha * 255.0 + pixel[3] as f32 * (1.0 - alpha)).round() as u8;
            }
        }
    }

    pub(crate) fn into_memory(self) -> Memory {
        self.memory
    }

    pub(crate) fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }
}

/// A buffer on the GPU, shared as a dmabuf.
pub struct Dmabuf {
    pub width: u32,
    pub height: u32,

    /// The DRM format code.
    pub format: u32,
    pub modifier: u64,
    pub planes: Vec<Plane>,
}

/// One plane of a `Dmabuf`.
pub struct Plane {
    pub fd: OwnedFd,

    /// The bytes from the start of the file to the plane's first pixel.
    pub offset: u32,

    /// The bytes from one row to the next.
    pub stride: u32,
}

/// Why `Surface::present_dmabuf` refused a buffer.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DmabufError {
    /// The compositor does not offer `zwp_linux_dmabuf_v1`.
    Missing,

    /// The compositor does not accept the buffer's format with its
    /// modifier. `App::dmabuf_formats` lists what it accepts.
    Unsupported,

    /// The buffer has no plane, or more than four.
    Planes,
}

impl fmt::Display for DmabufError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            DmabufError::Missing => write!(f, "the compositor does not offer zwp_linux_dmabuf_v1"),
            DmabufError::Unsupported => {
                write!(
                    f,
                    "the compositor does not accept the dmabuf's format and modifier"
                )
            }
            DmabufError::Planes => write!(f, "a dmabuf has one to four planes"),
        }
    }
}

impl std::error::Error for DmabufError {}

/// Whether a compositor that accepts `formats`, or `None` for one without
/// `zwp_linux_dmabuf_v1`, can show `dmabuf`.
fn check(formats: Option<&[(u32, u64)]>, dmabuf: &Dmabuf) -> Result<(), DmabufError> {
    let formats = formats.ok_or(DmabufError::Missing)?;
    if !(1..=4).contains(&dmabuf.planes.len()) {
        return Err(DmabufError::Planes);
    }
    if !formats.contains(&(dmabuf.format, dmabuf.modifier)) {
        return Err(DmabufError::Unsupported);
    }
    Ok(())
}

/// Records the formats and modifiers the compositor accepts for a dmabuf.
pub(crate) fn set_dmabuf_formats(formats: Vec<(u32, u64)>) {
    *lock(&DMABUF_FORMATS) = Some(formats);
}

/// A buffer the app presented to a surface.
pub(crate) enum Presented {
    Shm(Buffer),
    Dmabuf(Dmabuf, Released),
}

impl Presented {
    fn size(&self) -> (u32, u32) {
        match self {
            Presented::Shm(buffer) => buffer.size(),
            Presented::Dmabuf(dmabuf, _) => (dmabuf.width, dmabuf.height),
        }
    }
}

/// What runs once una no longer shows a dmabuf, when this value drops.
pub(crate) struct Released(Option<Box<dyn FnOnce() + Send>>);

impl Released {
    pub(crate) fn new(released: impl FnOnce() + Send + 'static) -> Released {
        Released(Some(Box::new(released)))
    }
}

impl Drop for Released {
    fn drop(&mut self) {
        if let Some(released) = self.0.take() {
            released();
        }
    }
}

/// A mapped memory file.
pub(crate) struct Memory {
    file: OwnedFd,
    ptr: NonNull<u8>,
    len: usize,
}

// SAFETY: the mapping belongs to this value alone, and only `&mut self`
// reaches its bytes
unsafe impl Send for Memory {}

impl Memory {
    fn new(len: usize) -> rustix::io::Result<Memory> {
        let file = memfd_create("una-buffer", MemfdFlags::CLOEXEC)?;
        ftruncate(&file, len as u64)?;
        if len == 0 {
            return Ok(Memory {
                file,
                ptr: NonNull::dangling(),
                len,
            });
        }

        // SAFETY: a new shared mapping of a file this value owns, at no
        // fixed address, so it overlaps no other memory
        let ptr = unsafe {
            mmap(
                std::ptr::null_mut(),
                len,
                ProtFlags::READ | ProtFlags::WRITE,
                MapFlags::SHARED,
                &file,
                0,
            )
        }?;
        let ptr = NonNull::new(ptr.cast()).expect("mmap does not return null");
        Ok(Memory { file, ptr, len })
    }

    fn bytes(&mut self) -> &mut [u8] {
        // SAFETY: `ptr` is a live mapping of `len` bytes, or dangling with
        // a length of 0, and `&mut self` keeps any other borrow out
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) }
    }

    pub(crate) fn file(&self) -> BorrowedFd<'_> {
        self.file.as_fd()
    }

    pub(crate) fn len(&self) -> usize {
        self.len
    }
}

impl Drop for Memory {
    fn drop(&mut self) {
        if self.len > 0 {
            // SAFETY: the mapping made in `new`, unmapped once, with no
            // borrow of its bytes left as `self` is going
            let _ = unsafe { munmap(self.ptr.as_ptr().cast(), self.len) };
        }
    }
}

/// Puts memory the compositor released on the free list.
pub(crate) fn recycle(memory: Memory) {
    let mut free = lock(&FREE);
    if free.len() == FREE_KEPT {
        free.remove(0);
    }
    free.push(memory);
}

/// The numbers of the surfaces dropped since the last call.
pub(crate) fn take_dropped() -> Vec<u64> {
    std::mem::take(&mut *lock(&DROPPED))
}

pub(crate) fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// One app-drawn pane. The app keeps it for as long as the pane lives.
pub struct Surface {
    number: u64,
    asked: Arc<Mutex<Asked>>,
    cursor: Option<Cursor>,
}

/// What the app last asked of a surface.
#[derive(Default)]
pub(crate) struct Asked {
    /// The buffer waiting to be shown.
    pub presented: Option<Presented>,

    /// The size of the buffer last presented.
    pub size: (u32, u32),

    /// The part of the buffer that fills the pane, as x, y, width and
    /// height in buffer pixels.
    pub view: Option<[f64; 4]>,
}

impl Default for Surface {
    fn default() -> Surface {
        Surface::new()
    }
}

impl Surface {
    pub fn new() -> Surface {
        Surface {
            number: NEXT_NUMBER.fetch_add(1, Ordering::Relaxed),
            asked: Arc::default(),
            cursor: Some(Cursor::Default),
        }
    }

    /// Shows `buffer` from the next frame on.
    pub fn present(&mut self, buffer: Buffer) {
        self.replace(Presented::Shm(buffer));
    }

    /// Shows `dmabuf` from the next frame on, placed and viewed as a
    /// `Buffer` is. una passes no fence, so the app submits its drawing
    /// before it presents, and waits for it where the driver lacks
    /// implicit sync. una runs `released` once the compositor has released
    /// the buffer and una no longer shows it.
    ///
    /// # Errors
    ///
    /// When the compositor cannot take the buffer. una then drops
    /// `released` without running it.
    pub fn present_dmabuf(
        &mut self,
        dmabuf: Dmabuf,
        released: impl FnOnce() + Send + 'static,
    ) -> Result<(), DmabufError> {
        check(lock(&DMABUF_FORMATS).as_deref(), &dmabuf)?;
        let released = Released::new(released);
        self.replace(Presented::Dmabuf(dmabuf, released));
        Ok(())
    }

    fn replace(&mut self, presented: Presented) {
        let mut asked = lock(&self.asked);
        asked.size = presented.size();
        let old = asked.presented.replace(presented);

        // the lock goes first, as dropping a dmabuf runs the app's
        // released, which may present again
        drop(asked);
        drop(old);
    }

    /// Which part of the buffer fills the pane, in buffer pixels.
    pub fn view(&mut self, x: f64, y: f64, width: f64, height: f64) {
        lock(&self.asked).view = Some([x, y, width, height]);
    }

    /// Shows `cursor` while the pointer is over the pane, or hides the
    /// pointer there for `None`, from the next frame on.
    pub fn set_cursor(&mut self, cursor: Option<Cursor>) {
        self.cursor = cursor;
    }

    pub(crate) fn cursor(&self) -> Option<Cursor> {
        self.cursor
    }

    pub(crate) fn number(&self) -> u64 {
        self.number
    }

    pub(crate) fn asked(&self) -> Arc<Mutex<Asked>> {
        self.asked.clone()
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        lock(&DROPPED).push(self.number);
    }
}

/// What `Ui::surface` or `Ui::scrolled_surface` built.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct SurfaceSignal {
    pub signal: Signal,

    /// The pane's size in pixels.
    pub size: (u32, u32),

    /// The size differs from the last frame's.
    pub resized: bool,

    /// Where the user dragged a scroll bar of `Ui::scrolled_surface` to
    /// start the view, across and down, in the units of its `Span`.
    pub scrolled_to: (Option<f64>, Option<f64>),
}

/// Where a pane's surface goes in one frame.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) struct Placement {
    /// The surface's position in the window, in logical units.
    pub at: (i32, i32),

    /// The pixels of the window left clear: those the buffer covers, and
    /// one more on each side inside the clip.
    pub hole: Rect,

    /// The part of the buffer shown, as x, y, width and height in buffer
    /// pixels.
    pub source: [f64; 4],

    /// The size the source is shown at, in logical units.
    pub destination: (i32, i32),
}

/// What one frame does with one surface.
pub(crate) struct SurfaceFrame {
    pub number: u64,

    /// Where the surface goes, or `None` to hide it.
    pub placement: Option<Placement>,

    /// A buffer presented since the last frame.
    pub presented: Option<Presented>,
}

/// The step a pane's surface is placed and sized in at `scale` 120ths, as
/// physical pixels and as logical units: the least logical length that is
/// a whole number of pixels.
fn step(scale: u32) -> (i32, i32) {
    let common = gcd(scale, ONE);
    ((scale / common) as i32, (ONE / common) as i32)
}

fn gcd(a: u32, b: u32) -> u32 {
    if b == 0 { a } else { gcd(b, a % b) }
}

/// The part of a pane's box its content fills: from the first whole step
/// at or after the box's start, a whole number of steps long, and inside
/// the box. Empty when the box is narrower than that.
pub(crate) fn content(rect: Rect, scale: u32) -> Rect {
    let (pixels, _) = step(scale);
    let (x, width) = snap(rect.x, rect.right(), pixels);
    let (y, height) = snap(rect.y, rect.bottom(), pixels);
    Rect {
        x,
        y,
        width,
        height,
    }
}

/// The first multiple of `step` at or after `start`, and the length from
/// it to the last multiple at or before `end`, or 0.
fn snap(start: i32, end: i32, step: i32) -> (i32, i32) {
    let first = -(-start).div_euclid(step) * step;
    let last = end.div_euclid(step) * step;
    (first, (last - first).max(0))
}

/// Where the surface of a pane whose box is `rect` goes, with the box cut
/// to `clip` by its clipping ancestors, a buffer of `buffer` pixels, and
/// the app's `view` of it. `None` when no pixel of the buffer shows.
pub(crate) fn placement(
    rect: Rect,
    clip: Rect,
    buffer: (u32, u32),
    view: Option<[f64; 4]>,
    scale: u32,
) -> Option<Placement> {
    let content = content(rect, scale);
    let [view_x, view_y, view_width, view_height] =
        view.unwrap_or([0.0, 0.0, content.width as f64, content.height as f64]);
    let step = step(scale);
    let x = span(
        (content.x, content.right()),
        (clip.x, clip.right()),
        buffer.0,
        (view_x, view_width),
        step,
    )?;
    let y = span(
        (content.y, content.bottom()),
        (clip.y, clip.bottom()),
        buffer.1,
        (view_y, view_height),
        step,
    )?;
    Some(Placement {
        at: (x.logical, y.logical),
        hole: Rect {
            x: x.pixel,
            y: y.pixel,
            width: x.length,
            height: y.length,
        },
        source: [x.source, y.source, x.source_length, y.source_length],
        destination: (x.destination, y.destination),
    })
}

/// Where a surface goes along one axis.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Span {
    logical: i32,
    pixel: i32,

    /// The pixels the buffer covers from `pixel` on.
    length: i32,
    source: f64,
    source_length: f64,
    destination: i32,
}

/// Where a surface goes along one axis: `content` and `clip` are the
/// start and end pixels of the pane's content and of what shows of it,
/// `buffer` the buffer's length, `view` the start and length in buffer
/// pixels that fill the content, and `step` what `step` returns.
fn span(
    (content_start, content_end): (i32, i32),
    (clip_start, clip_end): (i32, i32),
    buffer: u32,
    (view_start, view_length): (f64, f64),
    (pixels, logical): (i32, i32),
) -> Option<Span> {
    let content_length = content_end - content_start;
    let usable = view_length > 0.0 && view_length.is_finite() && view_start.is_finite();
    if content_length <= 0 || !usable {
        return None;
    }

    // the window pixels per buffer pixel
    let zoom = content_length as f64 / view_length;
    let first = view_start.max(0.0);
    let last = (view_start + view_length).min(buffer as f64);
    if last <= first {
        return None;
    }
    let start = (content_start as f64 + (first - view_start) * zoom).max(clip_start as f64);
    let end = (content_start as f64 + (last - view_start) * zoom).min(clip_end as f64);

    // the tolerance keeps a whole pixel computed as 10.000000001 from
    // moving to the next one
    let start = (start - 1e-6).ceil() as i32;
    let end = (end + 1e-6).floor() as i32;

    // whole steps, as Hyprland rounds the window's position on the output
    // and the surface's separately: a surface a whole number of pixels
    // from the window's corner, and a whole number long, lands exactly
    // where una put the hole and is drawn one texel per pixel
    let (pixel, length) = snap(start, end, pixels);
    if length == 0 {
        return None;
    }
    let source = (view_start + (pixel - content_start) as f64 / zoom).max(0.0);
    Some(Span {
        logical: pixel / pixels * logical,
        pixel,
        length,
        source,
        source_length: (length as f64 / zoom).min(buffer as f64 - source),
        destination: length / pixels * logical,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCALES: [u32; 4] = [120, 150, 180, 240];

    #[test]
    fn the_step_is_the_least_logical_length_that_is_whole_pixels() {
        let steps = SCALES.map(step);
        assert_eq!(steps, [(1, 1), (5, 4), (3, 2), (2, 1)]);
    }

    #[test]
    fn content_starts_on_a_whole_step_is_whole_steps_long_and_stays_inside_the_box() {
        for scale in SCALES {
            let (pixels, _) = step(scale);
            for x in -20..20 {
                for width in 0..30 {
                    let box_ = rect(x, 0, width, 10);
                    let content = content(box_, scale);
                    let at = format!("{x} wide {width} at {scale}");
                    assert_eq!(content.x.rem_euclid(pixels), 0, "{at}");
                    assert_eq!(content.width % pixels, 0, "{at}");
                    assert!(content.x - x < pixels, "{at}");
                    if content.width > 0 {
                        assert!(content.x >= x && content.right() <= box_.right(), "{at}");
                    }
                    assert!(box_.right() - content.right() < 2 * pixels, "{at}");
                }
            }
        }
    }

    #[test]
    fn at_a_scale_of_one_and_a_quarter_content_starts_on_a_multiple_of_five_pixels() {
        assert_eq!(content(rect(17, 17, 966, 716), 150), rect(20, 20, 960, 710));
        assert_eq!(content(rect(17, 17, 966, 716), 120), rect(17, 17, 966, 716));
        assert_eq!(content(rect(17, 17, 966, 716), 180), rect(18, 18, 963, 714));
        assert_eq!(content(rect(17, 17, 966, 716), 240), rect(18, 18, 964, 714));
    }

    #[test]
    fn a_box_narrower_than_one_step_gets_an_empty_pane() {
        assert_eq!(content(rect(0, 0, 4, 10), 150).width, 0);
        assert_eq!(content(rect(3, 0, 6, 10), 150).width, 0);
        assert_eq!(content(rect(1, 0, 2, 10), 180).width, 0);
        assert_eq!(
            placement(rect(0, 0, 4, 10), WINDOW, (4, 10), None, 150),
            None
        );
    }

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    const WINDOW: Rect = Rect {
        x: 0,
        y: 0,
        width: 1000,
        height: 1000,
    };

    #[test]
    fn a_buffer_the_size_of_the_content_fills_it_one_texel_per_pixel() {
        let box_ = rect(17, 17, 966, 716);
        let placed = placement(box_, WINDOW, (960, 710), None, 150).unwrap();
        assert_eq!(placed.at, (16, 16));
        assert_eq!(placed.hole, rect(20, 20, 960, 710));
        assert_eq!(placed.source, [0.0, 0.0, 960.0, 710.0]);
        assert_eq!(placed.destination, (768, 568));
    }

    #[test]
    fn a_buffer_smaller_than_the_pane_shows_the_whole_steps_it_covers() {
        let placed = placement(rect(10, 10, 100, 80), WINDOW, (60, 50), None, 120).unwrap();
        assert_eq!(placed.hole, rect(10, 10, 60, 50));
        assert_eq!(placed.source, [0.0, 0.0, 60.0, 50.0]);
        let placed = placement(rect(0, 0, 100, 80), WINDOW, (62, 50), None, 150).unwrap();
        assert_eq!(placed.hole, rect(0, 0, 60, 50));
        assert_eq!(placed.source, [0.0, 0.0, 60.0, 50.0]);
        assert_eq!(placed.destination, (48, 40));
    }

    #[test]
    fn a_buffer_larger_than_the_pane_is_cut_at_the_pane() {
        let placed = placement(rect(10, 10, 100, 80), WINDOW, (300, 300), None, 120).unwrap();
        assert_eq!(placed.hole, rect(10, 10, 100, 80));
        assert_eq!(placed.source, [0.0, 0.0, 100.0, 80.0]);
        assert_eq!(placed.destination, (100, 80));
    }

    #[test]
    fn a_view_of_half_the_buffer_fills_the_pane_at_twice_the_size() {
        let view = Some([20.0, 10.0, 50.0, 40.0]);
        let placed = placement(rect(0, 0, 100, 80), WINDOW, (100, 80), view, 120).unwrap();
        assert_eq!(placed.hole, rect(0, 0, 100, 80));
        assert_eq!(placed.source, [20.0, 10.0, 50.0, 40.0]);
        assert_eq!(placed.destination, (100, 80));
        let placed = placement(rect(0, 0, 100, 80), WINDOW, (100, 80), view, 150).unwrap();
        assert_eq!(placed.hole, rect(0, 0, 100, 80));
        assert_eq!(placed.destination, (80, 64));
    }

    #[test]
    fn a_view_past_the_buffers_edge_shows_only_the_buffer_and_never_asks_for_more() {
        let view = Some([-25.0, 0.0, 50.0, 40.0]);
        let placed = placement(rect(0, 0, 100, 80), WINDOW, (100, 80), view, 120).unwrap();
        assert_eq!(placed.hole, rect(50, 0, 50, 80));
        assert_eq!(placed.source, [0.0, 0.0, 25.0, 40.0]);
        let view = Some([90.0, 70.0, 50.0, 40.0]);
        let placed = placement(rect(0, 0, 100, 80), WINDOW, (100, 80), view, 120).unwrap();
        assert_eq!(placed.hole, rect(0, 0, 20, 20));
        assert_eq!(placed.source, [90.0, 70.0, 10.0, 10.0]);
    }

    #[test]
    fn a_panned_view_starts_its_surface_on_the_next_whole_step() {
        let view = Some([-2.0, 0.0, 100.0, 80.0]);
        let placed = placement(rect(0, 0, 100, 80), WINDOW, (100, 80), view, 150).unwrap();
        assert_eq!(placed.hole, rect(5, 0, 95, 80));
        assert_eq!(placed.at, (4, 0));
        assert_eq!(placed.source, [3.0, 0.0, 95.0, 80.0]);
        assert_eq!(placed.destination, (76, 64));
    }

    #[test]
    fn a_view_entirely_off_the_buffer_shows_nothing() {
        let view = Some([200.0, 0.0, 50.0, 40.0]);
        assert_eq!(
            placement(rect(0, 0, 100, 80), WINDOW, (100, 80), view, 120),
            None
        );
    }

    #[test]
    fn a_pane_cut_by_a_clipping_box_shows_the_whole_steps_inside_it() {
        let clip = rect(0, 0, 50, 1000);
        let placed = placement(rect(20, 0, 100, 80), clip, (100, 80), None, 120).unwrap();
        assert_eq!(placed.hole, rect(20, 0, 30, 80));
        assert_eq!(placed.source, [0.0, 0.0, 30.0, 80.0]);
        let clip = rect(40, 0, 50, 1000);
        let placed = placement(rect(20, 0, 100, 80), clip, (100, 80), None, 120).unwrap();
        assert_eq!(placed.hole, rect(40, 0, 50, 80));
        assert_eq!(placed.source, [20.0, 0.0, 50.0, 80.0]);
        let clip = rect(0, 0, 52, 1000);
        let placed = placement(rect(0, 0, 100, 80), clip, (100, 80), None, 150).unwrap();
        assert_eq!(placed.hole, rect(0, 0, 50, 80));
    }

    #[test]
    fn an_empty_buffer_or_pane_shows_nothing() {
        assert_eq!(
            placement(rect(0, 0, 10, 10), WINDOW, (0, 0), None, 120),
            None
        );
        assert_eq!(
            placement(rect(0, 0, 0, 10), WINDOW, (10, 10), None, 120),
            None
        );
    }

    #[test]
    fn a_new_buffer_takes_released_memory_of_its_size() {
        let mut buffer = Buffer::new(3, 2, Format::Rgba);
        assert_eq!(buffer.stride(), 12);
        assert_eq!(buffer.pixels().len(), 24);
        buffer.pixels()[0] = 7;
        recycle(buffer.into_memory());
        let mut again = Buffer::new(2, 3, Format::Bgra);
        assert_eq!(again.pixels()[0], 7);
    }

    #[test]
    fn swapping_red_and_blue_turns_rgba_into_bgra() {
        let mut buffer = Buffer::new(1, 1, Format::Rgba);
        buffer.pixels().copy_from_slice(&[1, 2, 3, 4]);
        buffer.swap_red_blue();
        assert_eq!(buffer.pixels(), [3, 2, 1, 4]);
        assert_eq!(buffer.format(), Format::Bgra);
    }

    #[test]
    fn a_dropped_surface_is_listed_for_the_wayland_module_once() {
        let surface = Surface::new();
        let number = surface.number();
        drop(surface);
        assert!(take_dropped().contains(&number));
        assert!(!take_dropped().contains(&number));
    }

    fn dmabuf(format: u32, modifier: u64, planes: usize) -> Dmabuf {
        let plane = || Plane {
            fd: memfd_create("una-test", MemfdFlags::CLOEXEC).unwrap(),
            offset: 0,
            stride: 16,
        };
        Dmabuf {
            width: 4,
            height: 4,
            format,
            modifier,
            planes: (0..planes).map(|_| plane()).collect(),
        }
    }

    #[test]
    fn a_dmabuf_is_taken_only_in_a_format_and_modifier_the_compositor_accepts() {
        let formats = [(1, 0), (2, 7)];
        assert_eq!(check(Some(&formats), &dmabuf(2, 7, 1)), Ok(()));
        assert_eq!(
            check(Some(&formats), &dmabuf(2, 0, 1)),
            Err(DmabufError::Unsupported)
        );
        assert_eq!(check(None, &dmabuf(1, 0, 1)), Err(DmabufError::Missing));
    }

    #[test]
    fn a_dmabuf_without_a_plane_or_with_more_than_four_is_refused() {
        let formats = [(1, 0)];
        assert_eq!(
            check(Some(&formats), &dmabuf(1, 0, 0)),
            Err(DmabufError::Planes)
        );
        assert_eq!(check(Some(&formats), &dmabuf(1, 0, 4)), Ok(()));
        assert_eq!(
            check(Some(&formats), &dmabuf(1, 0, 5)),
            Err(DmabufError::Planes)
        );
    }

    #[test]
    fn a_dmabuf_replaced_before_it_was_shown_runs_its_released() {
        let ran = Arc::new(AtomicU64::new(0));
        let mut surface = Surface::new();
        let counter = ran.clone();
        let released = Released::new(move || {
            counter.fetch_add(1, Ordering::Relaxed);
        });
        surface.replace(Presented::Dmabuf(dmabuf(1, 0, 1), released));
        assert_eq!(ran.load(Ordering::Relaxed), 0);
        surface.present(Buffer::new(1, 1, Format::Rgba));
        assert_eq!(ran.load(Ordering::Relaxed), 1);
    }

    /// A buffer of `width` by 1 pixels, each blue at half alpha.
    fn half_blue(width: u32, format: Format) -> Buffer {
        let mut buffer = Buffer::new(width, 1, format);
        let pixel = match format {
            Format::Rgba => [0, 0, 128, 128],
            Format::Bgra => [128, 0, 0, 128],
        };
        for chunk in buffer.pixels().as_chunks_mut::<4>().0 {
            *chunk = pixel;
        }
        buffer
    }

    /// A mask one pixel high of `coverage`, placed `left` pixels into its cell.
    fn mask(left: i32, coverage: &[u8]) -> Glyph {
        Glyph {
            width: coverage.len() as u32,
            height: 1,
            left,
            top: 0,
            coverage: coverage.to_vec(),
        }
    }

    #[test]
    fn a_glyph_blends_its_colour_over_the_pixels_by_its_coverage_in_either_format() {
        let red = [1.0, 0.0, 0.0, 1.0];
        let mut buffer = half_blue(3, Format::Rgba);
        buffer.blend_glyph(0, 0, &mask(0, &[255, 0, 51]), red);
        assert_eq!(
            buffer.pixels(),
            [255, 0, 0, 255, 0, 0, 128, 128, 51, 0, 102, 153]
        );
        let mut buffer = half_blue(3, Format::Bgra);
        buffer.blend_glyph(0, 0, &mask(0, &[255, 0, 51]), red);
        assert_eq!(
            buffer.pixels(),
            [0, 0, 255, 255, 128, 0, 0, 128, 102, 0, 51, 153]
        );
    }

    #[test]
    fn a_glyph_over_the_buffers_edges_draws_only_the_pixels_inside() {
        let white = [1.0; 4];
        let mut buffer = half_blue(2, Format::Rgba);
        buffer.blend_glyph(-2, 0, &mask(1, &[255, 255, 255, 255]), white);
        assert_eq!(buffer.pixels(), [255; 8]);
        let mut buffer = half_blue(2, Format::Rgba);
        buffer.blend_glyph(1, 0, &mask(0, &[255, 255, 255]), white);
        assert_eq!(buffer.pixels(), [0, 0, 128, 128, 255, 255, 255, 255]);
        let mut buffer = half_blue(2, Format::Rgba);
        buffer.blend_glyph(0, -1, &mask(0, &[255, 255]), white);
        buffer.blend_glyph(0, 1, &mask(0, &[255, 255]), white);
        buffer.blend_glyph(5, 0, &mask(0, &[255, 255]), white);
        assert_eq!(buffer.pixels(), [0, 0, 128, 128, 0, 0, 128, 128]);
    }
}
