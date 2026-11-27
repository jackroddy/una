use super::complete::at;
use super::glob;
use crate::folder::Entry;

/// How the entries show, as the last `ls` set it.
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub(crate) struct Ls {
    /// `-a`: hidden names show.
    pub hidden: bool,

    /// `-l`: one entry to a line, with its size and date.
    pub long: bool,
    pub sort: Sort,

    /// Globs a name must match one of, or none to show every name.
    pub patterns: Vec<String>,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Sort {
    #[default]
    Name,

    /// `-t`: newest first.
    Time,

    /// `-S`: largest first.
    Size,
}

/// What the word being typed keeps of the entries.
#[derive(Clone, PartialEq, Eq, Debug)]
pub(crate) enum Typed {
    Nothing,

    /// Names starting with this, ignoring letter case.
    Prefix(String),

    /// Names matching this glob.
    Glob(String),
}

const COMMANDS: [&str; 3] = ["cd", "ls", "touch"];

impl Typed {
    /// The filter the word at `caret` sets on the folder it points into:
    /// its part after its last `/`. A flag, and a command name typed in
    /// full, set none.
    pub(crate) fn at(line: &str, caret: usize) -> Typed {
        let at = at(line, caret);
        let last = |text: &str| text.rfind('/').map_or(0, |i| i + 1);
        let whole = &at.word.text;
        let name = &whole[last(whole)..];
        let pattern = &at.word.pattern[last(&at.word.pattern)..];
        if name.is_empty()
            || whole.starts_with('-')
            || (at.index == 0 && COMMANDS.contains(&whole.as_str()))
        {
            Typed::Nothing
        } else if glob::is_glob(pattern) {
            Typed::Glob(pattern.to_string())
        } else {
            Typed::Prefix(name.to_string())
        }
    }

    fn keeps(&self, name: &str) -> bool {
        match self {
            Typed::Nothing => true,
            Typed::Prefix(prefix) => glob::starts_with_ignore_case(name, prefix),
            Typed::Glob(pattern) => glob::matches(pattern, name),
        }
    }

    fn shows_hidden(&self) -> bool {
        match self {
            Typed::Nothing => false,
            Typed::Prefix(text) | Typed::Glob(text) => text.starts_with('.'),
        }
    }
}

/// The indices of the entries that pass `ls` and `typed`, in the order
/// `ls` sorts them.
pub(crate) fn visible(entries: &[Entry], ls: &Ls, typed: &Typed) -> Vec<usize> {
    let hidden = ls.hidden || typed.shows_hidden();
    let mut shown: Vec<usize> = (0..entries.len())
        .filter(|&i| {
            let name = &entries[i].name;

            // a pattern decides on a hidden name itself, as only a
            // pattern starting with `.` matches one
            (hidden || !entries[i].hidden || !ls.patterns.is_empty())
                && (ls.patterns.is_empty()
                    || ls
                        .patterns
                        .iter()
                        .any(|pattern| glob::matches(pattern, name)))
                && typed.keeps(name)
        })
        .collect();
    match ls.sort {
        Sort::Name => {}
        Sort::Time => shown.sort_by(|&a, &b| entries[b].modified.cmp(&entries[a].modified)),
        Sort::Size => shown.sort_by(|&a, &b| entries[b].size.cmp(&entries[a].size)),
    }
    shown
}

/// The dim line over the entries that names the filters, such as
/// `ls *.pdf  typed chapter`, or an empty line when there are none.
pub(crate) fn header(ls: &Ls, typed: &Typed) -> String {
    let mut parts = Vec::new();
    let mut flags = String::new();
    for (on, flag) in [
        (ls.hidden, 'a'),
        (ls.long, 'l'),
        (ls.sort == Sort::Time, 't'),
        (ls.sort == Sort::Size, 'S'),
    ] {
        if on {
            flags.push(flag);
        }
    }
    if !flags.is_empty() || !ls.patterns.is_empty() {
        let mut ls_part = "ls".to_string();
        if !flags.is_empty() {
            ls_part.push_str(&format!(" -{flags}"));
        }
        for pattern in &ls.patterns {
            ls_part.push(' ');
            ls_part.push_str(pattern);
        }
        parts.push(ls_part);
    }
    match typed {
        Typed::Nothing => {}
        Typed::Prefix(text) | Typed::Glob(text) => parts.push(format!("typed {text}")),
    }
    parts.join("  ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::EntryKind;
    use std::time::{Duration, SystemTime};

    fn entry(name: &str, size: u64, age: u64) -> Entry {
        Entry {
            name: name.to_string(),
            kind: EntryKind::File,
            size: Some(size),
            modified: Some(SystemTime::UNIX_EPOCH + Duration::from_secs(1000 - age)),
            hidden: name.starts_with('.'),
        }
    }

    fn entries() -> Vec<Entry> {
        vec![
            entry(".hidden", 1, 1),
            entry("Chapter1.pdf", 30, 5),
            entry("chapter2.pdf", 10, 2),
            entry("notes.txt", 20, 9),
        ]
    }

    fn names(ls: &Ls, typed: &Typed) -> Vec<String> {
        let entries = entries();
        let shown = visible(&entries, ls, typed);
        shown.iter().map(|&i| entries[i].name.clone()).collect()
    }

    fn ls(patterns: &[&str]) -> Ls {
        Ls {
            patterns: patterns.iter().map(|p| p.to_string()).collect(),
            ..Ls::default()
        }
    }

    #[test]
    fn hidden_names_show_only_with_dash_a_or_a_typed_dot() {
        let all = ["Chapter1.pdf", "chapter2.pdf", "notes.txt"];
        assert_eq!(names(&Ls::default(), &Typed::Nothing), all);
        let dash_a = Ls {
            hidden: true,
            ..Ls::default()
        };
        assert_eq!(names(&dash_a, &Typed::Nothing).len(), 4);
        assert_eq!(
            names(&Ls::default(), &Typed::Prefix(".".into())),
            [".hidden"]
        );
        assert_eq!(names(&ls(&[".*"]), &Typed::Nothing), [".hidden"]);
    }

    #[test]
    fn the_ls_patterns_and_the_typed_word_both_filter() {
        assert_eq!(
            names(&ls(&["*.pdf"]), &Typed::Nothing),
            ["Chapter1.pdf", "chapter2.pdf"]
        );
        let typed = Typed::Prefix("CHAPTER2".into());
        assert_eq!(names(&ls(&["*.pdf", "*.txt"]), &typed), ["chapter2.pdf"]);
        assert_eq!(
            names(&Ls::default(), &Typed::Glob("*.txt".into())),
            ["notes.txt"]
        );
    }

    #[test]
    fn dash_t_sorts_newest_first_and_dash_s_largest_first() {
        let time = Ls {
            sort: Sort::Time,
            ..Ls::default()
        };
        assert_eq!(
            names(&time, &Typed::Nothing),
            ["chapter2.pdf", "Chapter1.pdf", "notes.txt"]
        );
        let size = Ls {
            sort: Sort::Size,
            ..Ls::default()
        };
        assert_eq!(
            names(&size, &Typed::Nothing),
            ["Chapter1.pdf", "notes.txt", "chapter2.pdf"]
        );
    }

    #[test]
    fn the_typed_word_is_the_part_after_the_last_slash_of_the_one_at_the_caret() {
        assert_eq!(Typed::at("chap", 4), Typed::Prefix("chap".into()));
        assert_eq!(Typed::at("cd chap", 7), Typed::Prefix("chap".into()));
        assert_eq!(Typed::at("cd chapter", 5), Typed::Prefix("ch".into()));
        assert_eq!(Typed::at("cd", 2), Typed::Nothing);
        assert_eq!(Typed::at("cd ", 3), Typed::Nothing);
        assert_eq!(Typed::at("ls -a", 5), Typed::Nothing);
        assert_eq!(Typed::at("cd a/b", 6), Typed::Prefix("b".into()));
        assert_eq!(Typed::at("~/pro", 5), Typed::Prefix("pro".into()));
        assert_eq!(Typed::at("cd ../", 6), Typed::Nothing);
        assert_eq!(Typed::at("x/*.p", 5), Typed::Glob("*.p".into()));
        assert_eq!(Typed::at("ls *.p", 6), Typed::Glob("*.p".into()));
        assert_eq!(Typed::at("my\\ fi", 6), Typed::Prefix("my fi".into()));
    }

    #[test]
    fn the_header_names_the_ls_line_and_the_typed_word() {
        let typed = Typed::Prefix("chapter".into());
        assert_eq!(header(&ls(&["*.pdf"]), &typed), "ls *.pdf  typed chapter");
        let flags = Ls {
            hidden: true,
            long: true,
            sort: Sort::Size,
            patterns: Vec::new(),
        };
        assert_eq!(header(&flags, &Typed::Nothing), "ls -alS");
        assert_eq!(header(&Ls::default(), &Typed::Nothing), "");
    }
}
