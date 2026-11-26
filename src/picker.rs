mod columns;
mod complete;
mod filter;
mod glob;
mod memory;
mod shell;
mod tree;

pub(crate) use columns::{Columns, date_text, size_text};
pub(crate) use complete::{At, Complete, Edit, at, folder};
pub(crate) use filter::{Ls, Sort, Typed, header, visible};
pub(crate) use glob::{is_glob, matches};
pub(crate) use memory::{Memory, Recall};
pub(crate) use shell::{
    Command, Confirm, Outcome, Target, Word, escape, parse, prompt_name, reply, resolve, run,
    shown, split,
};
pub(crate) use tree::{BORDER, ICON, Item, ItemKind, Node, NodeKind, ancestors, tree};

/// What the picker chooses.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PickMode {
    Open,
    OpenMany,
    Save,
    Folder,
}
