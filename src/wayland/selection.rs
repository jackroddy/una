use std::ffi::OsString;
use std::io::{ErrorKind, Read};
use std::os::fd::OwnedFd;
use std::os::unix::ffi::OsStringExt;
use std::path::PathBuf;

use calloop::PostAction;
use smithay_client_toolkit::data_device_manager::data_device::{DataDevice, DataDeviceHandler};
use smithay_client_toolkit::data_device_manager::data_offer::{
    DataOfferHandler, DragOffer, receive_to_fd,
};
use smithay_client_toolkit::data_device_manager::data_source::{
    CopyPasteSource, DataSourceHandler,
};
use smithay_client_toolkit::data_device_manager::{DataDeviceManagerState, ReadPipe, WritePipe};
use smithay_client_toolkit::primary_selection::PrimarySelectionManagerState;
use smithay_client_toolkit::primary_selection::device::{
    PrimarySelectionDevice, PrimarySelectionDeviceHandler,
};
use smithay_client_toolkit::primary_selection::selection::{
    PrimarySelectionSource, PrimarySelectionSourceHandler,
};
use smithay_client_toolkit::shell::WaylandSurface;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_data_device::WlDataDevice;
use wayland_client::protocol::wl_data_device_manager::DndAction;
use wayland_client::protocol::wl_data_source::WlDataSource;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1;
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1;

use super::{Window, physical_at};
use crate::input::Event;
use crate::ui::{SelectionOffer, TEXT_TYPES};

/// The type of a list of files another app drags.
const URI_LIST: &str = "text/uri-list";

pub(crate) const CLIPBOARD: usize = 0;
pub(crate) const PRIMARY: usize = 1;

/// The clipboard and the primary selection of the seat.
pub(super) struct Selections {
    data: Option<DataDeviceManagerState>,
    primary: Option<PrimarySelectionManagerState>,
    data_device: Option<DataDevice>,
    primary_device: Option<PrimarySelectionDevice>,
    clipboard_source: Option<CopyPasteSource>,
    primary_source: Option<PrimarySelectionSource>,

    /// The text una last read or set, clipboard first.
    texts: [Option<String>; 2],

    /// The MIME types of the offer on each selection, clipboard first,
    /// without `own_mime`.
    types: [Vec<String>; 2],

    /// The app's offer on each selection, clipboard first.
    offers: [Option<SelectionOffer>; 2],

    /// The reads begun and texts set, clipboard first, so that a read
    /// which ends after a newer read or set began is dropped.
    reads: [u64; 2],

    /// The serial of the latest keyboard enter, key press or button press.
    pub serial: Option<u32>,

    /// A type only una's own sources offer, with the process id in it,
    /// so una knows its own selection when the compositor offers it back.
    own_mime: String,

    /// The drag of files from another app over the window.
    drag: Option<DragIn>,

    /// The drags begun, so that a read which ends after its drag left
    /// is dropped.
    drags: u64,
}

/// A drag of files from another app, from its enter until its drop is
/// finished or it leaves.
struct DragIn {
    offer: DragOffer,

    /// The count in `Selections::drags` when it entered.
    number: u64,

    /// The pointer in pixels.
    at: (f64, f64),

    /// The paths, once read.
    paths: Option<Vec<PathBuf>>,
    dropped: bool,
}

impl Selections {
    pub fn bind(globals: &GlobalList, queue: &QueueHandle<Window>) -> Selections {
        Selections {
            data: DataDeviceManagerState::bind(globals, queue).ok(),
            primary: PrimarySelectionManagerState::bind(globals, queue).ok(),
            data_device: None,
            primary_device: None,
            clipboard_source: None,
            primary_source: None,
            texts: [None, None],
            types: [Vec::new(), Vec::new()],
            offers: [None, None],
            reads: [0; 2],
            serial: None,
            own_mime: format!("application/x-una-{}", std::process::id()),
            drag: None,
            drags: 0,
        }
    }

    pub fn add_seat(&mut self, queue: &QueueHandle<Window>, seat: &WlSeat) {
        if self.data_device.is_none() {
            self.data_device = (self.data.as_ref()).map(|data| data.get_data_device(queue, seat));
        }
        if self.primary_device.is_none() {
            self.primary_device =
                (self.primary.as_ref()).map(|primary| primary.get_selection_device(queue, seat));
        }
    }

