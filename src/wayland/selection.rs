use std::io::{ErrorKind, Read, Write};

use calloop::PostAction;
use smithay_client_toolkit::data_device_manager::data_device::{DataDevice, DataDeviceHandler};
use smithay_client_toolkit::data_device_manager::data_offer::{DataOfferHandler, DragOffer};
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
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_data_device::WlDataDevice;
use wayland_client::protocol::wl_data_device_manager::DndAction;
use wayland_client::protocol::wl_data_source::WlDataSource;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_device_v1::ZwpPrimarySelectionDeviceV1;
use wayland_protocols::wp::primary_selection::zv1::client::zwp_primary_selection_source_v1::ZwpPrimarySelectionSourceV1;

use super::Window;

/// The text types una offers, and reads in this order of preference.
const TEXT_MIMES: [&str; 3] = ["text/plain;charset=utf-8", "UTF8_STRING", "text/plain"];

const CLIPBOARD: usize = 0;
const PRIMARY: usize = 1;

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

    /// The reads begun and texts set, clipboard first, so that a read
    /// which ends after a newer read or set began is dropped.
    reads: [u64; 2],

    /// The serial of the latest keyboard enter, key press or button press.
    pub serial: Option<u32>,

    /// A type only una's own sources offer, with the process id in it,
    /// so una knows its own selection when the compositor offers it back.
    own_mime: String,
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
            reads: [0; 2],
            serial: None,
            own_mime: format!("application/x-una-{}", std::process::id()),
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

    pub fn clipboard(&self) -> Option<String> {
        self.texts[CLIPBOARD].clone()
    }

    pub fn primary(&self) -> Option<String> {
        self.texts[PRIMARY].clone()
    }

    fn mimes(&self) -> impl Iterator<Item = &str> {
        TEXT_MIMES.into_iter().chain([self.own_mime.as_str()])
    }

    pub fn set_clipboard(&mut self, queue: &QueueHandle<Window>, text: String) {
        self.texts[CLIPBOARD] = Some(text);
        self.reads[CLIPBOARD] += 1;
        let (Some(data), Some(device), Some(serial)) = (&self.data, &self.data_device, self.serial)
        else {
            return;
        };
        let source = data.create_copy_paste_source(queue, self.mimes());
        source.set_selection(device, serial);
        self.clipboard_source = Some(source);
    }

    pub fn set_primary(&mut self, queue: &QueueHandle<Window>, text: String) {
        self.texts[PRIMARY] = Some(text);
        self.reads[PRIMARY] += 1;
        let (Some(primary), Some(device), Some(serial)) =
            (&self.primary, &self.primary_device, self.serial)
        else {
            return;
        };
        let source = primary.create_selection_source(queue, self.mimes());
        source.set_selection(device, serial);
        self.primary_source = Some(source);
    }
}

/// The text type to read from an offer of `mimes`, or `None` when it has
/// no text or is una's own, which offers `own_mime`.
fn pick(mimes: &[String], own_mime: &str) -> Option<&'static str> {
    if mimes.iter().any(|mime| mime == own_mime) {
        return None;
    }
    (TEXT_MIMES.into_iter()).find(|&mime| mimes.iter().any(|offered| offered == mime))
}

impl Window {
    /// Reads the text another app offers on selection `which` as it
    /// arrives through `pipe`, and keeps it.
    fn read_selection(&mut self, which: usize, pipe: ReadPipe) {
        self.selections.reads[which] += 1;
        let read = self.selections.reads[which];
        if rustix::io::ioctl_fionbio(&pipe, true).is_err() {
            return;
        }
        let mut bytes = Vec::new();
        let mut chunk = [0; 4096];
        let _ = self
            .loop_handle
            .insert_source(pipe, move |(), file, window| {
                loop {
                    match (&**file).read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => bytes.extend_from_slice(&chunk[..n]),
                        Err(error) if error.kind() == ErrorKind::WouldBlock => {
                            return PostAction::Continue;
                        }
                        Err(error) if error.kind() == ErrorKind::Interrupted => {}
                        Err(_) => return PostAction::Remove,
                    }
                }
                if window.selections.reads[which] == read {
                    let text = String::from_utf8_lossy(&bytes).into_owned();
                    window.selections.texts[which] = Some(text);
                    window.request_frame();
                }
                PostAction::Remove
            });
    }

    /// Writes selection `which`'s text to the app that asked for it, as
    /// fast as it reads.
    fn write_selection(&mut self, which: usize, mime: &str, pipe: WritePipe) {
        let Some(text) = self.selections.texts[which].clone() else {
            return;
        };
        if !self.selections.mimes().any(|offered| offered == mime)
            || rustix::io::ioctl_fionbio(&pipe, true).is_err()
        {
            return;
        }
        let bytes = text.into_bytes();
        let mut written = 0;
        let _ = self.loop_handle.insert_source(pipe, move |(), file, _| {
            while written < bytes.len() {
                match (&**file).write(&bytes[written..]) {
                    Ok(n) => written += n,
                    Err(error) if error.kind() == ErrorKind::WouldBlock => {
                        return PostAction::Continue;
                    }
                    Err(error) if error.kind() == ErrorKind::Interrupted => {}
                    Err(_) => break,
                }
            }
            PostAction::Remove
        });
    }
}

impl DataDeviceHandler for Window {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlDataDevice,
        _: f64,
        _: f64,
        _: &WlSurface,
    ) {
    }

    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}

    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice, _: f64, _: f64) {}

    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        let Some(offer) = (self.selections.data_device.as_ref())
            .filter(|ours| ours.inner() == device)
            .and_then(|ours| ours.data().selection_offer())
        else {
            return;
        };
        let own_mime = &self.selections.own_mime;
        let Some(mime) = offer.with_mime_types(|mimes| pick(mimes, own_mime)) else {
            return;
        };
        if let Ok(pipe) = offer.receive(mime.to_string()) {
            self.read_selection(CLIPBOARD, pipe);
        }
    }

    fn drop_performed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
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
        self.write_selection(CLIPBOARD, &mime, pipe);
    }

    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, source: &WlDataSource) {
        let current = &mut self.selections.clipboard_source;
        if current.as_ref().is_some_and(|ours| ours.inner() == source) {
            *current = None;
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
        let Some(offer) = (self.selections.primary_device.as_ref())
            .filter(|ours| ours.inner() == device)
            .and_then(|ours| ours.data().selection_offer())
        else {
            return;
        };
        let own_mime = &self.selections.own_mime;
        let Some(mime) = offer.with_mime_types(|mimes| pick(mimes, own_mime)) else {
            return;
        };
        if let Ok(pipe) = offer.receive(mime.to_string()) {
            self.read_selection(PRIMARY, pipe);
        }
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
        self.write_selection(PRIMARY, &mime, pipe);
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
}
