use std::ffi::OsStr;
use std::fs;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use crate::theme::xdg_home;

/// The most lines the history keeps, as bash's default `HISTSIZE`.
const HISTORY: usize = 500;

/// What the picker remembers for every app that uses it: the last folder
/// and the history.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct Memory {
    pub folder: Option<PathBuf>,

    /// The lines run, oldest first.
    pub history: Vec<String>,
}

impl Memory {
    /// The memory file, `una/picker` in the user's state directory.
    pub(crate) fn path() -> Option<PathBuf> {
        Some(xdg_home("XDG_STATE_HOME", ".local/state")?.join("una/picker"))
    }

    /// The memory in the user's state directory, or an empty one.
    pub(crate) fn load() -> Memory {
        Memory::path().map_or_else(Memory::default, |path| Memory::read(&path))
    }

    /// Writes the memory to the user's state directory.
    pub(crate) fn save(&self) -> io::Result<()> {
        let path = Memory::path().ok_or_else(|| io::Error::other("no home folder"))?;
        self.write(&path)
    }

    /// The memory in the file at `path`, or an empty one when it is
    /// missing or unreadable.
    pub(crate) fn read(path: &Path) -> Memory {
        let mut memory = Memory::default();
        let Ok(bytes) = fs::read(path) else {
            return memory;
        };

        // the file holds one entry to a line, tagged by its first word,
        // with the history oldest first:
        //
        //     folder /home/jack/notes
        //     line cd work
        //     line ls *.pdf
        //
        // a line with any other tag, or history that is not UTF-8, is
        // skipped, so a bad file loses only its bad lines
        for line in bytes.split(|&byte| byte == b'\n') {
            if let Some(folder) = line.strip_prefix(b"folder ") {
                let folder = PathBuf::from(OsStr::from_bytes(folder));
                memory.folder = folder.is_absolute().then_some(folder);
            } else if let Some(text) = line.strip_prefix(b"line ")
                && let Ok(text) = std::str::from_utf8(text)
            {
                memory.history.push(text.to_string());
            }
        }
        let extra = memory.history.len().saturating_sub(HISTORY);
        memory.history.drain(..extra);
        memory
    }

    /// Writes the memory to `path`, through a file renamed into place so
    /// that a reader never sees half of it.
    pub(crate) fn write(&self, path: &Path) -> io::Result<()> {
        let mut bytes = Vec::new();
        if let Some(folder) = &self.folder
            && !folder.as_os_str().as_bytes().contains(&b'\n')
        {
            bytes.extend_from_slice(b"folder ");
            bytes.extend_from_slice(folder.as_os_str().as_bytes());
            bytes.push(b'\n');
        }
        for line in &self.history {
            bytes.extend_from_slice(b"line ");
            bytes.extend_from_slice(line.as_bytes());
            bytes.push(b'\n');
        }
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut temporary = path.as_os_str().to_owned();
        temporary.push(format!(".{}", std::process::id()));
        fs::write(&temporary, bytes)?;
        fs::rename(&temporary, path)
    }

    /// Adds `line` to the history, unless it is blank, holds a newline,
    /// or repeats the last line.
    pub(crate) fn remember(&mut self, line: &str) {
        if line.trim().is_empty()
            || line.contains('\n')
            || self.history.last().is_some_and(|last| last == line)
        {
            return;
        }
        self.history.push(line.to_string());
        let extra = self.history.len().saturating_sub(HISTORY);
        self.history.drain(..extra);
    }
}

/// Up and Down searching the history for lines that start with what was
/// typed, kept from one key to the next. Any other key ends it.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) struct Recall {
    typed: String,

    /// The history line shown, or `None` for the typed line.
    at: Option<usize>,
}

impl Recall {
    pub(crate) fn new(typed: &str) -> Recall {
        Recall {
            typed: typed.to_string(),
            at: None,
        }
    }

    /// Up: the next older line that starts with the typed text and
    /// differs from the line shown, or `None` when there is none.
    pub(crate) fn older<'a>(&mut self, history: &'a [String]) -> Option<&'a str> {
        let end = self.at.unwrap_or(history.len());
        let shown = self.at.map(|at| history[at].as_str());
        let found = (0..end).rev().find(|&i| self.fits(&history[i], shown))?;
        self.at = Some(found);
        Some(&history[found])
    }

    /// Down: the next newer line that starts with the typed text, then
    /// the typed text itself, or `None` when the typed line shows already.
    pub(crate) fn newer<'a>(&'a mut self, history: &'a [String]) -> Option<&'a str> {
        let at = self.at?;
        let shown = Some(history[at].as_str());
        match (at + 1..history.len()).find(|&i| self.fits(&history[i], shown)) {
            Some(found) => {
                self.at = Some(found);
                Some(&history[found])
            }
            None => {
                self.at = None;
                Some(&self.typed)
            }
        }
    }

    fn fits(&self, line: &str, shown: Option<&str>) -> bool {
        line.starts_with(&self.typed) && Some(line) != shown && line != self.typed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::tests::scratch_dir;

    fn lines(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| text.to_string()).collect()
    }

    #[test]
    fn the_memory_survives_a_write_and_a_read() {
        let path = scratch_dir("memory").join("state/una/picker");
        let memory = Memory {
            folder: Some(PathBuf::from("/home/jack/my notes")),
            history: lines(&["cd work", "ls *.pdf"]),
        };
        memory.write(&path).unwrap();
        assert_eq!(Memory::read(&path), memory);
    }

    #[test]
    fn a_missing_or_bad_file_gives_what_it_can() {
        let dir = scratch_dir("bad-memory");
        assert_eq!(Memory::read(&dir.join("missing")), Memory::default());
        let path = dir.join("picker");
        fs::write(
            &path,
            b"junk\nfolder relative\nline cd a\n\xff\xfe\nline \xff\n",
        )
        .unwrap();
        let memory = Memory::read(&path);
        assert_eq!(memory.folder, None);
        assert_eq!(memory.history, ["cd a"]);
    }

    #[test]
    fn remember_skips_blank_lines_and_repeats_and_keeps_the_newest() {
        let mut memory = Memory::default();
        memory.remember("cd a");
        memory.remember("cd a");
        memory.remember("  ");
        memory.remember("ls");
        assert_eq!(memory.history, ["cd a", "ls"]);
        for i in 0..HISTORY {
            memory.remember(&format!("cd {i}"));
        }
        assert_eq!(memory.history.len(), HISTORY);
        assert_eq!(memory.history[0], "cd 0");
    }

    #[test]
    fn up_and_down_search_the_history_for_what_is_typed() {
        let history = lines(&["cd a", "ls", "cd b", "cd b", "cd c"]);
        let mut recall = Recall::new("cd");
        assert_eq!(recall.older(&history), Some("cd c"));
        assert_eq!(recall.older(&history), Some("cd b"));

        // the repeated line is passed over
        assert_eq!(recall.older(&history), Some("cd a"));
        assert_eq!(recall.older(&history), None);
        assert_eq!(recall.newer(&history), Some("cd b"));
        assert_eq!(recall.newer(&history), Some("cd c"));
        assert_eq!(recall.newer(&history), Some("cd"));
        assert_eq!(recall.newer(&history), None);
    }

    #[test]
    fn an_empty_line_recalls_every_line() {
        let history = lines(&["cd a", "ls"]);
        let mut recall = Recall::new("");
        assert_eq!(recall.older(&history), Some("ls"));
        assert_eq!(recall.older(&history), Some("cd a"));
    }
}
