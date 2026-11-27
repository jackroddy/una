use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::folder::Entry;
use crate::text::columns;

/// The cells a folder's icon and the space after it take.
pub(crate) const ICON: usize = 2;

/// The cells the current folder's border and the collapsed node's box
/// take on each side.
pub(crate) const BORDER: usize = 1;

/// The fewest cells of line between two nodes.
const MIN_LINE: usize = 3;

/// The fewest cells between a list's end and the next node.
const LIST_GAP: usize = 1;

/// How many of a folder's contents its list names.
pub(crate) const LISTED: usize = 3;

/// One node of the tree's row.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Node {
    /// The node's left edge, in cells from the row's left.
    pub column: usize,

    /// The cells it takes, with its icon, border or box.
    pub width: usize,
    pub text: String,
    pub kind: NodeKind,

    /// The folders of the path it stands for, as indices into the path:
    /// one, or the hidden ones for `Collapsed`.
    pub path: Range<usize>,

    /// The folder's contents, on the rows under it.
    pub list: Vec<Item>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum NodeKind {
    /// `~` or `/`, with no icon.
    Root,
    Folder,

    /// The current folder, with an icon and a border, or with no icon
    /// when it is the root.
    Current,

    /// `… (N)`, in a box, standing for the folders that do not fit.
    Collapsed,
}

/// One line of a folder's list.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Item {
    /// Where the text starts, under the node's name, with the list's
    /// line running down the node's first cell.
    pub column: usize,
    pub text: String,
    pub kind: ItemKind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum ItemKind {
    Folder,
    File,

    /// `(+N)`, counting the contents left out.
    More,
}

/// The folders from the root, `~` when `path` is under `home` or `/`
/// otherwise, down to `path`: each one's name and its path.
pub(crate) fn ancestors(path: &Path, home: Option<&Path>) -> Vec<(String, PathBuf)> {
    let under_home = home.and_then(|home| Some((home, path.strip_prefix(home).ok()?)));
    let (root, label, rest) = match under_home {
        Some((home, rest)) => (home.to_path_buf(), "~", rest),
        None => (
            PathBuf::from("/"),
            "/",
            path.strip_prefix("/").unwrap_or(path),
        ),
    };
    let mut at = root.clone();
    let mut nodes = vec![(label.to_string(), root)];
    for part in rest.components() {
        at.push(part);
        let name = part.as_os_str().to_string_lossy().into_owned();
        nodes.push((name, at.clone()));
    }
    nodes
}

/// Lays out the tree in a row `width` cells wide, for the folders of
/// `path` from the root down to the current folder. `listings[i]` holds
/// the entries of `path[i]`, or nothing while it is being listed.
pub(crate) fn tree(path: &[&str], listings: &[&[Entry]], width: usize) -> Vec<Node> {
    let Some(last) = path.len().checked_sub(1) else {
        return Vec::new();
    };
    let node = |i: usize, kind: NodeKind| {
        let name_width = columns(path[i]);
        let width = match (kind, i) {
            (NodeKind::Current, 0) => name_width + 2 * BORDER,
            (NodeKind::Current, _) => ICON + name_width + 2 * BORDER,
            (NodeKind::Root, _) => name_width,
            _ => ICON + name_width,
        };
        let list = if kind == NodeKind::Current {
            Vec::new()
        } else {
            let listing = listings.get(i).copied().unwrap_or(&[]);
            list(listing, path[i + 1], LISTED)
        };
        Node {
            column: 0,
            width,
            text: path[i].to_string(),
            kind,
            path: i..i + 1,
            list,
        }
    };
    if last == 0 {
        return vec![node(0, NodeKind::Current)];
    }

    let root = node(0, NodeKind::Root);
    let current = node(last, NodeKind::Current);
    let mut used = span(&root) + current.width;
    let mut shown = Vec::new();
    let mut first = last;
    for i in (1..last).rev() {
        let folder = node(i, NodeKind::Folder);
        let collapsed = if i > 1 { span(&collapsed(1..i)) } else { 0 };
        if used + span(&folder) + collapsed > width {
            break;
        }
        used += span(&folder);
        shown.push(folder);
        first = i;
    }

    let mut nodes = vec![root];
    if first > 1 {
        nodes.push(collapsed(1..first));
    }
    nodes.extend(shown.into_iter().rev());
    nodes.push(current);
    place(&mut nodes, width);
    nodes
}

