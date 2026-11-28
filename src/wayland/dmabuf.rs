use smithay_client_toolkit::dmabuf::{DmabufFeedback, DmabufHandler, DmabufState};
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_buffer_params_v1::ZwpLinuxBufferParamsV1;
use wayland_protocols::wp::linux_dmabuf::zv1::client::zwp_linux_dmabuf_feedback_v1::ZwpLinuxDmabufFeedbackV1;

use super::Window;
use crate::surface;

/// Buffers on the GPU, through `zwp_linux_dmabuf_v1` when the compositor
/// offers it.
pub(super) struct Dmabufs {
    pub state: DmabufState,

    /// The formats and modifiers the compositor accepts, as DRM format
    /// codes and modifiers.
    pub formats: Vec<(u32, u64)>,
    _feedback: Option<ZwpLinuxDmabufFeedbackV1>,
}

impl Dmabufs {
    pub fn bind(globals: &GlobalList, queue: &QueueHandle<Window>) -> Dmabufs {
        let state = DmabufState::new(globals, queue);
        let feedback = state.get_default_feedback(queue).ok();
        Dmabufs {
            state,
            formats: Vec::new(),
            _feedback: feedback,
        }
    }

    pub fn offered(&self) -> bool {
        self.state.version().is_some()
    }

    /// Takes the formats from the modifier events, which a compositor
    /// sends below version 4 in place of feedback.
    pub fn take_modifiers(&mut self) {
        if self.state.version().is_some_and(|version| version < 4) {
            let mut formats: Vec<(u32, u64)> = (self.state.modifiers().iter())
                .map(|format| (format.format, format.modifier))
                .collect();
            formats.sort_unstable();
            formats.dedup();
            self.set_formats(formats);
        }
    }

    fn set_formats(&mut self, formats: Vec<(u32, u64)>) {
        surface::set_dmabuf_formats(formats.clone());
        self.formats = formats;
    }
}

/// The formats and modifiers that `feedback`'s tranches name, sorted and
/// each once.
fn feedback_formats(feedback: &DmabufFeedback) -> Vec<(u32, u64)> {
    let table = feedback.format_table();
    let mut formats: Vec<(u32, u64)> = (feedback.tranches().iter())
        .flat_map(|tranche| tranche.formats.iter())
        .filter_map(|&index| table.get(index as usize))
        .map(|format| (format.format, format.modifier))
        .collect();
    formats.sort_unstable();
    formats.dedup();
    formats
}

impl DmabufHandler for Window {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabufs.state
    }

    fn dmabuf_feedback(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Window>,
        _: &ZwpLinuxDmabufFeedbackV1,
        feedback: DmabufFeedback,
    ) {
        self.dmabufs.set_formats(feedback_formats(&feedback));
    }

    fn created(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Window>,
        _: &ZwpLinuxBufferParamsV1,
        buffer: WlBuffer,
    ) {
        // una makes each buffer with create_immed, which is
        // answered by no created event
        buffer.destroy();
    }

    fn failed(&mut self, _: &Connection, _: &QueueHandle<Window>, _: &ZwpLinuxBufferParamsV1) {
        eprintln!("una: the compositor could not import a dmabuf");
    }

    fn released(&mut self, _: &Connection, _: &QueueHandle<Window>, wl_buffer: &WlBuffer) {
        self.release(wl_buffer);
    }
}
