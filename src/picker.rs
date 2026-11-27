mod columns;
mod complete;
mod filter;
mod glob;
mod line;
mod memory;
mod shell;
mod tree;

pub(crate) use columns::{AGE, Columns, SIZE, age_text, size_text};
pub(crate) use complete::{Complete, at, folder};
pub(crate) use filter::{Ls, Typed, header, visible};
pub(crate) use line::{Line, Mode};
pub(crate) use memory::{Memory, Recall};
pub(crate) use shell::{Confirm, Outcome, escape, parse, prompt_name, reply, run, shown, split};
pub(crate) use tree::{
    ICON, ITEM, Item, ItemKind, LISTED, NODE, Node, NodeKind, ancestors, list, spread, tree,
};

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

    /// A pattern the picker starts with, such as `*.pdf`, or none.
    pub pattern: Option<&'a str>,

    /// The text the line starts with, such as a name to save as.
    pub line: &'a str,
}

/// How the picker was answered.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Picked {
    Chosen(Vec<PathBuf>),
    Cancelled,
}
