use una::{CellRect, ContentId, PanePart, PaneTree, Tab};

fn main() {
    let app = una::App::new("panes").unwrap();
    let mut tree = PaneTree::new(CellRect::EMPTY, "left".to_string());
    let right = tree.add_beside(0, "right".to_string());
    let pane = tree.pane_mut(right).unwrap();
    for (index, label) in ["one", "two"].into_iter().enumerate() {
        let content = ContentId(index as u64);
        pane.add_tab(
            index,
            Tab {
                content,
                label: label.to_string(),
            },
        );
    }
    app.run(|ui| {
        let signal = ui.panes(&mut tree, |ui, pane, part| match part {
            PanePart::Bar => {}
            PanePart::Content => {
                let shown = match pane.content() {
                    Some(ContentId(0)) => "this is tab one",
                    Some(_) => "this is tab two",
                    None => "this pane has no tabs",
                };
                ui.label(shown);
            }
        });
        if let Some(id) = signal.close {
            tree.remove(id);
        }
    });
}
