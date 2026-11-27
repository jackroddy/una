use std::cmp::Ordering;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::app::Waker;

/// How long the worker gathers entries before it sends them and wakes
/// the window.
const BATCH: Duration = Duration::from_millis(50);

/// One directory's entries, listed on a worker thread.
pub struct Folder {
    path: PathBuf,
    entries: Vec<Entry>,
    error: Option<io::Error>,

    /// The worker's channel, until the worker has finished.
    listing: Option<Receiver<Found>>,
}

/// One name in a folder.
#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    pub name: String,
    pub kind: EntryKind,

    /// Bytes, for a file.
    pub size: Option<u64>,
    pub modified: Option<SystemTime>,
    pub hidden: bool,
}

/// What an entry names.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum EntryKind {
    File,
    Folder,

    /// A link, with what it points to, or `None` when the target is missing.
    Link(Option<Box<EntryKind>>),
}

/// What the worker sends the window.
enum Found {
    Entries(Vec<Entry>),
    Error(io::Error),
}

impl Entry {
    /// A folder, or a link to one.
    pub(crate) fn is_folder(&self) -> bool {
        match &self.kind {
            EntryKind::Folder => true,
            EntryKind::Link(Some(target)) => **target == EntryKind::Folder,
            _ => false,
        }
    }
}

impl Folder {
    /// Starts listing `path` on a worker thread, which wakes the window
    /// as entries come in and when it is done.
    pub fn open(path: &Path, waker: Waker) -> Folder {
        let (send, receive) = mpsc::channel();
        let owned = path.to_path_buf();
        let worker = thread::Builder::new()
            .name("una-folder".into())
            .spawn(move || {
                list(&owned, &send, &|| waker.wake());
                drop(send);
                waker.wake();
            });
        let mut folder = Folder {
            path: path.to_path_buf(),
            entries: Vec::new(),
            error: None,
            listing: Some(receive),
        };
        if let Err(error) = worker {
            folder.error = Some(error);
            folder.listing = None;
        }
        folder
    }

    /// Lists `path` on this thread, and returns once it is done.
    pub(crate) fn list_now(path: &Path) -> Folder {
        let (send, receive) = mpsc::channel();
        list(path, &send, &|| {});
        drop(send);
        let mut folder = Folder {
            path: path.to_path_buf(),
            entries: Vec::new(),
            error: None,
            listing: Some(receive),
        };
        folder.update();
        folder
    }

