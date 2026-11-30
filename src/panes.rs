use crate::grid::CellRect;

pub(crate) const MIN_PANE: u32 = 4;
const EDGE_BAND: u32 = 2;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Direction {
    Left,
    Down,
    Up,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// The id the program gives what one of a pane's tabs shows.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ContentId(pub u64);

/// One of a pane's tabs.
#[derive(Clone)]
pub struct Tab {
    pub content: ContentId,

    /// The text on the tab's pill.
    pub label: String,
}

#[derive(Clone)]
pub struct Pane {
    pub id: usize,
    pub name: String,

    /// The names the pane had before it was renamed, which still reach it.
    pub aliases: Vec<String>,
    pub rect: CellRect,
    pub tabs: Vec<Tab>,

    /// The index in `tabs` of the tab drawn.
    pub shown: usize,
}

impl Pane {
    /// Whether `name` is the pane's name or one it had before.
    pub fn answers_to(&self, name: &str) -> bool {
        self.name == name || self.aliases.iter().any(|alias| alias == name)
    }

    /// The pane's name, then the names it had before.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.name.as_str()).chain(self.aliases.iter().map(String::as_str))
    }

    /// Give the pane the name `name`, keeping its current name as an alias.
    pub fn rename(&mut self, name: String) {
        self.aliases.retain(|alias| *alias != name);
        let old = std::mem::replace(&mut self.name, name);
        self.aliases.push(old);
    }

    /// The cells the pane's client fills.
    pub fn client_rect(&self) -> CellRect {
        client_area(self.rect, self.tabs.len())
    }

    /// The start column and width of each tab's pill on the strip.
    pub(crate) fn tab_pills(&self, inner: CellRect) -> Vec<(u32, u32)> {
        let lengths: Vec<usize> = (self.tabs.iter())
            .map(|tab| tab.label.chars().count())
            .collect();
        tab_pills(inner.column, inner.columns, &lengths)
    }

    /// What the tab drawn shows.
    pub fn content(&self) -> Option<ContentId> {
        self.tabs.get(self.shown).map(|tab| tab.content)
    }

    /// Put `tab` at `index` among the tabs and show it.
    pub fn add_tab(&mut self, index: usize, tab: Tab) {
        self.tabs.insert(index, tab);
        self.shown = index;
    }

    /// Show the tab at `index`, and return whether the pane has one.
    pub fn show(&mut self, index: usize) -> bool {
        let shown = index < self.tabs.len();
        if shown {
            self.shown = index;
        }
        shown
    }

    /// Show the next tab, or the previous one, wrapping at the ends.
    pub fn step_tab(&mut self, forward: bool) {
        self.shown = stepped(self.shown, self.tabs.len(), forward);
    }

    /// Remove the tab at `index`, showing the tab after it, or the one
    /// before it when it was the last.
    pub fn remove_tab(&mut self, index: usize) -> Tab {
        let removed = self.tabs.remove(index);
        self.shown = shown_after_removal(self.shown, index, self.tabs.len());
        removed
    }

    pub fn new(id: usize, name: String) -> Pane {
        Pane {
            id,
            name,
            aliases: Vec::new(),
            rect: CellRect::EMPTY,
            tabs: Vec::new(),
            shown: 0,
        }
    }
}

