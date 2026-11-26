use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::shell::WaylandSurface;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_manager_v3::ZwpTextInputManagerV3;
use wayland_protocols::wp::text_input::zv3::client::zwp_text_input_v3::{self, ZwpTextInputV3};

use super::{Silent, Window, logical};
use crate::grid::Rect;
use crate::input::Event;

/// The seat's input method, through `zwp_text_input_v3`.
pub(super) struct TextInput {
    manager: Option<ZwpTextInputManagerV3>,
    input: Option<ZwpTextInputV3>,

    /// The window has the input method's focus.
    entered: bool,

    /// The caret's rectangle in logical units, while una wants an input method.
    wanted: Option<Rect>,

    /// The caret's rectangle last sent, while text input is enabled.
    sent: Option<Rect>,

    /// The text being composed, as una last reported it.
    composing: String,

    /// What the events since the last `done` gave.
    preedit: Option<String>,
    commit: Option<String>,
}

impl TextInput {
    pub fn bind(globals: &GlobalList, queue: &QueueHandle<Window>) -> TextInput {
        TextInput {
            manager: globals.bind(queue, 1..=1, Silent).ok(),
            input: None,
            entered: false,
            wanted: None,
            sent: None,
            composing: String::new(),
            preedit: None,
            commit: None,
        }
    }

    pub fn add_seat(&mut self, queue: &QueueHandle<Window>, seat: &WlSeat) {
        if self.input.is_none() {
            self.input = (self.manager.as_ref())
                .map(|manager| manager.get_text_input(seat, queue, TextInputData));
        }
    }
}

impl Window {
    /// Asks for an input method with the caret at `caret`, in pixels, or
    /// for none.
    pub(crate) fn set_text_input(&mut self, caret: Option<Rect>) {
        self.text_input.wanted = caret.map(|caret| logical(caret, self.scale));
        self.sync_text_input();
    }

    /// Enables, moves or disables text input to match what una wants.
    fn sync_text_input(&mut self) {
        let text_input = &mut self.text_input;
        let Some(input) = &text_input.input else {
            return;
        };
        let wanted = text_input.wanted.filter(|_| text_input.entered);
        if wanted == text_input.sent {
            return;
        }
        match wanted {
            Some(caret) => {
                if text_input.sent.is_none() {
                    input.enable();
                }
                input.set_cursor_rectangle(caret.x, caret.y, caret.width, caret.height);
            }
            None => input.disable(),
        }
        input.commit();
        text_input.sent = wanted;
        if wanted.is_none() {
            self.end_composing();
        }
    }

    /// Reports that composing ended, if una reported any composing.
    fn end_composing(&mut self) {
        if !self.text_input.composing.is_empty() {
            self.text_input.composing.clear();
            self.push(Event::Composing(String::new()));
        }
    }
}

/// The user data of the seat's `zwp_text_input_v3`.
struct TextInputData;

impl Dispatch2<ZwpTextInputV3, Window> for TextInputData {
    fn event(
        &self,
        window: &mut Window,
        _: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        use zwp_text_input_v3::Event as TextEvent;
        match event {
            TextEvent::Enter { surface } => {
                if &surface == window.window.wl_surface() {
                    window.text_input.entered = true;
                    window.text_input.sent = None;
                    window.sync_text_input();
                }
            }
            TextEvent::Leave { .. } => {
                window.text_input.entered = false;
                window.text_input.sent = None;
                window.end_composing();
            }
            TextEvent::PreeditString { text, .. } => window.text_input.preedit = text,
            TextEvent::CommitString { text } => window.text_input.commit = text,
            TextEvent::Done { .. } => {
                // the protocol replaces the preedit at each done, so
                // a done with no preedit_string before it ends composing
                let preedit = window.text_input.preedit.take().unwrap_or_default();
                if let Some(text) = window
                    .text_input
                    .commit
                    .take()
                    .filter(|text| !text.is_empty())
                {
                    window.push(Event::Text(text));
                }
                if preedit != window.text_input.composing {
                    window.text_input.composing.clone_from(&preedit);
                    window.push(Event::Composing(preedit));
                }
            }
            _ => {}
        }
    }
}
