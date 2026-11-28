use smithay_client_toolkit::dispatch2::Dispatch2;
use smithay_client_toolkit::shell::WaylandSurface;
use wayland_client::globals::GlobalList;
use wayland_client::protocol::wl_pointer::WlPointer;
use wayland_client::{Connection, QueueHandle};
use wayland_protocols::wp::pointer_gestures::zv1::client::zwp_pointer_gesture_pinch_v1::{
    self, ZwpPointerGesturePinchV1,
};
use wayland_protocols::wp::pointer_gestures::zv1::client::zwp_pointer_gestures_v1::ZwpPointerGesturesV1;

use super::{Silent, Window};
use crate::input::Event;

/// The pointer's touchpad pinches, through `zwp_pointer_gestures_v1`.
pub(super) struct Pinches {
    manager: Option<ZwpPointerGesturesV1>,
    gesture: Option<ZwpPointerGesturePinchV1>,

    /// The scale of the pinch under way on the window, as last reported.
    scale: Option<f64>,
}

impl Pinches {
    pub fn bind(globals: &GlobalList, queue: &QueueHandle<Window>) -> Pinches {
        Pinches {
            manager: globals.bind(queue, 1..=1, Silent).ok(),
            gesture: None,
            scale: None,
        }
    }

    pub fn add_pointer(&mut self, queue: &QueueHandle<Window>, pointer: &WlPointer) {
        if self.gesture.is_none() {
            self.gesture = (self.manager.as_ref())
                .map(|manager| manager.get_pinch_gesture(pointer, queue, PinchData));
        }
    }

    pub fn remove_pointer(&mut self) {
        if let Some(gesture) = self.gesture.take() {
            gesture.destroy();
        }
        self.scale = None;
    }
}

/// The factor a pinch's scale changed by from `last` to `scale`, both
/// relative to where its fingers began.
fn change(last: f64, scale: f64) -> Option<f64> {
    (last > 0.0 && scale > 0.0 && scale != last).then(|| scale / last)
}

/// The user data of the pointer's `zwp_pointer_gesture_pinch_v1`.
struct PinchData;

impl Dispatch2<ZwpPointerGesturePinchV1, Window> for PinchData {
    fn event(
        &self,
        window: &mut Window,
        _: &ZwpPointerGesturePinchV1,
        event: zwp_pointer_gesture_pinch_v1::Event,
        _: &Connection,
        _: &QueueHandle<Window>,
    ) {
        use zwp_pointer_gesture_pinch_v1::Event as PinchEvent;
        match event {
            PinchEvent::Begin { surface, .. } => {
                let ours = &surface == window.window.wl_surface();
                window.pinches.scale = ours.then_some(1.0);
            }
            PinchEvent::Update { scale, .. } => {
                let Some(last) = window.pinches.scale else {
                    return;
                };
                if let Some(factor) = change(last, scale) {
                    window.pinches.scale = Some(scale);

                    // the pointer stays still while a compositor reports
                    // a gesture, so it is where the pinch centres
                    let at = window.held.at;
                    window.push(Event::Pinch { at, scale: factor });
                }
            }
            PinchEvent::End { .. } => window.pinches.scale = None,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pinch_reports_the_factor_from_its_last_scale_to_the_new_one() {
        assert_eq!(change(1.0, 1.5), Some(1.5));
        assert_eq!(change(1.5, 0.75), Some(0.5));
    }

    #[test]
    fn an_unchanged_or_degenerate_scale_reports_nothing() {
        assert_eq!(change(1.5, 1.5), None);
        assert_eq!(change(1.0, 0.0), None);
        assert_eq!(change(0.0, 1.0), None);
    }
}