pub enum Node {
    Leaf(usize),
    Split {
        axis: Axis,
        ratio: f32,
        first: Box<Node>,
        second: Box<Node>,
    },
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Side {
    Left,
    Right,
    Above,
    Below,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Drop {
    Swap(usize),
    Split { target: usize, side: Side },
    Edge(Side),
}

pub(crate) struct Boundary {
    /// The way down the tree to the split, `true` for its second side.
    pub(crate) path: Vec<bool>,
    pub(crate) axis: Axis,
}

pub struct PaneTree {
    /// The cells the panes share.
    pub area: CellRect,
    pub panes: Vec<Pane>,
    pub focused: usize,
    pub zoom: Option<usize>,

    /// The floating pane and its size in cells, as asked for.
    floating: Option<(usize, u32, u32)>,
    root: Node,
    next_id: usize,
}

impl PaneTree {
    /// A layout holding one empty pane with this name.
    pub fn new(area: CellRect, name: String) -> PaneTree {
        PaneTree::restore(area, vec![Pane::new(0, name)], Node::Leaf(0), 0, None)
    }

    pub fn restore(
        area: CellRect,
        panes: Vec<Pane>,
        root: Node,
        focused: usize,
        zoom: Option<usize>,
    ) -> PaneTree {
        let next_id = panes.iter().map(|pane| pane.id + 1).max().unwrap_or(0);
        let mut layout = PaneTree {
            area,
            panes,
            focused,
            zoom,
            floating: None,
            root,
            next_id,
        };
        layout.arrange();
        layout
    }

    pub fn root(&self) -> &Node {
        &self.root
    }

    pub fn resize(&mut self, area: CellRect) {
        self.area = area;
        self.arrange();
    }

    fn arrange(&mut self) {
        for pane in &mut self.panes {
            pane.rect = CellRect::EMPTY;
        }
        if let Some(zoom) = self.zoom {
            if let Some(pane) = self.panes.iter_mut().find(|pane| pane.id == zoom) {
                pane.rect = self.area;
                return;
            }
            self.zoom = None;
        }
        let mut rects = Vec::new();
        arrange_node(&self.root, self.area, &mut rects);
        for (id, rect) in rects {
            if let Some(pane) = self.panes.iter_mut().find(|pane| pane.id == id) {
                pane.rect = rect;
            }
        }
    }

    pub fn pane(&self, id: usize) -> Option<&Pane> {
        self.panes.iter().find(|pane| pane.id == id)
    }

    pub fn pane_mut(&mut self, id: usize) -> Option<&mut Pane> {
        self.panes.iter_mut().find(|pane| pane.id == id)
    }

    pub fn by_name(&self, name: &str) -> Option<usize> {
        self.panes
            .iter()
            .find(|pane| pane.answers_to(name))
            .map(|pane| pane.id)
    }

    pub fn visible(&self) -> impl Iterator<Item = &Pane> {
        self.panes.iter().filter(|pane| !pane.rect.is_empty())
    }

    pub fn pane_at(&self, column: u32, row: u32) -> Option<usize> {
        self.visible()
            .find(|pane| pane.rect.contains(column, row))
            .map(|pane| pane.id)
    }

    pub fn neighbour(&self, direction: Direction) -> Option<usize> {
        let (x, y) = self.pane(self.focused)?.rect.center();
        let mut best: Option<(i64, usize)> = None;
        for pane in self.visible() {
            if pane.id == self.focused || self.is_floating(pane.id) {
                continue;
            }
            let (px, py) = pane.rect.center();
            let (ahead, across) = match direction {
                Direction::Left => (x - px, (y - py).abs()),
                Direction::Right => (px - x, (y - py).abs()),
                Direction::Up => (y - py, (x - px).abs()),
                Direction::Down => (py - y, (x - px).abs()),
            };
            if ahead <= 0 {
                continue;
            }
            let distance = ahead + across * 2;
            if best.is_none_or(|(d, _)| distance < d) {
                best = Some((distance, pane.id));
            }
        }
        best.map(|(_, id)| id)
    }

    pub fn resize_toward(&mut self, id: usize, direction: Direction, cells: u32) {
        if self.zoom.is_some() {
            return;
        }
        let axis = match direction {
            Direction::Left | Direction::Right => Axis::Horizontal,
            Direction::Up | Direction::Down => Axis::Vertical,
        };
        let mut path = Vec::new();
        let mut found = None;
        split_path(&self.root, id, axis, &mut path, &mut found);
        let Some(path) = found else {
            return;
        };
        let Some((ratio, area)) = split_at(&mut self.root, self.area, &path) else {
            return;
        };
        let (start, length) = match axis {
            Axis::Horizontal => (area.column, area.columns),
            Axis::Vertical => (area.row, area.rows),
        };
        let edge = start + (length as f32 * *ratio).round() as u32;
        let edge = match direction {
            Direction::Right | Direction::Down => edge + cells,
            Direction::Left | Direction::Up => edge.saturating_sub(cells),
        };
        let boundary = Boundary { path, axis };
        self.drag_boundary(&boundary, edge, edge);
    }

    #[cfg(test)]
    pub fn add_transient(&mut self, name: String) -> usize {
        self.add_beside(self.focused, name)
    }

    /// Split pane `at` to add a pane named `name`, focus the new pane, and
    /// return its id.
    pub fn add_beside(&mut self, at: usize, name: String) -> usize {
        let id = self.next_id;
        self.next_id += 1;
        let side = match self.pane(at) {
            Some(pane) if pane.rect.columns >= pane.rect.rows * 2 => Side::Right,
            _ => Side::Below,
        };
        self.panes.push(Pane::new(id, name));
        split_beside(&mut self.root, at, side, id);
        self.zoom = None;
        self.focused = id;
        self.arrange();
        id
    }

    pub fn remove(&mut self, id: usize) {
        let Some(index) = self.panes.iter().position(|pane| pane.id == id) else {
            return;
        };
        if self.panes.len() == 1 {
            self.panes[index].tabs.clear();
            self.panes[index].shown = 0;
            return;
        }
        self.panes.remove(index);
        let root = std::mem::replace(&mut self.root, Node::Leaf(usize::MAX));
        let (root, heir) = remove_leaf(root, id);
        self.root = root;
        if self.zoom == Some(id) {
            self.zoom = None;
        }
        if self.is_floating(id) {
            self.floating = None;
        }
        self.arrange();
        if self.focused == id {
            let next = heir
                .or_else(|| self.visible().next().map(|pane| pane.id))
                .or_else(|| self.panes.first().map(|pane| pane.id))
                .unwrap_or(0);
            self.focused = next;
        }
    }

    pub fn toggle_zoom(&mut self, id: usize) {
        if self.is_floating(id) {
            self.floating = None;
        }
        self.zoom = if self.zoom == Some(id) {
            None
        } else {
            Some(id)
        };
        self.arrange();
    }

    /// Floats `pane` over the split at a size in cells, centred, in place
    /// of any pane already floating. It is drawn cut to the area. The pane
    /// keeps its slot in the split, and floating it ends a zoom.
    pub fn float(&mut self, pane: usize, columns: u32, rows: u32) {
        if self.pane(pane).is_none() {
            return;
        }
        self.floating = Some((pane, columns, rows));
        self.zoom = None;
        self.arrange();
    }

    /// Puts the floating pane back in its slot.
    pub fn unfloat(&mut self) {
        self.floating = None;
    }

    /// The floating pane and its size in cells, as asked for.
    pub fn floating(&self) -> Option<(usize, u32, u32)> {
        self.floating
    }

    pub(crate) fn is_floating(&self, pane: usize) -> bool {
        self.floating.is_some_and(|(floating, ..)| floating == pane)
    }

    /// The floating pane and the cells it covers, centred in the area and
    /// cut to it, while its slot shows.
    pub(crate) fn float_rect(&self) -> Option<(usize, CellRect)> {
        let (id, columns, rows) = self.floating?;
        if self.pane(id)?.rect.is_empty() {
            return None;
        }
        let columns = columns.max(1).min(self.area.columns);
        let rows = rows.max(1).min(self.area.rows);
        let rect = CellRect {
            column: self.area.column + (self.area.columns - columns) / 2,
            row: self.area.row + (self.area.rows - rows) / 2,
            columns,
            rows,
        };
        Some((id, rect))
    }

    /// Each boundary between panes with the cells a drag on it starts
    /// from, outer splits before the splits inside them.
    pub(crate) fn boundaries(&self) -> Vec<(Boundary, CellRect)> {
        let mut found = Vec::new();
        if self.zoom.is_none() {
            find_boundaries(&self.root, self.area, &mut Vec::new(), &mut found);
        }
        found
    }

    pub(crate) fn drop_at(&self, dragged: usize, column: u32, row: u32) -> Option<Drop> {
        if self.panes.len() < 2 || self.area.columns <= EDGE_BAND * 2 {
            return None;
        }
        if self
            .float_rect()
            .is_some_and(|(_, rect)| rect.contains(column, row))
        {
            return None;
        }
        if let Some((side, _)) = edge_strips(self.area)
            .into_iter()
            .find(|(_, strip)| strip.contains(column, row))
        {
            return Some(Drop::Edge(side));
        }
        let target =
            (self.pane_at(column, row)).filter(|&id| id != dragged && !self.is_floating(id))?;
        drop_zones(target, self.pane(target)?.rect)
            .into_iter()
            .find(|(_, zone)| zone.contains(column, row))
            .map(|(drop, _)| drop)
    }

    pub fn apply_drop(&mut self, dragged: usize, drop: Drop) {
        let root = std::mem::replace(&mut self.root, Node::Leaf(dragged));
        self.root = dropped(root, dragged, drop);
        self.zoom = None;
        self.arrange();
    }

    pub(crate) fn drag_boundary(&mut self, boundary: &Boundary, column: u32, row: u32) {
        let Some((ratio, area)) = split_at(&mut self.root, self.area, &boundary.path) else {
            return;
        };
        let (position, start, length) = match boundary.axis {
            Axis::Horizontal => (column, area.column, area.columns),
            Axis::Vertical => (row, area.row, area.rows),
        };
        if length < MIN_PANE * 2 {
            return;
        }
        let first = position
            .saturating_sub(start)
            .clamp(MIN_PANE, length - MIN_PANE);
        *ratio = first as f32 / length as f32;
        self.arrange();
    }
}

/// The start column and width of each tab pill on a strip `columns` wide
/// from `column`, for labels `lengths` characters long: each label with a
/// column either side and a column between pills, every label cut to the
/// longest length that fits. When no length fits, the tabs share the strip
/// in equal cells.
fn tab_pills(column: u32, columns: u32, lengths: &[usize]) -> Vec<(u32, u32)> {
    let gaps = (lengths.len() as u32).saturating_sub(1);
    let width = |length: usize, cut: u32| (length as u32).min(cut) + 2;
    let fits = |cut: u32| lengths.iter().map(|&n| width(n, cut)).sum::<u32>() + gaps <= columns;
    let longest = lengths.iter().copied().max().unwrap_or(0) as u32;
    let Some(cut) = (1..=longest.max(1)).rev().find(|&cut| fits(cut)) else {
        return tab_cells(column, columns, lengths.len()).collect();
    };
    let mut start = column;
    (lengths.iter())
        .map(|&length| {
            let pill = (start, width(length, cut));
            start += pill.1 + 1;
            pill
        })
        .collect()
}

/// The start column and width of each of `count` tab labels sharing a row
/// `columns` wide from `column`; the last takes the columns left over.
fn tab_cells(column: u32, columns: u32, count: usize) -> impl Iterator<Item = (u32, u32)> {
    let count = count as u32;
    let width = columns / count.max(1);
    (0..count).map(move |index| {
        let start = column + index * width;
        let end = if index + 1 == count {
            column + columns
        } else {
            start + width
        };
        (start, end - start)
    })
}

/// The cells a pane's client fills: inside the outline, below the tab
/// strip when the pane has more than one client.
fn client_area(rect: CellRect, clients: usize) -> CellRect {
    let inner = rect.inner();
    let strip = u32::from(clients > 1);
    if inner.rows <= strip {
        return CellRect::EMPTY;
    }
    CellRect {
        row: inner.row + strip,
        rows: inner.rows - strip,
        ..inner
    }
}

fn stepped(shown: usize, count: usize, forward: bool) -> usize {
    if count == 0 {
        return 0;
    }
    if forward {
        (shown + 1) % count
    } else {
        (shown + count - 1) % count
    }
}

fn shown_after_removal(shown: usize, removed: usize, remaining: usize) -> usize {
    if removed < shown || shown >= remaining {
        shown.saturating_sub(1)
    } else {
        shown
    }
}

pub(crate) fn split_area(area: CellRect, axis: Axis, ratio: f32) -> (CellRect, CellRect) {
    match axis {
        Axis::Horizontal => {
            let first = ((area.columns as f32 * ratio).round() as u32).clamp(0, area.columns);
            (
                CellRect {
                    columns: first,
                    ..area
                },
                CellRect {
                    column: area.column + first,
                    columns: area.columns - first,
                    ..area
                },
            )
        }
        Axis::Vertical => {
            let first = ((area.rows as f32 * ratio).round() as u32).clamp(0, area.rows);
            (
                CellRect {
                    rows: first,
                    ..area
                },
                CellRect {
                    row: area.row + first,
                    rows: area.rows - first,
                    ..area
                },
            )
        }
    }
}

pub(crate) fn arrange_node(node: &Node, area: CellRect, out: &mut Vec<(usize, CellRect)>) {
    match node {
        Node::Leaf(id) => {
            let rect = if area.columns < MIN_PANE || area.rows < MIN_PANE {
                CellRect::EMPTY
            } else {
                area
            };
            out.push((*id, rect));
        }
        Node::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            let (a, b) = split_area(area, *axis, *ratio);
            arrange_node(first, a, out);
            arrange_node(second, b, out);
        }
    }
}

fn split_path(
    node: &Node,
    id: usize,
    axis: Axis,
    path: &mut Vec<bool>,
    found: &mut Option<Vec<bool>>,
) -> bool {
    let Node::Split {
        axis: here,
        first,
        second,
        ..
    } = node
    else {
        return matches!(node, Node::Leaf(leaf) if *leaf == id);
    };
    for (side, child) in [(false, first), (true, second)] {
        path.push(side);
        let inside = split_path(child, id, axis, path, found);
        path.pop();
        if inside {
            if *here == axis && found.is_none() {
                *found = Some(path.clone());
            }
            return true;
        }
    }
    false
}

fn swap_leaves(node: &mut Node, a: usize, b: usize) {
    match node {
        Node::Leaf(id) if *id == a => *id = b,
        Node::Leaf(id) if *id == b => *id = a,
        Node::Leaf(_) => {}
        Node::Split { first, second, .. } => {
            swap_leaves(first, a, b);
            swap_leaves(second, a, b);
        }
    }
}

pub(crate) fn drop_zones(target: usize, rect: CellRect) -> [(Drop, CellRect); 5] {
    let (quarter_columns, quarter_rows) = (rect.columns / 4, rect.rows / 4);
    let middle_columns = rect.columns - quarter_columns * 2;
    let middle_rows = rect.rows - quarter_rows * 2;
    let zone = |column: u32, row: u32, columns: u32, rows: u32| CellRect {
        column: rect.column + column,
        row: rect.row + row,
        columns,
        rows,
    };
    let split = |side| Drop::Split { target, side };
    [
        (
            Drop::Swap(target),
            zone(quarter_columns, quarter_rows, middle_columns, middle_rows),
        ),
        (
            split(Side::Left),
            zone(0, quarter_rows, quarter_columns, middle_rows),
        ),
        (
            split(Side::Right),
            zone(
                quarter_columns + middle_columns,
                quarter_rows,
                quarter_columns,
                middle_rows,
            ),
        ),
        (
            split(Side::Above),
            zone(quarter_columns, 0, middle_columns, quarter_rows),
        ),
        (
            split(Side::Below),
            zone(
                quarter_columns,
                quarter_rows + middle_rows,
                middle_columns,
                quarter_rows,
            ),
        ),
    ]
}

/// The bands along the edges of the area where a dropped pane spans that
/// side of every other pane.
pub(crate) fn edge_strips(area: CellRect) -> [(Side, CellRect); 4] {
    [
        (
            Side::Left,
            CellRect {
                columns: EDGE_BAND,
                ..area
            },
        ),
        (
            Side::Right,
            CellRect {
                column: area.column + area.columns.saturating_sub(EDGE_BAND),
                columns: EDGE_BAND,
                ..area
            },
        ),
        (
            Side::Above,
            CellRect {
                rows: EDGE_BAND,
                ..area
            },
        ),
        (
            Side::Below,
            CellRect {
                row: area.row + area.rows.saturating_sub(EDGE_BAND),
                rows: EDGE_BAND,
                ..area
            },
        ),
    ]
}

fn dropped(root: Node, dragged: usize, drop: Drop) -> Node {
    match drop {
        Drop::Swap(target) => {
            let mut root = root;
            swap_leaves(&mut root, dragged, target);
            root
        }
        Drop::Split { target, side } => {
            let (mut root, _) = remove_leaf(root, dragged);
            split_beside(&mut root, target, side, dragged);
            root
        }
        Drop::Edge(side) => {
            let rest = Box::new(remove_leaf(root, dragged).0);
            let new = Box::new(Node::Leaf(dragged));
            let (axis, before) = side_axis(side);
            let (ratio, first, second) = if before {
                (1.0 / 3.0, new, rest)
            } else {
                (2.0 / 3.0, rest, new)
            };
            Node::Split {
                axis,
                ratio,
                first,
                second,
            }
        }
    }
}

fn side_axis(side: Side) -> (Axis, bool) {
    match side {
        Side::Left => (Axis::Horizontal, true),
        Side::Right => (Axis::Horizontal, false),
        Side::Above => (Axis::Vertical, true),
        Side::Below => (Axis::Vertical, false),
    }
}

fn split_beside(node: &mut Node, target: usize, side: Side, new: usize) -> bool {
    match node {
        Node::Leaf(id) if *id == target => {
            let (axis, before) = side_axis(side);
            let (first, second) = if before { (new, target) } else { (target, new) };
            *node = Node::Split {
                axis,
                ratio: 0.5,
                first: Box::new(Node::Leaf(first)),
                second: Box::new(Node::Leaf(second)),
            };
            true
        }
        Node::Leaf(_) => false,
        Node::Split { first, second, .. } => {
            split_beside(first, target, side, new) || split_beside(second, target, side, new)
        }
    }
}

/// The tree without the leaf, and the first leaf of the sibling that took
/// its place.
fn remove_leaf(node: Node, id: usize) -> (Node, Option<usize>) {
    let Node::Split {
        axis,
        ratio,
        first,
        second,
    } = node
    else {
        return (node, None);
    };
    if matches!(*first, Node::Leaf(leaf) if leaf == id) {
        let heir = first_leaf(&second);
        return (*second, Some(heir));
    }
    if matches!(*second, Node::Leaf(leaf) if leaf == id) {
        let heir = first_leaf(&first);
        return (*first, Some(heir));
    }
    let (first, in_first) = remove_leaf(*first, id);
    let (second, in_second) = remove_leaf(*second, id);
    let split = Node::Split {
        axis,
        ratio,
        first: Box::new(first),
        second: Box::new(second),
    };
    (split, in_first.or(in_second))
}

fn first_leaf(node: &Node) -> usize {
    match node {
        Node::Leaf(id) => *id,
        Node::Split { first, .. } => first_leaf(first),
    }
}

/// The cells either side of each split's edge: the last column or row of
/// its first side and the first of its second.
fn find_boundaries(
    node: &Node,
    area: CellRect,
    path: &mut Vec<bool>,
    found: &mut Vec<(Boundary, CellRect)>,
) {
    let Node::Split {
        axis,
        ratio,
        first,
        second,
    } = node
    else {
        return;
    };
    let (a, b) = split_area(area, *axis, *ratio);
    let cells = match axis {
        Axis::Horizontal if b.column >= 1 => Some(CellRect {
            column: b.column - 1,
            columns: 2,
            ..area
        }),
        Axis::Vertical if b.row >= 1 => Some(CellRect {
            row: b.row - 1,
            rows: 2,
            ..area
        }),
        _ => None,
    };
    if let Some(cells) = cells.filter(|cells| !cells.is_empty()) {
        let boundary = Boundary {
            path: path.clone(),
            axis: *axis,
        };
        found.push((boundary, cells));
    }
    for (side, child, area) in [(false, first, a), (true, second, b)] {
        path.push(side);
        find_boundaries(child, area, path, found);
        path.pop();
    }
}

/// The ratio of the split at the end of the path, and the cells it divides.
fn split_at<'a>(
    node: &'a mut Node,
    area: CellRect,
    path: &[bool],
) -> Option<(&'a mut f32, CellRect)> {
    let Node::Split {
        axis,
        ratio,
        first,
        second,
    } = node
    else {
        return None;
    };
    let Some((&in_second, rest)) = path.split_first() else {
        return Some((ratio, area));
    };
    let (a, b) = split_area(area, *axis, *ratio);
    if in_second {
        split_at(second, b, rest)
    } else {
        split_at(first, a, rest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: CellRect = CellRect {
        column: 0,
        row: 0,
        columns: 100,
        rows: 40,
    };

    fn boundary_at(layout: &PaneTree, column: u32, row: u32) -> Option<Boundary> {
        (layout.boundaries().into_iter())
            .find(|(_, cells)| cells.contains(column, row))
            .map(|(boundary, _)| boundary)
    }

    fn three_anchors() -> PaneTree {
        let mut layout = PaneTree::new(AREA, "chat".to_string());
        layout.add_transient("terminal".to_string());
        layout.add_transient("code".to_string());
        layout.focused = 1;
        layout
    }

    #[test]
    fn the_three_anchors_fill_the_body_above_the_status_line() {
        let layout: PaneTree = three_anchors();
        let rects: Vec<CellRect> = layout.panes.iter().map(|pane| pane.rect).collect();
        assert_eq!(
            rects[0],
            CellRect {
                column: 0,
                row: 0,
                columns: 50,
                rows: 40
            }
        );
        assert_eq!(
            rects[1],
            CellRect {
                column: 50,
                row: 0,
                columns: 50,
                rows: 20
            }
        );
        assert_eq!(
            rects[2],
            CellRect {
                column: 50,
                row: 20,
                columns: 50,
                rows: 20
            }
        );
    }

    #[test]
    fn a_transient_pane_splits_the_focused_pane_and_leaves_with_its_client() {
        let mut layout: PaneTree = three_anchors();
        layout.focused = 0;
        let id = layout.add_transient("terminal2".into());
        assert_eq!(layout.focused, id);
        let chat = layout.pane(0).unwrap().rect;
        let new = layout.pane(id).unwrap().rect;
        assert_eq!(chat.rows + new.rows, 40);
        assert_eq!(chat.columns, 50);
        layout.remove(id);
        assert_eq!(layout.pane(0).unwrap().rect.rows, 40);
        assert!(layout.pane(id).is_none());
        assert_eq!(layout.focused, 0);
        layout.focused = 2;
        layout.remove(2);
        assert_eq!(layout.focused, 1);
    }

    #[test]
    fn removing_the_focused_pane_focuses_the_first_pane_of_its_sibling() {
        let mut layout: PaneTree = three_anchors();
        layout.focused = 0;
        layout.remove(0);
        assert_eq!(layout.focused, 1);
        let mut layout: PaneTree = three_anchors();
        layout.focused = 1;
        layout.remove(1);
        assert_eq!(layout.focused, 2);
        let mut layout: PaneTree = three_anchors();
        layout.focused = 2;
        layout.remove(1);
        assert_eq!(layout.focused, 2);
    }

    #[test]
    fn a_new_pane_beside_a_wide_pane_goes_right_and_beside_a_tall_one_below() {
        let mut layout: PaneTree = three_anchors();
        layout.focused = 1;
        let wide = layout.pane(1).unwrap().rect;
        let right = layout.add_transient("right".to_string());
        let rect = layout.pane(right).unwrap().rect;
        assert_eq!(
            (rect.column, rect.row),
            (wide.column + wide.columns / 2, wide.row)
        );
        layout.focused = 0;
        let tall = layout.pane(0).unwrap().rect;
        let below = layout.add_transient("below".to_string());
        let rect = layout.pane(below).unwrap().rect;
        assert_eq!(
            (rect.column, rect.row),
            (tall.column, tall.row + tall.rows / 2)
        );
    }

    #[test]
    fn zoom_gives_one_pane_the_body_and_hides_the_rest() {
        let mut layout: PaneTree = three_anchors();
        layout.toggle_zoom(2);
        assert_eq!(layout.pane(2).unwrap().rect.columns, 100);
        assert_eq!(layout.visible().count(), 1);
        layout.toggle_zoom(2);
        assert_eq!(layout.visible().count(), 3);
    }

    #[test]
    fn the_boundary_between_chat_and_the_right_column_can_be_dragged() {
        let mut layout: PaneTree = three_anchors();
        let boundary = boundary_at(&layout, 50, 10).expect("the outline cells are a boundary");
        assert_eq!(boundary.axis, Axis::Horizontal);
        layout.drag_boundary(&boundary, 30, 10);
        assert_eq!(layout.pane(0).unwrap().rect.columns, 30);
        assert_eq!(layout.pane(1).unwrap().rect.column, 30);
        assert!(boundary_at(&layout, 25, 10).is_none());
    }

    #[test]
    fn swapping_two_panes_exchanges_their_rects_and_nothing_else() {
        let mut layout: PaneTree = three_anchors();
        let chat = layout.pane(0).unwrap().rect;
        let code = layout.pane(2).unwrap().rect;
        layout.apply_drop(0, Drop::Swap(2));
        assert_eq!(layout.pane(0).unwrap().rect, code);
        assert_eq!(layout.pane(2).unwrap().rect, chat);
        assert_eq!(layout.pane(0).unwrap().name, "chat");
        assert_eq!(layout.pane(2).unwrap().name, "code");
    }

    #[test]
    fn swapping_a_pane_with_itself_changes_nothing() {
        let mut layout: PaneTree = three_anchors();
        let rects: Vec<CellRect> = layout.panes.iter().map(|pane| pane.rect).collect();
        layout.apply_drop(1, Drop::Swap(1));
        let after: Vec<CellRect> = layout.panes.iter().map(|pane| pane.rect).collect();
        assert_eq!(after, rects);
    }

    #[test]
    fn the_middle_of_a_pane_swaps_and_its_edges_split() {
        let layout: PaneTree = three_anchors();
        let code = layout.pane(2).unwrap().rect;
        let middle = (code.column + code.columns / 2, code.row + code.rows / 2);
        assert_eq!(layout.drop_at(0, middle.0, middle.1), Some(Drop::Swap(2)));
        assert_eq!(
            layout.drop_at(0, code.column + 3, middle.1),
            Some(Drop::Split {
                target: 2,
                side: Side::Left
            })
        );
        assert_eq!(layout.drop_at(1, 0, 10), Some(Drop::Edge(Side::Left)));
        assert_eq!(layout.drop_at(0, code.column + 3, code.row + 3), None);
        assert_eq!(layout.drop_at(0, 20, 20), None);
    }

    #[test]
    fn splitting_a_pane_gives_the_dropped_pane_the_half_on_that_side() {
        let mut layout: PaneTree = three_anchors();
        let code = layout.pane(2).unwrap().rect;
        let drop = Drop::Split {
            target: 2,
            side: Side::Right,
        };
        layout.apply_drop(0, drop);
        let chat = layout.pane(0).unwrap().rect;
        assert_eq!(layout.pane(2).unwrap().rect.column, 0);
        assert!(chat.column > 0);
        assert_eq!(chat.row, layout.pane(2).unwrap().rect.row);
        assert!(chat.columns < code.columns * 2);
    }

    #[test]
    fn a_drop_on_the_window_edge_spans_that_side() {
        let mut layout: PaneTree = three_anchors();
        layout.apply_drop(2, Drop::Edge(Side::Left));
        let code = layout.pane(2).unwrap().rect;
        assert_eq!((code.column, code.row), (0, 0));
        assert_eq!(code.rows, 40);
        assert_eq!(code.columns, 33);
    }

    #[test]
    fn resizing_moves_the_nearest_divider_on_that_axis() {
        let mut layout: PaneTree = three_anchors();
        let chat = layout.pane(0).unwrap().rect.columns;
        layout.resize_toward(0, Direction::Right, 2);
        assert_eq!(layout.pane(0).unwrap().rect.columns, chat + 2);
        let terminal = layout.pane(1).unwrap().rect.rows;
        layout.resize_toward(2, Direction::Up, 2);
        assert_eq!(layout.pane(1).unwrap().rect.rows, terminal - 2);
    }

    #[test]
    fn showing_the_next_or_previous_tab_wraps_at_the_ends() {
        assert_eq!(stepped(0, 3, true), 1);
        assert_eq!(stepped(2, 3, true), 0);
        assert_eq!(stepped(0, 3, false), 2);
        assert_eq!(stepped(1, 3, false), 0);
        assert_eq!(stepped(0, 1, true), 0);
        assert_eq!(stepped(0, 0, false), 0);
    }

    #[test]
    fn a_tab_whose_client_exits_hands_the_pane_to_a_neighbour() {
        // shown is the middle of three and goes: the tab after it moves
        // into its index
        assert_eq!(shown_after_removal(1, 1, 2), 1);
        // shown is the last and goes: the one before it
        assert_eq!(shown_after_removal(2, 2, 2), 1);
        // a tab before the shown one goes: the shown one keeps showing
        assert_eq!(shown_after_removal(2, 0, 2), 1);
        // a tab after the shown one goes
        assert_eq!(shown_after_removal(0, 2, 2), 0);
        assert_eq!(shown_after_removal(0, 0, 0), 0);
    }

    #[test]
    fn a_pane_with_two_or_more_clients_gives_the_strip_its_top_row() {
        let rect = CellRect {
            column: 0,
            row: 0,
            columns: 20,
            rows: 10,
        };
        let one = client_area(rect, 1);
        assert_eq!(one, rect.inner());
        assert_eq!(client_area(rect, 0), one);
        let two = client_area(rect, 2);
        assert_eq!(two.row, one.row + 1);
        assert_eq!(two.rows, one.rows - 1);
        assert_eq!((two.column, two.columns), (one.column, one.columns));
        assert_eq!(client_area(rect, 3), two);
        let short = CellRect { rows: 3, ..rect };
        assert_eq!(client_area(short, 2), CellRect::EMPTY);
    }
    #[test]
    fn tab_labels_are_cut_to_the_longest_length_that_fits_every_pill() {
        let pills = tab_pills(0, 20, &[10, 3, 10]);
        assert_eq!(pills, [(0, 6), (7, 5), (13, 6)]);
        let (start, width) = pills[2];
        assert!(start + width <= 20);
    }

    #[test]
    fn tabs_too_many_for_a_pill_each_share_the_strip_in_equal_cells() {
        let pills = tab_pills(1, 10, &[5, 5, 5]);
        assert_eq!(pills, [(1, 3), (4, 3), (7, 4)]);
        assert_eq!(pills[2].0 + pills[2].1, 11);
    }

    #[test]
    fn a_floated_pane_is_centred_at_its_size_and_every_slot_stays_where_it_was() {
        let mut layout = three_anchors();
        let before: Vec<CellRect> = layout.panes.iter().map(|pane| pane.rect).collect();
        layout.float(1, 40, 20);
        let after: Vec<CellRect> = layout.panes.iter().map(|pane| pane.rect).collect();
        assert_eq!(after, before);
        let rect = CellRect {
            column: 30,
            row: 10,
            columns: 40,
            rows: 20,
        };
        assert_eq!(layout.float_rect(), Some((1, rect)));
        assert_eq!(layout.floating(), Some((1, 40, 20)));
        layout.float(2, 30, 10);
        assert_eq!(layout.floating(), Some((2, 30, 10)));
        layout.unfloat();
        assert_eq!(layout.floating(), None);
        assert_eq!(layout.float_rect(), None);
    }

    #[test]
    fn a_floated_size_is_cut_to_the_area() {
        let mut layout = three_anchors();
        layout.float(0, 500, 500);
        assert_eq!(layout.floating(), Some((0, 500, 500)));
        assert_eq!(layout.float_rect(), Some((0, AREA)));
        layout.float(0, 60, 30);
        layout.resize(CellRect {
            columns: 50,
            rows: 20,
            ..AREA
        });
        let (_, rect) = layout.float_rect().unwrap();
        assert_eq!((rect.columns, rect.rows), (50, 20));
    }

    #[test]
    fn a_float_cut_by_a_smaller_area_grows_back_to_the_size_asked_for_when_the_area_grows() {
        let mut layout = three_anchors();
        layout.resize(CellRect {
            columns: 50,
            rows: 20,
            ..AREA
        });
        layout.float(1, 60, 30);
        let (_, rect) = layout.float_rect().unwrap();
        assert_eq!((rect.columns, rect.rows), (50, 20));
        layout.resize(AREA);
        let (_, rect) = layout.float_rect().unwrap();
        assert_eq!((rect.columns, rect.rows), (60, 30));
        assert_eq!(layout.floating(), Some((1, 60, 30)));
    }

    #[test]
    fn removing_or_zooming_the_floated_pane_ends_the_float() {
        let mut layout = three_anchors();
        layout.float(2, 20, 10);
        layout.remove(2);
        assert_eq!(layout.floating(), None);
        layout.float(0, 20, 10);
        layout.toggle_zoom(0);
        assert_eq!(layout.floating(), None);
        assert_eq!(layout.zoom, Some(0));
    }

    #[test]
    fn floating_a_pane_ends_a_zoom_and_zooming_another_pane_hides_the_float() {
        let mut layout = three_anchors();
        layout.toggle_zoom(0);
        layout.float(1, 20, 10);
        assert_eq!(layout.zoom, None);
        layout.toggle_zoom(0);
        assert_eq!(layout.floating(), Some((1, 20, 10)));
        assert_eq!(layout.float_rect(), None);
    }

    #[test]
    fn a_restored_tree_floats_nothing() {
        let panes = vec![Pane::new(0, "chat".to_string())];
        let restored = PaneTree::restore(AREA, panes, Node::Leaf(0), 0, None);
        assert_eq!(restored.floating(), None);
    }

    #[test]
    fn the_neighbour_of_a_pane_is_never_the_floated_pane() {
        let mut layout = three_anchors();
        layout.focused = 2;
        assert_eq!(layout.neighbour(Direction::Up), Some(1));
        layout.float(1, 20, 10);
        assert_eq!(layout.neighbour(Direction::Up), Some(0));
        assert_eq!(layout.neighbour(Direction::Right), None);
    }

    #[test]
    fn a_pane_cannot_drop_on_the_floated_pane_or_its_slot() {
        let mut layout = three_anchors();
        assert!(layout.drop_at(0, 80, 5).is_some());
        layout.float(1, 40, 20);
        assert_eq!(layout.drop_at(0, 80, 5), None, "the slot");
        assert_eq!(layout.drop_at(2, 40, 15), None, "over the float");
        assert!(layout.drop_at(2, 25, 20).is_some());
    }
}
