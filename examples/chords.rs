use una::{Event, KeyEvent};

const SHOWN: usize = 20;

fn main() {
    let mut app = una::App::new("chords").unwrap();
    app.inhibit_shortcuts(true);
    let mut inhibit = true;
    let mut chords: Vec<String> = Vec::new();
    app.run(|ui| {
        for event in ui.events() {
            if let Event::Key(KeyEvent {
                key,
                mods,
                pressed: true,
                ..
            }) = event
                && mods.logo
            {
                chords.push(format!("{mods:?} {key:?}"));
            }
        }
        let excess = chords.len().saturating_sub(SHOWN);
        chords.drain(..excess);
        ui.column(|ui| {
            if ui
                .toggle("Hold back the compositor's chords", &mut inhibit)
                .clicked
            {
                ui.inhibit_shortcuts(inhibit);
            }
            ui.label("Chords with Super that reached the window:");
            for chord in &chords {
                ui.label(chord);
            }
        });
    });
}
