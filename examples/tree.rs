use una::{Length, Spec, Style, TreeRow, TreeSignal};

/// 100 sections of 9 chapters of 10 pages, 10,000 nodes in all.
const SECTIONS: usize = 100;
const CHAPTERS: usize = 9;
const PAGES: usize = 10;

/// One node of the whole tree, in the order the tree lists them.
struct Node {
    name: String,
    depth: u16,
    children: bool,
    open: bool,
}

/// The tree, and which of its nodes the rows show now.
struct Outline {
    nodes: Vec<Node>,
    shown: Vec<usize>,
    rows: Vec<TreeRow>,
}

impl Outline {
    fn new() -> Outline {
        let mut nodes = Vec::new();
        let node = |name: String, depth, children| Node {
            name,
            depth,
            children,
            open: false,
        };
        for section in 1..=SECTIONS {
            nodes.push(node(format!("section {section}"), 0, true));
            for chapter in 1..=CHAPTERS {
                nodes.push(node(format!("chapter {section}.{chapter}"), 1, true));
                for page in 1..=PAGES {
                    let name = format!("page {section}.{chapter}.{page}");
                    nodes.push(node(name, 2, false));
                }
            }
        }
        let mut outline = Outline {
            nodes,
            shown: Vec::new(),
            rows: Vec::new(),
        };
        outline.show();
        outline
    }

    /// Lists the nodes under no closed node as rows.
    fn show(&mut self) {
        self.shown.clear();
        self.rows.clear();
        let mut index = 0;
        while index < self.nodes.len() {
            let node = &self.nodes[index];
            self.shown.push(index);
            self.rows.push(TreeRow {
                depth: node.depth,
                children: node.children,
                open: node.open,
            });
            index += 1;
            if !node.open {
                while self
                    .nodes
                    .get(index)
                    .is_some_and(|below| below.depth > node.depth)
                {
                    index += 1;
                }
            }
        }
    }

    /// Opens or closes the node on `row`, and returns the row the node on
    /// `selected` is on now, or `row` when it is hidden.
    fn toggle(&mut self, row: usize, selected: usize) -> usize {
        let node = self.shown[row];
        let kept = self.shown.get(selected).copied();
        self.nodes[node].open = !self.nodes[node].open;
        self.show();
        kept.and_then(|kept| self.shown.iter().position(|&shown| shown == kept))
            .unwrap_or(row)
    }
}

fn main() {
    let app = una::App::new("tree").unwrap();
    let mut outline = Outline::new();
    let mut selected = 0;
    let mut opened = String::from("nothing opened yet");
    app.run(|ui| {
        let window = Spec {
            width: Length::Fill(1),
            height: Length::Fill(1),
            ..Spec::default()
        };
        ui.group(window, |ui| {
            ui.label(&format!(
                "{} nodes, {} shown",
                outline.nodes.len(),
                outline.rows.len()
            ));
            ui.label(&opened);
            let area = ui.id("rows area");
            let style = Style::small(ui.palette());
            let row_height = style.px(ui, style.row).max(1);
            let height = ui.rect(area).map_or(1, |rect| rect.height / row_height);
            let spec = Spec {
                id: area,
                width: Length::Fill(1),
                height: Length::Fill(1),
                ..Spec::default()
            };
            let mut signal = TreeSignal::default();
            ui.group(spec, |ui| {
                let id = ui.id("tree");
                let height = height.clamp(1, u16::MAX as i32) as u16;
                let nodes = &outline.nodes;
                let shown = &outline.shown;
                signal = ui.tree(id, &outline.rows, height, &mut selected, |ui, row| {
                    ui.label(&nodes[shown[row]].name);
                });
            });
            if let Some(row) = signal.activated {
                opened = format!("opened {}", outline.nodes[outline.shown[row]].name);
            }
            if let Some(row) = signal.toggled {
                selected = outline.toggle(row, selected);
            }
        });
    });
}
