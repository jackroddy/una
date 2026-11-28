use una::{Column, Length, Spec};

const ROWS: usize = 100_000;

const STATUSES: [&str; 3] = ["open", "in_progress", "closed"];
const WORDS: [&str; 8] = [
    "pane", "resize", "drops", "focus", "after", "a", "scale", "change",
];

/// The title of issue `row`, from one to eight words.
fn title(row: usize) -> String {
    let length = row * 7 % WORDS.len() + 1;
    let words: Vec<&str> = (0..length)
        .map(|word| WORDS[(row + word * 3) % WORDS.len()])
        .collect();
    words.join(" ")
}

fn main() {
    let app = una::App::new("table").unwrap();
    let columns = [
        Column {
            title: "id",
            width: Length::Cells(7),
        },
        Column {
            title: "priority",
            width: Length::Cells(3),
        },
        Column {
            title: "status",
            width: Length::Cells(8),
        },
        Column {
            title: "title",
            width: Length::Fill(1),
        },
    ];
    let mut selected = 0;
    let mut opened = String::from("nothing opened yet");
    app.run(|ui| {
        let window = Spec {
            width: Length::Fill(1),
            height: Length::Fill(1),
            ..Spec::default()
        };
        ui.group(window, |ui| {
            ui.label(&opened);
            let id = ui.id("issues");
            let signal = ui.table(
                id,
                &columns,
                ROWS,
                Length::Fill(1),
                &mut selected,
                |ui, row, column| match column {
                    0 => ui.label(&format!("{row:06x}")),
                    1 => ui.label(&format!("P{}", row % 5)),
                    2 => ui.label(STATUSES[row % STATUSES.len()]),
                    _ => ui.label(&title(row)),
                },
            );
            if let Some(row) = signal.activated {
                opened = format!("opened {row:06x}: {}", title(row));
            }
        });
    });
}