/// Sets each node's column, sharing the cells the minimum spans leave
/// over between the lines, so the last node ends at `width`.
fn place(nodes: &mut [Node], width: usize) {
    let spans: Vec<usize> = nodes[..nodes.len() - 1].iter().map(span).collect();
    let minimum = spans.iter().sum::<usize>() + nodes[nodes.len() - 1].width;
    let spare = width.saturating_sub(minimum);
    let gaps = spans.len();
    let mut start = 0;
    for (i, node) in nodes.iter_mut().enumerate() {
        node.column = start + spare * i / gaps.max(1);
        for item in &mut node.list {
            item.column = node.column + ICON;
        }
        start += spans.get(i).copied().unwrap_or(0);
    }
}

/// The fewest cells from a node's left edge to the next node's: room for
/// its line, and for its list to end before the next node.
fn span(node: &Node) -> usize {
    let list = (node.list.iter())
        .map(|item| ICON + columns(&item.text))
        .max()
        .unwrap_or(0);
    (node.width + MIN_LINE).max(list + LIST_GAP)
}

fn collapsed(hidden: Range<usize>) -> Node {
    let text = format!("… ({})", hidden.len());
    Node {
        column: 0,
        width: columns(&text) + 2 * BORDER,
        text,
        kind: NodeKind::Collapsed,
        path: hidden,
        list: Vec::new(),
    }
}

/// Up to `most` of a folder's contents, leaving out `next`, the next
/// folder on the path, and hidden names, then `(+N)` counting the rest.
pub(crate) fn list(listing: &[Entry], next: &str, most: usize) -> Vec<Item> {
    let mut shown = (listing.iter()).filter(|entry| !entry.hidden && entry.name != next);

    // the listing comes folders first, so files fill in only after them
    let mut items: Vec<Item> = (shown.by_ref().take(most))
        .map(|entry| match entry.is_folder() {
            true => (format!("{}/", entry.name), ItemKind::Folder),
            false => (entry.name.clone(), ItemKind::File),
        })
        .map(|(text, kind)| Item {
            column: 0,
            text,
            kind,
        })
        .collect();
    let rest = shown.count();
    if rest > 0 {
        items.push(Item {
            column: 0,
            text: format!("(+{rest})"),
            kind: ItemKind::More,
        });
    }
    items
}

