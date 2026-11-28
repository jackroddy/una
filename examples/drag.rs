use std::path::PathBuf;

use una::{Cursor, Flow, Layer, Length, Look, Point, Spec};

const WIDTH: u16 = 32;

/// The index of a dragged row in the list.
struct Row(usize);

fn main() {
    let app = una::App::new("drag").unwrap();
    let mut items: Vec<String> = ["milk", "eggs", "flour", "butter", "sugar", "lemons"]
        .iter()
        .map(|item| item.to_string())
        .collect();
    let mut files: Vec<PathBuf> = Vec::new();
    app.run(|ui| {
        let palette = ui.palette().clone();
        ui.column(|ui| {
            ui.label("Drag a row to move it");
            let mut ghost = None;
            let mut moved = None;
            for (index, item) in items.iter().enumerate() {
                let target = ui.dragging::<Row>().is_some_and(|row| row.0 != index);
                let plain = Look {
                    fill: Some(palette.lighter_background),
                    ..Look::default()
                };
                let hovered = if target {
                    Look {
                        border: Some(palette.accent),
                        ..plain
                    }
                } else {
                    Look {
                        fill: Some(palette.raised_background),
                        ..plain
                    }
                };
                let row = ui.leaf(Spec {
                    id: ui.id(item),
                    text: item,
                    width: Length::Cells(WIDTH),
                    height: Length::Cells(1),
                    pad: [8, 0, 8, 0],
                    click: true,
                    cursor: Some(Cursor::Grab),
                    look: plain,
                    hovered: Some(hovered),
                    ..Spec::default()
                });
                ui.drag(row, Row(index));
                if let Some(Row(from)) = ui.dropped::<Row>(row) {
                    moved = Some((from, index));
                }
                if row.held
                    && let Some(at) = row.at
                {
                    let corner = Point {
                        x: row.rect.x + at.0 as i32 + 12,
                        y: row.rect.y + at.1 as i32,
                    };
                    ghost = Some((item.clone(), corner));
                }
            }
            if let (Some((text, at)), Some(_)) = (ghost, ui.dragging::<Row>()) {
                ui.layer(Layer::Tooltip, |ui| {
                    ui.leaf(Spec {
                        text: &text,
                        width: Length::Cells(WIDTH),
                        height: Length::Cells(1),
                        pad: [8, 0, 8, 0],
                        float: Some(at),
                        look: Look {
                            fill: Some(palette.background),
                            border: Some(palette.accent),
                            text: None,
                        },
                        ..Spec::default()
                    });
                });
            }
            if let Some((from, to)) = moved {
                let item = items.remove(from);
                items.insert(to, item);
            }
            ui.space(Length::Cells(1));
            ui.label("Drop files here from a file manager");
            let border = Look {
                border: Some(palette.border),
                ..Look::default()
            };
            let spec = Spec {
                id: ui.id("files"),
                flow: Flow::Column,
                width: Length::Cells(WIDTH * 2),
                height: Length::Children,
                pad: [8, 4, 8, 4],
                look: border,
                hovered: ui.dragging::<Vec<PathBuf>>().map(|_| Look {
                    border: Some(palette.accent),
                    ..border
                }),
                ..Spec::default()
            };
            let site = ui.group(spec, |ui| {
                if files.is_empty() {
                    ui.label("no files yet");
                }
                for file in &files {
                    ui.label(&file.display().to_string());
                }
            });
            if let Some(dropped) = ui.dropped::<Vec<PathBuf>>(site) {
                files = dropped;
            }
        });
    });
}
