//! Opens the file picker in each mode and shows what was chosen.
//!
//! `picker MODE [FOLDER [LINE]]` starts with a picker already open, where
//! MODE is `open`, `many`, `save` or `folder`, in FOLDER when the picker's
//! memory holds no folder, with LINE typed.

use std::path::PathBuf;

use una::{Length, PickFile, PickMode, Picked};

const MODES: [(&str, &str, PickMode, Option<&str>); 4] = [
    ("open", "Open a PDF…", PickMode::Open, Some("*.pdf")),
    ("many", "Open many…", PickMode::OpenMany, None),
    ("save", "Save as…", PickMode::Save, None),
    ("folder", "Choose a folder…", PickMode::Folder, None),
];

fn main() {
    let mut args = std::env::args().skip(1);
    let mut picking = args
        .next()
        .and_then(|mode| MODES.iter().position(|(name, ..)| *name == mode));
    let start = args
        .next()
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/"));
    let mut line = args.next().unwrap_or_default();
    let mut shown = String::from("nothing chosen yet");
    let app = una::App::new("picker").unwrap();
    app.run(|ui| {
        ui.column(|ui| {
            ui.row(|ui| {
                for (index, (_, label, ..)) in MODES.iter().enumerate() {
                    if index > 0 {
                        ui.space(Length::Cells(1));
                    }
                    if ui.button(label).clicked {
                        picking = Some(index);
                    }
                }
            });
            ui.label(&shown);
        });
        let Some(index) = picking else {
            return;
        };
        let (_, label, mode, pattern) = MODES[index];
        let request = PickFile {
            title: label,
            mode,
            start: &start,
            pattern,
            line: &line,
        };
        let id = ui.id("picker");
        let picked = ui.pick_file(id, &request);
        if picked.is_some() {
            line.clear();
        }
        match picked {
            Some(Picked::Chosen(paths)) => {
                let paths: Vec<String> = paths.iter().map(|p| p.display().to_string()).collect();
                shown = format!("{label} chose {}", paths.join(", "));
                picking = None;
            }
            Some(Picked::Cancelled) => {
                shown = format!("{label} was cancelled");
                picking = None;
            }
            None => {}
        }
    });
}