/// `items` laid out from `column` down `rows` rows, then across to
/// `width`, each with its row, as a list shows once its `(+N)` is
/// clicked. A last `(+N)` counts the items that do not fit.
pub(crate) fn spread(
    mut items: Vec<Item>,
    column: usize,
    rows: usize,
    width: usize,
) -> Vec<(Item, usize)> {
    let rows = rows.max(1);
    let widest = |items: &[Item]| (items.iter()).map(|item| columns(&item.text)).max();
    let step = widest(&items).unwrap_or(0) + LIST_GAP + 1;
    let across = ((width.saturating_sub(column) + LIST_GAP + 1) / step).max(1);
    if items.len() > across * rows {
        let rest = items.len() - (across * rows - 1);
        items.truncate(across * rows - 1);
        items.push(Item {
            column: 0,
            text: format!("(+{rest})"),
            kind: ItemKind::More,
        });
    }
    (items.into_iter().enumerate())
        .map(|(i, item)| {
            let item = Item {
                column: column + i / rows * step,
                ..item
            };
            (item, i % rows)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::EntryKind;

    fn folder(name: &str) -> Entry {
        Entry {
            name: name.to_string(),
            kind: EntryKind::Folder,
            size: None,
            modified: None,
            hidden: name.starts_with('.'),
        }
    }

    fn file(name: &str) -> Entry {
        Entry {
            kind: EntryKind::File,
            ..folder(name)
        }
    }

    fn texts(node: &Node) -> Vec<&str> {
        node.list.iter().map(|item| item.text.as_str()).collect()
    }

    #[test]
    fn ancestors_start_at_home_or_at_the_root() {
        let home = Some(Path::new("/home/jack"));
        let nodes = ancestors(Path::new("/home/jack/work/notes"), home);
        let names: Vec<&str> = nodes.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["~", "work", "notes"]);
        assert_eq!(nodes[1].1, Path::new("/home/jack/work"));
        let nodes = ancestors(Path::new("/etc/x"), home);
        let names: Vec<&str> = nodes.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["/", "etc", "x"]);
        assert_eq!(ancestors(Path::new("/home/jack"), home).len(), 1);
    }

    #[test]
    fn a_list_names_three_contents_folders_first_and_counts_the_rest() {
        let listing = [
            folder("a"),
            folder("next"),
            folder("b"),
            file(".hidden"),
            file("c.txt"),
            file("d.txt"),
        ];
        let nodes = tree(&["~", "next", "here"], &[&listing], 80);
        assert_eq!(texts(&nodes[0]), ["a/", "b/", "c.txt", "(+1)"]);
        let kinds: Vec<ItemKind> = nodes[0].list.iter().map(|item| item.kind).collect();
        assert_eq!(
            kinds,
            [
                ItemKind::Folder,
                ItemKind::Folder,
                ItemKind::File,
                ItemKind::More
            ]
        );
        assert_eq!(nodes[0].list[0].column, ICON);
        assert!(nodes[2].list.is_empty());
    }

    #[test]
    fn the_root_is_pinned_left_and_the_current_folder_right() {
        let nodes = tree(&["~", "work", "notes"], &[], 40);
        assert_eq!(nodes.len(), 3);
        assert_eq!(nodes[0].column, 0);
        assert_eq!(nodes[0].kind, NodeKind::Root);
        assert_eq!(nodes[2].kind, NodeKind::Current);
        assert_eq!(nodes[2].width, ICON + 5 + 2 * BORDER);
        assert_eq!(nodes[2].column + nodes[2].width, 40);
    }

    #[test]
    fn the_spare_cells_are_shared_between_the_lines() {
        // spans: ~ 4, work 9; notes 9 wide; 22 used of 32, so 5 more a line
        let nodes = tree(&["~", "work", "notes"], &[], 32);
        let columns: Vec<usize> = nodes.iter().map(|node| node.column).collect();
        assert_eq!(columns, [0, 9, 23]);
    }

    #[test]
    fn ancestors_that_do_not_fit_collapse_next_to_the_root() {
        let path = ["~", "a", "b", "c", "d", "here"];

        // ~ 4, … (3) 10, d 6, here 8: 28; c would need 6 more
        let nodes = tree(&path, &[], 30);
        let texts: Vec<&str> = nodes.iter().map(|node| node.text.as_str()).collect();
        assert_eq!(texts, ["~", "… (3)", "d", "here"]);
        assert_eq!(nodes[1].kind, NodeKind::Collapsed);
        assert_eq!(nodes[1].path, 1..4);
        assert_eq!(nodes[3].column + nodes[3].width, 30);

        let nodes = tree(&path, &[], 100);
        assert_eq!(nodes.len(), 6);
        assert!(nodes.iter().all(|node| node.kind != NodeKind::Collapsed));
    }

    #[test]
    fn each_line_keeps_at_least_three_cells() {
        let nodes = tree(&["~", "a", "b", "c"], &[], 0);
        for pair in nodes.windows(2) {
            assert!(pair[1].column >= pair[0].column + pair[0].width + MIN_LINE);
        }
    }

    #[test]
    fn a_folder_joins_only_if_its_list_ends_before_the_next_folder() {
        let wide = [file("a-very-long-file-name.txt")];
        let listings: [&[Entry]; 3] = [&[], &[], &wide];

        // b's list takes 2 + 25 + 1 cells, more than its own 3 + 3
        let nodes = tree(&["~", "a", "b", "c"], &listings, 30);
        let texts: Vec<&str> = nodes.iter().map(|node| node.text.as_str()).collect();
        assert_eq!(texts, ["~", "… (2)", "c"]);

        let nodes = tree(&["~", "a", "b", "c"], &listings, 50);
        let b = &nodes[2];
        let list_end = b.list[0].column + columns(&b.list[0].text);
        assert!(list_end < nodes[3].column);
    }

    #[test]
    fn a_spread_list_goes_down_then_across_and_counts_what_does_not_fit() {
        let items: Vec<Item> = (0..10)
            .map(|i| Item {
                column: 0,
                text: format!("f{i}"),
                kind: ItemKind::File,
            })
            .collect();
        let spread = spread(items, 2, 3, 14);
        let placed: Vec<(&str, usize, usize)> = (spread.iter())
            .map(|(item, row)| (item.text.as_str(), item.column, *row))
            .collect();
        assert_eq!(
            placed,
            [
                ("f0", 2, 0),
                ("f1", 2, 1),
                ("f2", 2, 2),
                ("f3", 6, 0),
                ("f4", 6, 1),
                ("f5", 6, 2),
                ("f6", 10, 0),
                ("f7", 10, 1),
                ("(+2)", 10, 2),
            ]
        );
    }

    #[test]
    fn the_root_alone_is_the_current_folder() {
        let nodes = tree(&["~"], &[], 40);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].kind, NodeKind::Current);
        assert_eq!(nodes[0].width, 1 + 2 * BORDER);
    }
}
