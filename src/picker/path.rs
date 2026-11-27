use std::ops::Range;
use std::path::{Path, PathBuf};

use crate::folder::Entry;
use crate::text::columns;

/// The cells a folder's icon and the space after it take.
pub(crate) const ICON: usize = 2;

/// The cells every slot of the open bar takes, and every list under one.
pub(crate) const SLOT: usize = 10;

/// The cells a name in a slot or a list takes before it is cut.
//
// a slot's last cell holds the `/` after it, and a list's
// last cell holds its scroll bar
pub(crate) const NAME: usize = SLOT - ICON - 1;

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
    let mut folders = vec![(label.to_string(), root)];
    for part in rest.components() {
        at.push(part);
        let name = part.as_os_str().to_string_lossy().into_owned();
        folders.push((name, at.clone()));
    }
    folders
}

/// The collapsed bar's text.
#[derive(Default, PartialEq, Eq, Debug)]
pub(crate) struct Collapsed {
    /// The path up to the current folder, in plain text.
    pub plain: String,

    /// The current folder's name, after `plain`, or nothing while the
    /// bar is scrolled back past it.
    pub current: String,

    /// How many folders the bar is scrolled back from the current one.
    pub back: usize,
}

/// The folders of `path` as text with `/` between them, no wider than
/// `width` where it can be. The folders just after the root drop out
/// first, as `…`. Scrolled `back`, the bar shows that many of them
/// again, and as many after them as fit.
pub(crate) fn collapsed(path: &[&str], width: usize, back: usize) -> Collapsed {
    let Some(last) = path.len().checked_sub(1) else {
        return Collapsed::default();
    };
    if last == 0 {
        return Collapsed {
            current: path[0].to_string(),
            ..Collapsed::default()
        };
    }
    let root = match path[0] {
        "/" => "/".to_string(),
        root => format!("{root}/"),
    };
    let text = |first: usize, end: usize| {
        let mut text = root.clone();
        if first > 1 {
            text.push_str("…/");
        }
        text.push_str(&path[first..=end].join("/"));
        if end < last {
            text.push_str("/…");
        }
        text
    };
    let fits = |first: usize, end: usize| columns(&text(first, end)) <= width;
    let hidden = (1..=last).find(|&first| fits(first, last)).unwrap_or(last) - 1;
    let back = back.min(hidden);
    let first = hidden + 1 - back;
    let end = (first..=last)
        .rev()
        .find(|&end| fits(first, end))
        .unwrap_or(first);
    let mut plain = text(first, end);
    let mut current = String::new();
    if end == last {
        plain.truncate(plain.len() - path[last].len());
        current = path[last].to_string();
    }
    Collapsed {
        plain,
        current,
        back,
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SlotKind {
    /// `~` or `/`, with no icon.
    Root,
    Folder,

    /// `…`, standing for the folders that do not fit.
    Hidden,
}

/// One slot of the open bar.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Slot {
    /// The slot's left edge, in cells from the bar's left.
    pub column: usize,
    pub kind: SlotKind,

    /// The folders of the path it stands for, as indices into the path:
    /// one, or the ones that drop out for `Hidden`.
    pub path: Range<usize>,
}

/// The slots of a path of `count` folders in a bar `width` cells wide:
/// the root, then the folders nearest the current one, with `…` after
/// the root once they do not all fit.
pub(crate) fn slots(count: usize, width: usize) -> Vec<Slot> {
    if count == 0 {
        return Vec::new();
    }
    let fit = (width / SLOT).max(1);
    let first = if count <= fit {
        1
    } else {
        count - fit.saturating_sub(2).max(1)
    };
    let mut parts = vec![(SlotKind::Root, 0..1)];
    if first > 1 {
        parts.push((SlotKind::Hidden, 1..first));
    }
    parts.extend((first..count).map(|i| (SlotKind::Folder, i..i + 1)));
    (parts.into_iter().enumerate())
        .map(|(i, (kind, path))| Slot {
            column: i * SLOT,
            kind,
            path,
        })
        .collect()
}

/// What a folder's list shows of `listing`: every entry but the hidden
/// ones, keeping `next`, the next folder on the path, even when hidden.
pub(crate) fn contents<'a>(listing: &'a [Entry], next: Option<&str>) -> Vec<&'a Entry> {
    (listing.iter())
        .filter(|entry| !entry.hidden || Some(entry.name.as_str()) == next)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::EntryKind;

    #[test]
    fn ancestors_start_at_home_or_at_the_root() {
        let home = Some(Path::new("/home/jack"));
        let folders = ancestors(Path::new("/home/jack/work/notes"), home);
        let names: Vec<&str> = folders.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["~", "work", "notes"]);
        assert_eq!(folders[1].1, Path::new("/home/jack/work"));
        let folders = ancestors(Path::new("/etc/x"), home);
        let names: Vec<&str> = folders.iter().map(|(name, _)| name.as_str()).collect();
        assert_eq!(names, ["/", "etc", "x"]);
        assert_eq!(ancestors(Path::new("/home/jack"), home).len(), 1);
    }

    const DEEP: [&str; 7] = ["~", "work", "projects", "una", "papers", "2026", "notes"];

    fn whole(collapsed: &Collapsed) -> String {
        format!("{}{}", collapsed.plain, collapsed.current)
    }

    #[test]
    fn the_collapsed_path_is_plain_text_with_the_current_folder_after_it() {
        let bar = collapsed(&DEEP, 80, 0);
        assert_eq!(bar.plain, "~/work/projects/una/papers/2026/");
        assert_eq!(bar.current, "notes");
        let bar = collapsed(&["/", "etc", "x"], 80, 0);
        assert_eq!((bar.plain.as_str(), bar.current.as_str()), ("/etc/", "x"));
    }

    #[test]
    fn the_root_alone_is_the_current_folder() {
        let bar = collapsed(&["~"], 80, 0);
        assert_eq!((bar.plain.as_str(), bar.current.as_str()), ("", "~"));
    }

    #[test]
    fn the_folders_after_the_root_drop_out_first_as_an_ellipsis() {
        // the whole path takes 37 cells
        assert_eq!(
            whole(&collapsed(&DEEP, 37, 0)),
            "~/work/projects/una/papers/2026/notes"
        );
        assert_eq!(
            whole(&collapsed(&DEEP, 36, 0)),
            "~/…/projects/una/papers/2026/notes"
        );
        assert_eq!(whole(&collapsed(&DEEP, 21, 0)), "~/…/papers/2026/notes");
    }

    #[test]
    fn each_step_back_shows_one_more_hidden_folder_and_stops_at_the_first() {
        let bar = collapsed(&DEEP, 21, 1);
        assert_eq!(whole(&bar), "~/…/una/papers/2026/…");
        assert_eq!(bar.current, "");
        let bar = collapsed(&DEEP, 21, 2);
        assert_eq!(whole(&bar), "~/…/projects/una/…");

        // 3 folders were hidden, so the bar goes no further back
        let bar = collapsed(&DEEP, 21, 9);
        assert_eq!(whole(&bar), "~/work/projects/una/…");
        assert_eq!(bar.back, 3);
    }

    #[test]
    fn a_path_that_fits_does_not_scroll() {
        assert_eq!(collapsed(&DEEP, 80, 4).back, 0);
    }

    #[test]
    fn every_slot_is_ten_cells_and_the_folders_that_do_not_fit_share_one() {
        let path = [
            "~", "work", "projects", "una", "papers", "2026", "archive", "old", "scans", "notes",
        ];
        let found = slots(path.len(), 80);
        let columns: Vec<usize> = found.iter().map(|slot| slot.column).collect();
        assert_eq!(columns, [0, 10, 20, 30, 40, 50, 60, 70]);
        assert_eq!(found[0].kind, SlotKind::Root);
        assert_eq!(found[1].kind, SlotKind::Hidden);
        assert_eq!(found[1].path, 1..4);
        assert_eq!(found[2].path, 4..5);
        assert_eq!(found[7].path, 9..10);

        let found = slots(3, 80);
        let kinds: Vec<SlotKind> = found.iter().map(|slot| slot.kind).collect();
        assert_eq!(kinds, [SlotKind::Root, SlotKind::Folder, SlotKind::Folder]);
    }

    #[test]
    fn a_list_leaves_out_hidden_names_but_the_next_folder_on_the_path() {
        let entry = |name: &str| Entry {
            name: name.to_string(),
            kind: EntryKind::Folder,
            size: None,
            modified: None,
            hidden: name.starts_with('.'),
        };
        let listing = [entry(".cache"), entry(".config"), entry("work")];
        let names = |next| {
            (contents(&listing, next).into_iter())
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(Some(".config")), [".config", "work"]);
        assert_eq!(names(None), ["work"]);
    }
}
