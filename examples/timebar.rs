//! A box the app draws inside in pixels: a time bar over two minutes, with
//! a tick every ten seconds and a playhead that follows the pointer by the
//! pixel.

use una::{Length, Point, Rect, Shape, Spec};

const SECONDS: f64 = 120.0;
const TICK_SECONDS: f64 = 10.0;

fn main() {
    let app = una::App::new("una-timebar").unwrap();
    app.run(|ui| {
        let palette = ui.palette();
        let [dark, light, muted, accent] = [
            palette.dark_background,
            palette.lighter_background,
            palette.muted,
            palette.accent,
        ];
        let bar = ui.id("time bar");
        ui.group(
            Spec {
                pad: [20, 20, 20, 20],
                width: Length::Fill(1),
                ..Spec::default()
            },
            |ui| {
                let signal = ui.leaf(Spec {
                    id: bar,
                    width: Length::Fill(1),
                    height: Length::Cells(3),
                    click: true,
                    ..Spec::default()
                });
                let pointer = signal.at.map(|(x, _)| x.floor() as i32);
                let time = match pointer {
                    Some(x) if signal.rect.width > 0 => {
                        let seconds = SECONDS * x as f64 / signal.rect.width as f64;
                        format!("{:.0}:{:05.2}", (seconds / 60.0).floor(), seconds % 60.0)
                    }
                    _ => "Point at the bar".to_string(),
                };
                ui.label(&time);
                ui.draw(bar, move |scene, rect| {
                    scene.shapes.push(Shape::Gradient {
                        rect,
                        corners: [light, light, dark, dark],
                    });
                    let ticks = (SECONDS / TICK_SECONDS) as i32;
                    for tick in 1..ticks {
                        let x = rect.x + rect.width * tick / ticks;
                        scene.shapes.push(Shape::Line {
                            from: Point {
                                x,
                                y: rect.bottom() - rect.height / 3,
                            },
                            to: Point {
                                x,
                                y: rect.bottom() - 1,
                            },
                            width: 1,
                            color: muted,
                        });
                    }
                    if let Some(x) = pointer {
                        scene.shapes.push(Shape::Rect {
                            rect: Rect {
                                width: x,
                                height: 2,
                                ..rect
                            },
                            color: accent,
                        });
                        let x = rect.x + x;
                        scene.shapes.push(Shape::Line {
                            from: Point { x, y: rect.y },
                            to: Point {
                                x,
                                y: rect.bottom() - 1,
                            },
                            width: 1,
                            color: accent,
                        });
                    }
                });
            },
        );
    });
}
