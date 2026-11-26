use una::{CellRect, ContentId, PanePart, PaneTree, Tab};

fn main() {
    let app = una::App::new("panes").unwrap();
    let mut tree = PaneTree::new(CellRect::EMPTY, "notes".to_string());
    let code = tree.add_beside(0, "code".to_string());
    let log = tree.add_beside(code, "log".to_string());
    let pane = tree.pane_mut(code).unwrap();
    for (index, label) in ["main.rs", "lib.rs"].into_iter().enumerate() {
        let content = ContentId(index as u64);
        pane.add_tab(
            index,
            Tab {
                content,
                label: label.to_string(),
            },
        );
    }
    let mut changes = 0;
    let mut closed: Vec<String> = Vec::new();
    app.run(|ui| {
        let signal = ui.panes(&mut tree, |ui, pane, part| match part {
            PanePart::Bar if pane.id == log => {
                if ui.icon_button(ui.id("clear"), '\u{f01b4}').clicked {
                    changes = 0;
                    closed.clear();
                }
            }
            PanePart::Bar => {}
            PanePart::Content if pane.id == log => {
                ui.label(&format!("the panes changed shape {changes} times"));
                for name in &closed {
                    ui.label(&format!("closed {name}"));
                }
            }
            PanePart::Content => {
                let shown = match pane.content() {
                    Some(ContentId(0)) => "fn main() {}",
                    Some(_) => "pub fn lib() {}",
                    None => "Hold Ctrl for the bar. Drag a name, or drag with Ctrl held, to move a pane.",
                };
                ui.label(shown);
            }
        });
        if signal.changed {
            changes += 1;
        }
        if let Some(id) = signal.close {
            closed.extend(tree.pane(id).map(|pane| pane.name.clone()));
            tree.remove(id);
        }
    });
}