    /// The text of selection `which`, as una last read or set it.
    pub fn text(&self, which: usize) -> Option<String> {
        self.texts[which].clone()
    }

    pub fn types(&self, which: usize) -> Vec<String> {
        self.types[which].clone()
    }

    /// Puts `offer` on selection `which`, with `text` as the text una
    /// keeps for it.
    pub fn offer(
        &mut self,
        queue: &QueueHandle<Window>,
        which: usize,
        offer: SelectionOffer,
        text: Option<String>,
    ) {
        self.texts[which] = text;
        self.reads[which] += 1;
        self.types[which] = offer.types.clone();
        let mimes = (self.types[which].iter().map(String::as_str)).chain([self.own_mime.as_str()]);
        match which {
            CLIPBOARD => {
                if let (Some(data), Some(device), Some(serial)) =
                    (&self.data, &self.data_device, self.serial)
                {
                    let source = data.create_copy_paste_source(queue, mimes);
                    source.set_selection(device, serial);
                    self.clipboard_source = Some(source);
                }
            }
            _ => {
                if let (Some(primary), Some(device), Some(serial)) =
                    (&self.primary, &self.primary_device, self.serial)
                {
                    let source = primary.create_selection_source(queue, mimes);
                    source.set_selection(device, serial);
                    self.primary_source = Some(source);
                }
            }
        }
        self.offers[which] = Some(offer);
    }

    /// Has the offer on selection `which` write its data in `mime` to
    /// `pipe`, which is closed when the offer has no `mime`.
    pub fn receive(&self, which: usize, mime: String, pipe: OwnedFd) {
        if !self.types[which].contains(&mime) {
            return;
        }
        match which {
            CLIPBOARD => {
                let offer =
                    (self.data_device.as_ref()).and_then(|ours| ours.data().selection_offer());
                if let Some(offer) = offer {
                    receive_to_fd(offer.inner(), mime, pipe);
                }
            }
            _ => {
                let offer =
                    (self.primary_device.as_ref()).and_then(|ours| ours.data().selection_offer());
                if let Some(offer) = offer {
                    offer.receive_to_fd(mime, pipe);
                }
            }
        }
    }

    /// Hands `pipe` to the source of the app's offer on selection `which`,
    /// when it offers `mime`.
    fn send(&mut self, which: usize, mime: &str, pipe: WritePipe) {
        let Some(offer) = self.offers[which].as_mut() else {
            return;
        };
        if offer.types.iter().any(|offered| offered == mime) {
            (offer.source)(mime, pipe.into());
        }
    }

    /// Keeps the types of `mimes`, the offer now on selection `which`, and
    /// returns the text type to read from it. That is `None` when it has
    /// no text or is una's own, which offers `own_mime`.
    fn offered(&mut self, which: usize, mimes: &[String]) -> Option<&'static str> {
        let own = mimes.contains(&self.own_mime);
        self.types[which] = (mimes.iter())
            .filter(|mime| **mime != self.own_mime)
            .cloned()
            .collect();
        let mime = pick(mimes, &self.own_mime);
        if mime.is_none() && !own {
            self.texts[which] = None;
            self.reads[which] += 1;
        }
        mime
    }
}

/// The text type to read from an offer of `mimes`, or `None` when it has
/// no text or is una's own, which offers `own_mime`.
fn pick(mimes: &[String], own_mime: &str) -> Option<&'static str> {
    if mimes.iter().any(|mime| mime == own_mime) {
        return None;
    }
    (TEXT_TYPES.into_iter()).find(|&mime| mimes.iter().any(|offered| offered == mime))
}

/// The local paths of the `file:` URIs in a `text/uri-list`, as RFC 2483
/// lays it out. A URI that names another host is left out.
fn uri_paths(list: &str) -> Vec<PathBuf> {
    (list.lines())
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .filter_map(|uri| {
            let rest = uri.strip_prefix("file://")?;
            let (host, path) = rest.split_at(rest.find('/')?);
            let local = host.is_empty() || host == "localhost";
            local.then(|| PathBuf::from(OsString::from_vec(percent_decoded(path))))
        })
        .collect()
}

/// `text` with each `%` and two hex digits replaced by the byte they name.
fn percent_decoded(text: &str) -> Vec<u8> {
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = (bytes.get(i + 1..i + 3))
            .filter(|hex| hex.iter().all(u8::is_ascii_hexdigit))
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(byte)) => {
                decoded.push(byte);
                i += 3;
            }
            (byte, _) => {
                decoded.push(byte);
                i += 1;
            }
        }
    }
    decoded
}

