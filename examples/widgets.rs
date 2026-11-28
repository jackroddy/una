use una::{Answer, Choice, Length, MenuEntry, Point, Style};

const ROWS: usize = 100_000;

const COLOURS: [&str; 4] = ["red", "green", "blue", "a long colour name"];

const NAMES: [&str; 4] = ["Ada", "Alan", "Grace", "Margaret"];

fn main() {
    let app = una::App::new("widgets").unwrap();
    let mut clicks = 0;
    let mut wrap = false;
    let mut locked = false;
    let mut tabs = vec!["first", "second", "third", "fourth"];
    let mut shown = 0;
    let mut selected = 0;
    let mut opened = None;
    let mut name = String::new();
    let mut entered = String::new();
    let mut ran = String::from("nothing run from a menu yet");
    let mut colour = 0;
    let mut asking = false;
    let mut answered = String::from("no answer yet");
    app.run(|ui| {
        if ui.command("counter.add", "Count a click", Some("ctrl+k")) {
            clicks += 1;
        }
        if ui.command("view.wrap", "Toggle wrap", Some("alt+w")) {
            wrap = !wrap;
        }
        if ui.command("app.quit", "Ask to quit", Some("ctrl+q")) {
            asking = true;
        }
        ui.command_group("Colour", |ui| {
            for (index, title) in COLOURS.iter().enumerate() {
                if ui.command(&format!("colour.{index}"), title, None) {
                    colour = index;
                }
            }
        });
        ui.command_group("Name", |ui| {
            if ui.command("name.clear", "Clear the name", None) {
                name.clear();
            }
            let Some(query) = ui.palette_query().map(str::to_string) else {
                return;
            };
            if !query.is_empty() && ui.command("name.set", &format!("Name it {query}"), None) {
                name = query.clone();
            }
            let typed = query.to_lowercase();
            for known in NAMES {
                if known != query && known.to_lowercase().starts_with(&typed) {
                    ui.completion(known, known);
                }
            }
        });
        ui.column(|ui| {
            ui.row(|ui| {
                ui.label("Every widget of una");
                ui.space(Length::Fill(1));
                let id = ui.id("close");
                let close = ui.icon_button(id, '\u{f0156}');
                ui.tooltip(close, "Close the window");
                if close.clicked {
                    ui.close();
                }
            });
            ui.separator();
            ui.row(|ui| {
                let button = ui.button("Click");
                ui.tooltip(button, "Counts the clicks");
                if button.clicked {
                    clicks += 1;
                }
                ui.space(Length::Cells(1));
                ui.label(&format!("clicked {clicks} times"));
                ui.space(Length::Cells(1));
                if ui.button("Commands…").clicked {
                    ui.open_palette();
                }
                ui.space(Length::Cells(1));
                let button = ui.button("Name…");
                ui.tooltip(button, "Opens the Name group with A typed");
                if button.clicked {
                    ui.open_palette_in(&["Name"], "A");
                }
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
            let file = [
                MenuEntry::new("New"),
                MenuEntry {
                    icon: Some('\u{f0193}'),
                    ..MenuEntry::new("Save")
                },
                MenuEntry {
                    available: false,
                    ..MenuEntry::new("Revert")
                },
                MenuEntry {
                    destructive: true,
                    confirm: Some("Click again to delete"),
                    ..MenuEntry::new("Delete")
                },
            ];
            let edit = [
                MenuEntry::new("Cut"),
                MenuEntry::new("Copy"),
                MenuEntry::new("Paste"),
            ];
            ui.row(|ui| {
                let file_menu = ui.menu_button("File", &file);
                if let Some(index) = file_menu.ran {
                    ran = format!("ran {} from the File menu", file[index].label);
                }
                if let Some(index) = file_menu.selected {
                    ran = format!("{} is selected in the File menu", file[index].label);
                }
                ui.space(Length::Cells(1));
                let target = ui.button("Right click me");
                let menu = ui.id("edit menu");
                if let (true, Some(at)) = (target.right_clicked, target.at) {
                    let at = Point {
                        x: target.rect.x + at.0 as i32,
                        y: target.rect.y + at.1 as i32,
                    };
                    ui.open_menu(menu, at);
                }
                if let Some(index) = ui.menu(menu, &edit).ran {
                    ran = format!("ran {} from the right-click menu", edit[index].label);
                }
                ui.space(Length::Cells(1));
                let id = ui.id("colour");
                let dropdown = ui.dropdown(id, &COLOURS, &mut colour);
                ui.tooltip(dropdown, "Picks a colour");
                ui.space(Length::Cells(1));
                if ui.button("Quit…").clicked {
                    asking = true;
                }
            });
            ui.label(&ran);
            ui.label(&format!("{}, {answered}", COLOURS[colour]));
            if asking {
                let choices = [
                    Choice {
                        label: "Save and quit",
                        destructive: false,
                    },
                    Choice {
                        label: "Quit without saving",
                        destructive: true,
                    },
                    Choice {
                        label: "Cancel",
                        destructive: false,
                    },
                ];
                let id = ui.id("quit");
                let question = "Quit with unsaved changes?";
                let detail = "notes.txt has changes";
                if let Some(answer) = ui.dialog(id, question, detail, &choices) {
                    asking = false;
                    answered = match answer {
                        Answer::Choice(index) => format!("answered {}", choices[index].label),
                        Answer::Dismissed => "dismissed the dialog".to_string(),
                    };
                }
            }
            ui.separator();
            let id = ui.id("name");
            let field = ui.field(id, &mut name, "type, paste or compose here");
            if field.submitted {
                entered = std::mem::take(&mut name);
            }
            if field.cancelled {
                name.clear();
            }
            let entered_text = match entered.as_str() {
                "" => "nothing entered yet".to_string(),
                text => format!("entered {text:?}"),
            };
            ui.label(&entered_text);
            ui.separator();
            let id = ui.id("tabs");
            let strip = ui.tabs(id, &tabs, &mut shown, true);
            if let Some((index, signal)) = strip.hovered {
                ui.tooltip(signal, &format!("Tab {} of {}", index + 1, tabs.len()));
            }
            if let Some(closed) = strip.closed {
                tabs.remove(closed);
                shown = shown.min(tabs.len().saturating_sub(1));
            }
            ui.label(tabs.get(shown).copied().unwrap_or("no tabs left"));
            ui.separator();
            let large = Style::large(ui.palette());
            ui.style(large, |ui| ui.label("A label in the large style"));
            let opened_text = match opened {
                Some(row) => format!("opened row {row}"),
                None => "nothing opened yet".to_string(),
            };
            ui.label(&opened_text);
            let id = ui.id("list");
            let signal = ui.list(id, ROWS, Length::Fill(1), &mut selected, |ui, index| {
                ui.label(&format!("row {index}"));
            });
            if signal.activated.is_some() {
                opened = signal.activated;
            }
        });
    });
}
