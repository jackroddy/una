use una::{Length, Look, Spec};

fn main() {
    let app = una::App::new("hello").unwrap();
    let mut count = 0;
    app.run(|ui| {
        let palette = ui.palette();
        let (accent, background, foreground) =
            (palette.accent, palette.background, palette.foreground);
        let label = format!("clicked {count} times");
        let column = Spec {
            pad: [20, 20, 20, 20],
            ..Spec::default()
        };
        ui.group(column, |ui| {
            ui.leaf(Spec {
                text: &label,
                width: Length::Text,
                height: Length::Text,
                ..Spec::default()
            });
            let button = Spec {
                id: ui.id("Click"),
                text: "Click",
                width: Length::Text,
                height: Length::Text,
                pad: [12, 6, 12, 6],
                click: true,
                look: Look {
                    border: Some(accent),
                    ..Look::default()
                },
                hovered: Some(Look {
                    fill: Some(accent),
                    ..Look::default()
                }),
                pressed: Some(Look {
                    fill: Some(una::mix(accent, background, 0.5)),
                    border: Some(foreground),
                    ..Look::default()
                }),
                ..Spec::default()
            };
            if ui.leaf(button).clicked {
                count += 1;
            }
        });
    });
}