impl Window {
    /// Reads the text another app offers on selection `which` as it
    /// arrives through `pipe`, and keeps it.
    fn read_selection(&mut self, which: usize, pipe: ReadPipe) {
        self.selections.reads[which] += 1;
        let read = self.selections.reads[which];
        self.read_pipe(pipe, move |window, bytes| {
            if let (Some(bytes), true) = (bytes, window.selections.reads[which] == read) {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                window.selections.texts[which] = Some(text);
                window.request_frame();
            }
        });
    }

    /// Reads `pipe` to its end as its bytes arrive, then calls `done`
    /// with them, or with `None` when the read fails.
    fn read_pipe(
        &mut self,
        pipe: ReadPipe,
        done: impl FnOnce(&mut Window, Option<Vec<u8>>) + 'static,
    ) {
        if rustix::io::ioctl_fionbio(&pipe, true).is_err() {
            done(self, None);
            return;
        }
        let mut bytes = Vec::new();
        let mut chunk = [0; 4096];
        let mut done = Some(done);
        let _ = self
            .loop_handle
            .insert_source(pipe, move |(), file, window| {
                let read = loop {
                    match (&**file).read(&mut chunk) {
                        Ok(0) => break Some(std::mem::take(&mut bytes)),
                        Ok(n) => bytes.extend_from_slice(&chunk[..n]),
                        Err(error) if error.kind() == ErrorKind::WouldBlock => {
                            return PostAction::Continue;
                        }
                        Err(error) if error.kind() == ErrorKind::Interrupted => {}
                        Err(_) => break None,
                    }
                };
                if let Some(done) = done.take() {
                    done(window, read);
                }
                PostAction::Remove
            });
    }

    /// Keeps the paths read for drag `number`, and finishes its drop if
    /// it was dropped while they were read.
    fn drag_read(&mut self, number: u64, paths: Vec<PathBuf>) {
        let Some(drag) = (self.selections.drag.as_mut()).filter(|drag| drag.number == number)
        else {
            return;
        };
        drag.paths = Some(paths.clone());
        let dropped = drag.dropped;
        if !paths.is_empty() {
            self.push(Event::DragEntered { paths });
        }
        if dropped {
            self.finish_drop();
        }
    }

    /// Hands the frame the drop of the drag from another app, and tells
    /// that app the drop is done.
    fn finish_drop(&mut self) {
        let Some(drag) = self.selections.drag.take() else {
            return;
        };
        self.push(Event::Dropped { at: drag.at });
        drag.offer.finish();
        drag.offer.destroy();
    }
}

impl DataDeviceHandler for Window {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        x: f64,
        y: f64,
        surface: &WlSurface,
    ) {
        self.selections.drag = None;
        if surface != self.window.wl_surface() {
            return;
        }
        let Some(offer) =
            (self.selections.data_device.as_ref()).and_then(|device| device.data().drag_offer())
        else {
            return;
        };
        if !offer.with_mime_types(|mimes| mimes.iter().any(|mime| mime == URI_LIST)) {
            offer.accept_mime_type(offer.serial, None);
            return;
        }

        // copy only, so a drop on no drop site costs the other app nothing
        offer.set_actions(DndAction::Copy, DndAction::Copy);
        offer.accept_mime_type(offer.serial, Some(URI_LIST.to_string()));
        let Ok(pipe) = offer.receive(URI_LIST.to_string()) else {
            return;
        };
        self.selections.drags += 1;
        let number = self.selections.drags;
        let at = physical_at((x, y), self.scale);
        self.selections.drag = Some(DragIn {
            offer,
            number,
            at,
            paths: None,
            dropped: false,
        });
        self.push(Event::PointerMoved { at });
        self.read_pipe(pipe, move |window, bytes| {
            let list = String::from_utf8_lossy(bytes.as_deref().unwrap_or_default());
            window.drag_read(number, uri_paths(&list));
        });
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        if self.selections.drag.take_if(|drag| !drag.dropped).is_some() {
            self.push(Event::DragLeft);
            self.push(Event::PointerLeft);
        }
    }

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, x: f64, y: f64) {
        let at = physical_at((x, y), self.scale);
        if let Some(drag) = self.selections.drag.as_mut().filter(|drag| !drag.dropped) {
            drag.at = at;
            self.push(Event::PointerMoved { at });
        }
    }

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        let Some(ours) =
            (self.selections.data_device.as_ref()).filter(|ours| ours.inner() == device)
        else {
            return;
        };
        let offer = ours.data().selection_offer();
        let mimes = (offer.as_ref())
            .map_or_else(Vec::new, |offer| offer.with_mime_types(<[String]>::to_vec));
        let mime = self.selections.offered(CLIPBOARD, &mimes);
        if let (Some(mime), Some(offer)) = (mime, offer)
            && let Ok(pipe) = offer.receive(mime.to_string())
        {
            self.read_selection(CLIPBOARD, pipe);
        }
        self.request_frame();
    }

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        let Some(drag) = self.selections.drag.as_mut() else {
            return;
        };
        drag.dropped = true;
        if drag.paths.is_some() {
            self.finish_drop();
        }
    }
}

