use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::folder::Entry;

/// The cells a folder's icon and the space after it take.
pub(crate) const ICON: usize = 2;

/// The cells every node takes: a folder's icon and up to 8 cells of its
/// name. At 80 columns, 6 nodes fit with the fewest cells of line.
pub(crate) const NODE: usize = 10;

/// The cells a name in a list may take before it is cut, so it ends
/// under its node's right edge.
pub(crate) const ITEM: usize = NODE - ICON;

/// The fewest cells of line between two nodes.
const MIN_LINE: usize = 3;

/// The cells between two columns of an expanded list.
const LIST_GAP: usize = 2;

/// How many of a folder's contents its list names.
pub(crate) const LISTED: usize = 3;

/// One node of the tree's row.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Node {
    /// The node's left edge, in cells from the row's left. It takes
    /// `NODE` cells.
    pub column: usize,

    /// The name in full, which the row cuts to fit.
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
        let list = if kind == NodeKind::Current {
            Vec::new()
        } else {
            let listing = listings.get(i).copied().unwrap_or(&[]);
            list(listing, path[i + 1], LISTED)
        };
        Node {
            column: 0,
            text: path[i].to_string(),
            kind,
            path: i..i + 1,
            list,
        }
    };
    if last == 0 {
        return vec![node(0, NodeKind::Current)];
    }

    // the root and the current folder always show, and the folders
    // nearest the current one fill the rest, with `… (N)` taking one
    // node's room once they do not all fit
    let fit = (width + MIN_LINE) / (NODE + MIN_LINE);
    let first = if last < fit {
        1
    } else {
        last - fit.saturating_sub(3).min(last - 1)
    };
    let mut nodes = vec![node(0, NodeKind::Root)];
    if first > 1 {
        let hidden = 1..first;
        nodes.push(Node {
            column: 0,
            text: format!("… ({})", hidden.len()),
            kind: NodeKind::Collapsed,
            path: hidden,
            list: Vec::new(),
        });
    }
    nodes.extend((first..last).map(|i| node(i, NodeKind::Folder)));
    nodes.push(node(last, NodeKind::Current));
    place(&mut nodes, width);
    nodes
}

/// Sets each node's column, sharing the cells the nodes and the shortest
/// lines leave over between the lines, so the last node ends at `width`.
fn place(nodes: &mut [Node], width: usize) {
    let gaps = nodes.len() - 1;
    let minimum = nodes.len() * NODE + gaps * MIN_LINE;
    let spare = width.saturating_sub(minimum);
    for (i, node) in nodes.iter_mut().enumerate() {
        node.column = i * (NODE + MIN_LINE) + spare * i / gaps.max(1);
        for item in &mut node.list {
            item.column = node.column + ICON;
        }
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
/// `width` in columns `ITEM` cells wide, each with its row, as a list shows once its `(+N)` is
/// clicked. A last `(+N)` counts the items that do not fit.
pub(crate) fn spread(
    mut items: Vec<Item>,
    column: usize,
    rows: usize,
    width: usize,
) -> Vec<(Item, usize)> {
    let rows = rows.max(1);
    let step = ITEM + LIST_GAP;
    let across = ((width.saturating_sub(column) + LIST_GAP) / step).max(1);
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

    fn columns_of(nodes: &[Node]) -> Vec<usize> {
        nodes.iter().map(|node| node.column).collect()
    }

    fn texts_of(nodes: &[Node]) -> Vec<&str> {
        nodes.iter().map(|node| node.text.as_str()).collect()
    }

    #[test]
    fn the_root_is_pinned_left_and_the_current_folder_right() {
        let nodes = tree(&["~", "work", "notes"], &[], 40);
        assert_eq!(nodes.len(), 3);
        assert_eq!(nodes[0].column, 0);
        assert_eq!(nodes[0].kind, NodeKind::Root);
        assert_eq!(nodes[2].kind, NodeKind::Current);
        assert_eq!(nodes[2].column + NODE, 40);
    }

    #[test]
    fn every_node_takes_the_same_cells_whatever_its_name() {
        let nodes = tree(&["~", "a", "a-very-long-folder-name", "notes"], &[], 80);
        assert_eq!(texts_of(&nodes)[2], "a-very-long-folder-name");

        // 4 nodes of 10 and 3 lines of 3 leave 31 cells, shared out
        assert_eq!(columns_of(&nodes), [0, 23, 46, 70]);
    }

    #[test]
    fn the_spare_cells_are_shared_between_the_lines() {
        // 3 nodes and 2 lines take 36 of 40, so each line gets 2 more
        let nodes = tree(&["~", "work", "notes"], &[], 40);
        assert_eq!(columns_of(&nodes), [0, 15, 30]);
    }

    #[test]
    fn folders_collapse_next_to_the_root_as_soon_as_the_nodes_do_not_fit() {
        let path = ["~", "a", "b", "c", "d", "here"];

        // 6 nodes need 75 cells
        assert_eq!(tree(&path, &[], 75).len(), 6);
        let nodes = tree(&path, &[], 74);
        assert_eq!(texts_of(&nodes), ["~", "… (2)", "c", "d", "here"]);
        assert_eq!(nodes[1].kind, NodeKind::Collapsed);
        assert_eq!(nodes[1].path, 1..3);
        assert_eq!(nodes[4].column + NODE, 74);

        let nodes = tree(&path, &[], 30);
        assert_eq!(texts_of(&nodes), ["~", "… (4)", "here"]);
    }

    #[test]
    fn each_line_keeps_at_least_three_cells() {
        let nodes = tree(&["~", "a", "b", "c"], &[], 0);
        for pair in nodes.windows(2) {
            assert!(pair[1].column >= pair[0].column + NODE + MIN_LINE);
        }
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
        let spread = spread(items, 2, 3, 32);
        let placed: Vec<(&str, usize, usize)> = (spread.iter())
            .map(|(item, row)| (item.text.as_str(), item.column, *row))
            .collect();
        assert_eq!(
            placed,
            [
                ("f0", 2, 0),
                ("f1", 2, 1),
                ("f2", 2, 2),
                ("f3", 12, 0),
                ("f4", 12, 1),
                ("f5", 12, 2),
                ("f6", 22, 0),
                ("f7", 22, 1),
                ("(+2)", 22, 2),
            ]
        );
    }

    #[test]
    fn the_root_alone_is_the_current_folder() {
        let nodes = tree(&["~"], &[], 40);
        assert_eq!(nodes.len(), 1);
        assert_eq!(nodes[0].kind, NodeKind::Current);
    }
}
