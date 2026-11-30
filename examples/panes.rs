use una::{CellRect, ContentId, Event, Key, Mark, PanePart, PaneTree, Tab};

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
        let pressed = (ui.events().iter()).any(|event| {
            matches!(event, Event::Key(key) if key.pressed && !key.repeat && key.key == Key::Char('f'))
        });
        if pressed {
            match tree.floating() {
                Some(_) => tree.unfloat(),
                None => tree.float(tree.focused, 40, 12),
            }
        }
        let palette = ui.palette();
        let steady = Mark {
            color: palette.yellow,
            pulse: false,
        };
        let pulse = Mark {
            color: palette.red,
            pulse: true,
        };
        ui.mark_pane(0, steady);
        ui.mark_pane(right, pulse);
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
