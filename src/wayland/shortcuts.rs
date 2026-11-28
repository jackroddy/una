use smithay_client_toolkit::shell::WaylandSurface;
use wayland_client::QueueHandle;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1;
use wayland_protocols::wp::keyboard_shortcuts_inhibit::zv1::client::zwp_keyboard_shortcuts_inhibitor_v1::ZwpKeyboardShortcutsInhibitorV1;

use super::{Silent, Window};

/// The window's hold on the compositor's key chords, through
/// `zwp_keyboard_shortcuts_inhibit_manager_v1`.
pub(super) struct Shortcuts {
    manager: Option<ZwpKeyboardShortcutsInhibitManagerV1>,

    /// The seat whose keyboard una reads.
    seat: Option<WlSeat>,

    /// The app asked for the compositor's chords to be held back.
    wanted: bool,
    inhibitor: Option<ZwpKeyboardShortcutsInhibitorV1>,
}

impl Shortcuts {
    pub fn bind(globals: &GlobalList, queue: &QueueHandle<Window>) -> Shortcuts {
        Shortcuts {
            manager: globals.bind(queue, 1..=1, Silent).ok(),
            seat: None,
            wanted: false,
            inhibitor: None,
        }
    }
}

impl Window {
    /// Asks the compositor to pass every key chord to the window while it
    /// has focus, or to take its own chords again.
    pub(crate) fn inhibit_shortcuts(&mut self, inhibit: bool) {
        self.shortcuts.wanted = inhibit;
        self.sync_shortcuts();
    }

    pub(super) fn add_shortcuts_seat(&mut self, seat: &WlSeat) {
        if self.shortcuts.seat.is_none() {
            self.shortcuts.seat = Some(seat.clone());
            self.sync_shortcuts();
        }
    }

    pub(super) fn remove_shortcuts_seat(&mut self) {
        self.shortcuts.seat = None;
        self.sync_shortcuts();
    }

    /// Creates or destroys the inhibitor to match what the app wants.
    fn sync_shortcuts(&mut self) {
        let shortcuts = &mut self.shortcuts;
        let seat = shortcuts.seat.as_ref().filter(|_| shortcuts.wanted);
        match (&shortcuts.manager, seat, &shortcuts.inhibitor) {
            (Some(manager), Some(seat), None) => {
                let surface = self.window.wl_surface();
                shortcuts.inhibitor =
                    Some(manager.inhibit_shortcuts(surface, seat, &self.queue, Silent));
            }
            (_, None, Some(inhibitor)) => {
                inhibitor.destroy();
                shortcuts.inhibitor = None;
            }
            _ => {}
        }
    }
}