impl DataOfferHandler for Window {
    fn source_actions(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }

    fn selected_action(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &mut DragOffer,
        _: DndAction,
    ) {
    }
}

impl DataSourceHandler for Window {
    fn accept_mime(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        _: Option<String>,
    ) {
    }

    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataSource,
        mime: String,
        pipe: WritePipe,
    ) {
        self.selections.send(CLIPBOARD, &mime, pipe);
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        let current = &mut self.selections.clipboard_source;
        if current.as_ref().is_some_and(|ours| ours.inner() == source) {
            *current = None;
            self.selections.offers[CLIPBOARD] = None;
        }
    }

    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}

    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}

impl PrimarySelectionDeviceHandler for Window {
    fn selection(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        device: &ZwpPrimarySelectionDeviceV1,
    ) {
        let Some(ours) =
            (self.selections.primary_device.as_ref()).filter(|ours| ours.inner() == device)
        else {
            return;
        };
        let offer = ours.data().selection_offer();
        let mimes = (offer.as_ref())
            .map_or_else(Vec::new, |offer| offer.with_mime_types(<[String]>::to_vec));
        let mime = self.selections.offered(PRIMARY, &mimes);
        if let (Some(mime), Some(offer)) = (mime, offer)
            && let Ok(pipe) = offer.receive(mime.to_string())
        {
            self.read_selection(PRIMARY, pipe);
        }
        self.request_frame();
    }
}

impl PrimarySelectionSourceHandler for Window {
    fn send_request(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &ZwpPrimarySelectionSourceV1,
        mime: String,
        pipe: WritePipe,
    ) {
        self.selections.send(PRIMARY, &mime, pipe);
    }

    fn cancelled(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        source: &ZwpPrimarySelectionSourceV1,
    ) {
        let current = &mut self.selections.primary_source;
        if current.as_ref().is_some_and(|ours| ours.inner() == source) {
            *current = None;
            self.selections.offers[PRIMARY] = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn offer(mimes: &[&str]) -> Vec<String> {
        mimes.iter().map(|mime| mime.to_string()).collect()
    }

    #[test]
    fn una_reads_utf8_text_first_and_never_its_own_offer() {
        let own = "application/x-una-7";
        let all = offer(&["text/plain", "UTF8_STRING", "text/plain;charset=utf-8"]);
        assert_eq!(pick(&all, own), Some("text/plain;charset=utf-8"));
        let legacy = offer(&["text/plain", "UTF8_STRING"]);
        assert_eq!(pick(&legacy, own), Some("UTF8_STRING"));
        assert_eq!(pick(&offer(&["image/png"]), own), None);
        assert_eq!(pick(&offer(&["text/plain", own]), own), None);
    }

    #[test]
    fn a_uri_list_gives_the_local_files_decoded_and_skips_comments_and_other_hosts() {
        let list = "# from a file manager\r\nfile:///home/a/notes.txt\r\nfile://localhost/tmp/two%20words\r\nfile://elsewhere/etc/passwd\r\nhttps://example.com/x\r\nfile:///odd%zzname%2\r\n";
        let paths: Vec<PathBuf> = ["/home/a/notes.txt", "/tmp/two words", "/odd%zzname%2"]
            .iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(uri_paths(list), paths);
    }

    #[test]
    fn percent_decoding_keeps_bytes_that_are_not_utf8() {
        let path = &uri_paths("file:///a%FFb")[0];
        assert_eq!(path.as_os_str().as_encoded_bytes(), b"/a\xFFb");
    }
}
