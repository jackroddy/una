use una::{Length, Style};

const ROWS: usize = 100_000;

fn main() {
    let app = una::App::new("widgets").unwrap();
    let mut clicks = 0;
    let mut wrap = false;
    let mut locked = false;
    let mut tabs = vec!["first", "second", "third", "fourth"];
    let mut shown = 0;
    let mut selected = 0;
    let mut opened = None;
    app.run(|ui| {
        ui.column(|ui| {
            ui.row(|ui| {
                ui.label("Every widget of una");
                ui.space(Length::Fill(1));
                let id = ui.id("close");
                if ui.icon_button(id, '\u{f0156}').clicked {
                    ui.close();
                }
            });
            ui.separator();
            ui.row(|ui| {
                if ui.button("Click").clicked {
                    clicks += 1;
                }
                ui.space(Length::Cells(1));
                ui.label(&format!("clicked {clicks} times"));
            });
            ui.row(|ui| {
                ui.toggle("Wrap", &mut wrap);
                ui.space(Length::Cells(1));
                ui.toggle("Lock the buttons below", &mut locked);
            });
            ui.disabled(locked, |ui| {
                ui.row(|ui| {
                    ui.button("Save");
                    ui.space(Length::Cells(1));
                    ui.button("Revert");
                });
            });
            ui.separator();
            let id = ui.id("tabs");
            if let Some(closed) = ui.tabs(id, &tabs, &mut shown, true).closed {
                tabs.remove(closed);
                shown = shown.min(tabs.len().saturating_sub(1));
            }
            ui.label(tabs.get(shown).copied().unwrap_or("no tabs left"));
            ui.separator();
            let large = Style::large(ui.palette());
            ui.style(large, |ui| ui.label("A label in the large style"));
            let opened_text = match opened {
                Some(row) => format!("opened row {row}"),
                None => "double click a row or press Enter on it".to_string(),
            };
            ui.label(&opened_text);
            let id = ui.id("list");
            let signal = ui.list(id, ROWS, 12, &mut selected, |ui, index| {
                ui.label(&format!("row {index}"));
            });
            if signal.activated.is_some() {
                opened = signal.activated;
            }
        });
    });
}