    /// Takes in what the worker found since the last call, and says
    /// whether anything changed.
    pub fn update(&mut self) -> bool {
        let Some(listing) = &self.listing else {
            return false;
        };
        let mut changed = false;
        let mut finished = false;
        loop {
            match listing.try_recv() {
                Ok(Found::Entries(entries)) => {
                    changed |= !entries.is_empty();
                    self.entries.extend(entries);
                }
                Ok(Found::Error(error)) => {
                    self.error = Some(error);
                    changed = true;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if finished {
            self.listing = None;
        }
        if changed {
            self.entries.sort_by(order);
        }
        changed || finished
    }

    /// The entries listed so far, folders first, then names in natural order.
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// The error that stopped the listing, such as a folder una may not read.
    pub fn error(&self) -> Option<&io::Error> {
        self.error.as_ref()
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The worker is still listing.
    pub fn is_listing(&self) -> bool {
        self.listing.is_some()
    }
}

/// Reads `path` and sends its entries in batches, calling `wake` after
/// each batch but the last.
fn list(path: &Path, send: &Sender<Found>, wake: &dyn Fn()) {
    let read = match fs::read_dir(path) {
        Ok(read) => read,
        Err(error) => {
            let _ = send.send(Found::Error(error));
            return;
        }
    };
    let mut batch = Vec::new();
    let mut since = Instant::now();
    for item in read {
        match item {
            Ok(item) => batch.extend(entry(&item)),
            Err(error) => {
                let _ = send.send(Found::Error(error));
                break;
            }
        }
        if since.elapsed() >= BATCH {
            if send
                .send(Found::Entries(std::mem::take(&mut batch)))
                .is_err()
            {
                return;
            }
            wake();
            since = Instant::now();
        }
    }
    let _ = send.send(Found::Entries(batch));
}

/// The entry for `item`, or `None` when it vanished while being read.
fn entry(item: &fs::DirEntry) -> Option<Entry> {
    let name = item.file_name().to_string_lossy().into_owned();
    let file_type = item.file_type().ok()?;
    let (kind, metadata) = if file_type.is_symlink() {
        match fs::metadata(item.path()) {
            Ok(target) => (
                EntryKind::Link(Some(Box::new(kind_of(target.is_dir())))),
                Some(target),
            ),
            Err(_) => (EntryKind::Link(None), item.metadata().ok()),
        }
    } else {
        (kind_of(file_type.is_dir()), item.metadata().ok())
    };
    let size = (metadata.as_ref())
        .filter(|metadata| metadata.is_file())
        .map(|metadata| metadata.len());
    let modified = metadata.and_then(|metadata| metadata.modified().ok());
    Some(Entry {
        hidden: name.starts_with('.'),
        name,
        kind,
        size,
        modified,
    })
}

fn kind_of(is_dir: bool) -> EntryKind {
    if is_dir {
        EntryKind::Folder
    } else {
        EntryKind::File
    }
}

fn order(a: &Entry, b: &Entry) -> Ordering {
    (b.is_folder().cmp(&a.is_folder())).then_with(|| natural(&a.name, &b.name))
}

/// Compares names ignoring letter case, with runs of digits compared as
/// numbers, so "file2" comes before "file10".
pub(crate) fn natural(a: &str, b: &str) -> Ordering {
    let mut left = a.chars().peekable();
    let mut right = b.chars().peekable();
    loop {
        let order = match (left.peek(), right.peek()) {
            (None, None) => break,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                number(&digits(&mut left), &digits(&mut right))
            }
            (Some(&x), Some(&y)) => {
                left.next();
                right.next();
                x.to_lowercase().cmp(y.to_lowercase())
            }
        };
        if order != Ordering::Equal {
            return order;
        }
    }

    // names equal but for case or leading zeros still need one order
    a.cmp(b)
}

fn digits(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut run = String::new();
    while let Some(digit) = chars.next_if(char::is_ascii_digit) {
        run.push(digit);
    }
    run
}

fn number(a: &str, b: &str) -> Ordering {
    let a = a.trim_start_matches('0');
    let b = b.trim_start_matches('0');
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A new empty directory under the OS temp directory.
    pub(crate) fn scratch_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("una-folder-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(folder: &Folder) -> Vec<&str> {
        folder
            .entries()
            .iter()
            .map(|entry| entry.name.as_str())
            .collect()
    }

    #[test]
    fn natural_order_puts_file2_before_file10_and_ignores_case() {
        let mut names = vec!["file10", "File2", "file1", "b", "A"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["A", "b", "file1", "File2", "file10"]);
    }

    #[test]
    fn a_listing_puts_folders_first_then_names_in_natural_order() {
        let dir = scratch_dir("order");
        for name in ["b.txt", "a10.txt", "a9.txt"] {
            fs::write(dir.join(name), "").unwrap();
        }
        fs::create_dir(dir.join("zeta")).unwrap();
        fs::create_dir(dir.join("Alpha")).unwrap();
        let folder = Folder::list_now(&dir);
        assert_eq!(
            names(&folder),
            ["Alpha", "zeta", "a9.txt", "a10.txt", "b.txt"]
        );
        assert!(folder.error().is_none());
        assert!(!folder.is_listing());
    }

    #[test]
    fn a_name_starting_with_a_dot_is_hidden() {
        let dir = scratch_dir("hidden");
        fs::write(dir.join(".secret"), "").unwrap();
        fs::write(dir.join("open"), "abc").unwrap();
        let folder = Folder::list_now(&dir);
        let hidden: Vec<bool> = folder.entries().iter().map(|e| e.hidden).collect();
        assert_eq!(names(&folder), [".secret", "open"]);
        assert_eq!(hidden, [true, false]);
        assert_eq!(folder.entries()[1].size, Some(3));
    }

    #[test]
    fn links_carry_their_targets_kind_or_none_when_the_target_is_missing() {
        let dir = scratch_dir("links");
        fs::create_dir(dir.join("real")).unwrap();
        fs::write(dir.join("file"), "").unwrap();
        std::os::unix::fs::symlink(dir.join("real"), dir.join("to-folder")).unwrap();
        std::os::unix::fs::symlink(dir.join("file"), dir.join("to-file")).unwrap();
        std::os::unix::fs::symlink(dir.join("gone"), dir.join("dangling")).unwrap();
        let folder = Folder::list_now(&dir);
        let kind = |name: &str| {
            let entry = folder.entries().iter().find(|e| e.name == name).unwrap();
            entry.kind.clone()
        };
        let link = |kind| EntryKind::Link(Some(Box::new(kind)));
        assert_eq!(kind("to-folder"), link(EntryKind::Folder));
        assert_eq!(kind("to-file"), link(EntryKind::File));
        assert_eq!(kind("dangling"), EntryKind::Link(None));
        assert_eq!(names(&folder)[..2], ["real", "to-folder"]);
    }

    #[test]
    fn a_folder_una_may_not_read_gives_an_error_and_no_entries() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch_dir("locked");
        let locked = dir.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::write(locked.join("inside"), "").unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();

        // root reads it regardless, which leaves nothing to test
        if fs::read_dir(&locked).is_ok() {
            return;
        }
        let folder = Folder::list_now(&locked);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        let error = folder.error().unwrap();
        assert_eq!(error.kind(), io::ErrorKind::PermissionDenied);
        assert!(folder.entries().is_empty());
    }

    #[test]
    fn a_listing_on_a_worker_thread_ends_with_every_entry() {
        let dir = scratch_dir("worker");
        fs::write(dir.join("a"), "").unwrap();
        let waker = crate::app::test_waker();
        let mut folder = Folder::open(&dir, waker);
        while folder.is_listing() {
            folder.update();
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(names(&folder), ["a"]);
        assert!(!folder.update());
    }
}
