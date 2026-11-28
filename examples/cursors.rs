//! Every pointer shape over a pane the app draws itself, with the shape's
//! name beside the pane. A click on the pane or Down shows the next
//! shape, Up the one before, and h hides the pointer over the pane or
//! shows it again.

use una::{Buffer, Cursor, Event, Flow, Format, Key, KeyEvent, Length, Spec, Surface};

const NAMES: [&str; 34] = [
    "default",
    "context-menu",
    "help",
    "pointer",
    "progress",
    "wait",
    "cell",
    "crosshair",
    "text",
    "vertical-text",
    "alias",
    "copy",
    "move",
    "no-drop",
    "not-allowed",
    "grab",
    "grabbing",
    "e-resize",
    "n-resize",
    "ne-resize",
    "nw-resize",
    "s-resize",
    "se-resize",
    "sw-resize",
    "w-resize",
    "ew-resize",
    "ns-resize",
    "nesw-resize",
    "nwse-resize",
    "col-resize",
    "row-resize",
    "all-scroll",
    "zoom-in",
    "zoom-out",
];

fn main() {
    let app = una::App::new("una-cursors").unwrap();
    let mut pane = Surface::new();
    let mut shown = 0;
    let mut hidden = false;
    app.run(|ui| {
        let (mut step, mut toggled) = (0, false);
        for event in ui.events() {
            if let Event::Key(KeyEvent {
                key, pressed: true, ..
            }) = event
            {
                match key {
                    Key::Down => step += 1,
                    Key::Up => step -= 1,
                    Key::Char('h') => toggled = !toggled,
                    _ => {}
                }
            }
        }
        let spec = Spec {
            flow: Flow::Row,
            width: Length::Fill(1),
            height: Length::Fill(1),
            pad: [8; 4],
            ..Spec::default()
        };
        ui.group(spec, |ui| {
            let label = Spec {
                width: Length::Cells(24),
                ..Spec::default()
            };
            ui.group(label, |ui| {
                if hidden {
                    ui.label(&format!("{} (hidden)", NAMES[shown]));
                } else {
                    ui.label(NAMES[shown]);
                }
            });
            let signal = ui.surface(&mut pane);
            if signal.signal.clicked {
                step += 1;
            }
            if signal.resized && signal.size.0 > 0 && signal.size.1 > 0 {
                pane.present(grey(signal.size.0, signal.size.1));
            }
        });

        let count = NAMES.len() as i32;
        let next = (shown as i32 + step).rem_euclid(count) as usize;
        if step != 0 || toggled {
            shown = next;
            hidden ^= toggled;
            let cursor = Cursor::from_name(NAMES[shown]).unwrap();
            pane.set_cursor((!hidden).then_some(cursor));
        }
    });
}

fn grey(width: u32, height: u32) -> Buffer {
    let mut buffer = Buffer::new(width, height, Format::Rgba);
    for pixel in buffer.pixels().as_chunks_mut::<4>().0 {
        *pixel = [96, 96, 96, 255];
    }
    buffer
}
