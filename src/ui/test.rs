use super::{FrameInput, Metrics, Requests, Signal, TEXT_TYPES, Ui};
use crate::grid::{Rect, Size};
use crate::input::{Button, Chord, Event, Key, KeyEvent, Mods, ScrollSource};
use crate::scene::Scene;

pub fn metrics() -> Metrics {
    Metrics {
        cell: Size {
            width: 10,
            height: 20,
        },
        large_cell: Size {
            width: 12,
            height: 25,
        },
    }
}

/// One frame's drawing, requests and boxes.
pub struct Frame {
    pub scene: Scene,
    pub requests: Requests,

    /// The shown text and rectangle of each box drawn.
    boxes: Vec<(String, Rect)>,

    /// The shown text and signal of each box of the build that got the
    /// frame's events.
    signals: Vec<(String, Signal)>,
}

impl Frame {
    /// The rectangle of the first box whose text is `text`. Panics if none has it.
    pub fn rect_of(&self, text: &str) -> Rect {
        (self.boxes.iter())
            .find(|(shown, _)| shown == text)
            .unwrap_or_else(|| panic!("no box has the text {text:?}"))
            .1
    }

    /// The rectangle of every box whose text is `text`, in the order they were built.
    pub fn rects_of(&self, text: &str) -> Vec<Rect> {
        (self.boxes.iter())
            .filter(|(shown, _)| shown == text)
            .map(|(_, rect)| *rect)
            .collect()
    }

    /// Whether a box drawn has the text `text`.
    pub fn shows(&self, text: &str) -> bool {
        self.boxes.iter().any(|(shown, _)| shown == text)
    }

    /// The signal of the first box whose text is `text`, from the build
    /// that got the frame's events. Panics if none has it.
    pub fn signal_of(&self, text: &str) -> Signal {
        (self.signals.iter())
            .find(|(shown, _)| shown == text)
            .unwrap_or_else(|| panic!("no box has the text {text:?}"))
            .1
    }
}

/// Builds one frame at time zero, with a cell of 10 by 20 pixels and a large
/// cell of 12 by 25.
pub fn frame(window: Size, build: impl FnOnce(&mut Ui)) -> Frame {
    let mut build = Some(build);
    let mut frames = frames(window, vec![(0, Vec::new())], |ui| {
        if let Some(build) = build.take() {
            build(ui);
        }
    });
    frames.pop().unwrap()
}

/// Builds a frame for each time and its events, in order, on one `Ui`.
pub fn frames(
    window: Size,
    steps: Vec<(u64, Vec<Event>)>,
    build: impl FnMut(&mut Ui),
) -> Vec<Frame> {
    frames_with_selections(window, [None, None], steps, build)
}

/// `frames`, with the clipboard and the primary selection holding
/// `selections` at first. An offer a frame puts on either is there in
/// the next frame, as the window keeps it.
pub fn frames_with_selections(
    window: Size,
    selections: [Option<&str>; 2],
    steps: Vec<(u64, Vec<Event>)>,
    build: impl FnMut(&mut Ui),
) -> Vec<Frame> {
    let steps = (steps.into_iter())
        .map(|(now_ms, events)| (window, now_ms, events))
        .collect();
    frames_sized(selections, steps, build)
}

/// `frames_with_selections`, with the window's size given for each frame.
pub fn frames_sized(
    selections: [Option<&str>; 2],
    steps: Vec<(Size, u64, Vec<Event>)>,
    mut build: impl FnMut(&mut Ui),
) -> Vec<Frame> {
    let mut ui = Ui::new();
    let mut frames = Vec::new();
    let [mut clipboard, mut primary] = selections.map(|text| text.map(str::to_string));
    let types = |text: &Option<String>| match text {
        Some(_) => TEXT_TYPES.map(str::to_string).to_vec(),
        None => Vec::new(),
    };
    let [mut clipboard_types, mut primary_types] = [types(&clipboard), types(&primary)];
    for (window, now_ms, events) in steps {
        let input = FrameInput {
            window,
            scale: 120,
            metrics: metrics(),
            now_ms,
            refresh_millihertz: None,
            events,
            clipboard: clipboard.clone(),
            clipboard_types: clipboard_types.clone(),
            primary: primary.clone(),
            primary_types: primary_types.clone(),
        };
        let mut signals = None;
        let scene = ui.frame(input, |ui| {
            build(ui);
            if signals.is_none() {
                let boxes = ui.boxes.iter();
                signals = Some(
                    boxes
                        .map(|node| (node.text.clone(), ui.signal(node.id)))
                        .collect(),
                );
            }
        });
        let boxes = (ui.last.boxes.iter())
            .map(|node| (node.text.clone(), node.rect))
            .collect();
        let requests = ui.take_requests();
        if let Some(offer) = &requests.offer_clipboard {
            clipboard = requests.clipboard.clone();
            clipboard_types = offer.types.clone();
        }
        if let Some(offer) = &requests.offer_primary {
            primary = requests.primary.clone();
            primary_types = offer.types.clone();
        }
        frames.push(Frame {
            scene,
            requests,
            boxes,
            signals: signals.unwrap(),
        });
    }
    frames
}

pub fn move_to(at: (f64, f64)) -> Event {
    Event::PointerMoved { at }
}

pub fn press(at: (f64, f64), time_ms: u32) -> Event {
    Event::PointerButton {
        button: Button::Left,
        pressed: true,
        at,
        time_ms,
    }
}

pub fn release(at: (f64, f64), time_ms: u32) -> Event {
    Event::PointerButton {
        button: Button::Left,
        pressed: false,
        at,
        time_ms,
    }
}

/// A left press and release at `at`.
pub fn click(at: (f64, f64), time_ms: u32) -> Vec<Event> {
    vec![press(at, time_ms), release(at, time_ms)]
}

/// A wheel's travel of `rows` notches down at `at`.
pub fn wheel(at: (f64, f64), rows: f64) -> Event {
    Event::Scroll {
        at,
        rows,
        columns: 0.0,
        source: ScrollSource::Wheel,
        steps: (0, (rows * 120.0) as i32),
        distance: (0.0, rows * 15.0),
        stop: (false, false),
        inverted: false,
    }
}

/// A press of `key` with no modifier and no text.
pub fn key(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        code: 0,
        text: None,
        mods: Mods::default(),
        pressed: true,
        repeat: false,
    }
}

/// A press of the chord written as `text`, such as "ctrl+o".
pub fn chord(text: &str) -> Event {
    let chord = Chord::parse(text).unwrap();
    Event::Key(KeyEvent {
        mods: chord.mods,
        ..key(chord.key)
    })
}
