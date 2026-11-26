use una::{Length, Spec};

const SHOWN: usize = 20;

fn main() {
    let app = una::App::new("events").unwrap();
    let mut history: Vec<String> = Vec::new();
    app.run(|ui| {
        history.extend(ui.events().iter().map(|event| format!("{event:?}")));
        let excess = history.len().saturating_sub(SHOWN);
        history.drain(..excess);
        let column = Spec {
            pad: [20, 20, 20, 20],
            ..Spec::default()
        };
        ui.group(column, |ui| {
            ui.leaf(Spec {
                text: "Type, scroll, click or drag. The latest event is last.",
                width: Length::Text,
                height: Length::Text,
                ..Spec::default()
            });
            for line in &history {
                ui.leaf(Spec {
                    text: line,
                    width: Length::Text,
                    height: Length::Text,
                    ..Spec::default()
                });
            }
        });
    });
}
