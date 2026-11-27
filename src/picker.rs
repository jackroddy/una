mod columns;
mod complete;
mod filter;
mod glob;
mod line;
mod memory;
mod path;
mod shell;

pub(crate) use columns::{AGE, Columns, SIZE, age_text, size_text};
pub(crate) use complete::{Complete, at, folder};
pub(crate) use filter::{Ls, Typed, header, visible};
pub(crate) use line::{Line, Mode};
pub(crate) use memory::{Memory, Recall};
pub(crate) use path::{ICON, NAME, SLOT, Slot, SlotKind, ancestors, collapsed, contents, slots};
pub(crate) use shell::{Confirm, Outcome, escape, parse, prompt_name, reply, run, shown, split};

use std::path::{Path, PathBuf};

/// What the picker chooses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PickMode {
    /// One file.
    Open,

    /// One file, or every file a glob matches.
    OpenMany,

    /// A file to write, new or to overwrite once confirmed.
    Save,
    Folder,
}

/// What `Ui::pick_file` asks for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PickFile<'a> {
    /// What the pick is for, such as "Open a PDF". The box does not show it.
    pub title: &'a str,
    pub mode: PickMode,

    /// The folder it opens in when its memory has none.
    pub start: &'a Path,

    /// The text the line starts with, such as a name to save as.
    pub line: &'a str,
}

/// How the picker was answered.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Picked {
    Chosen(Vec<PathBuf>),
    Cancelled,
}
