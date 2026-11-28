//! A box the app draws inside in pixels: a time bar over two minutes, with
//! a tick every ten seconds, a playhead that follows the pointer by the
//! pixel, and a tooltip naming the ten seconds under the pointer.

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
                let ticks = (SECONDS / TICK_SECONDS) as i32;
                for tick in 0..ticks {
                    let x = signal.rect.width * tick / ticks;
                    let part = Rect {
                        x,
                        y: 0,
                        width: signal.rect.width * (tick + 1) / ticks - x,
                        height: signal.rect.height,
                    };
                    let from = tick * TICK_SECONDS as i32;
                    let to = from + TICK_SECONDS as i32;
                    let text = format!(
                        "{}:{:02} to {}:{:02}",
                        from / 60,
                        from % 60,
                        to / 60,
                        to % 60
                    );
                    ui.tooltip_part(signal, part, tick, &text);
                }
                ui.draw(bar, move |scene, rect| {
                    scene.shapes.push(Shape::Gradient {
                        rect,
                        corners: [light, light, dark, dark],
                    });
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
