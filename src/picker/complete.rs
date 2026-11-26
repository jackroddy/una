use std::cmp::Ordering;
use std::path::{Path, PathBuf};

use super::filter::Typed;
use super::glob::starts_with_ignore_case;
use super::shell::{Word, escape, resolve, split};
use crate::folder::Entry;

/// The word the caret is in.
#[derive(PartialEq, Debug)]
pub(crate) struct At {
    /// The word from its start up to the caret.
    pub word: Word,

    /// Where the whole word ends in the line, at or past the caret.
    pub end: usize,

    /// The word's place in the line, from 0.
    pub index: usize,

    /// The quote open at the caret, and where it opened.
    pub quote: Option<(char, usize)>,

    /// The text of the line's first word.
    pub first: String,
}

/// The word at `caret`, a byte offset into `line`, or an empty word
/// there when the caret is between words.
pub(crate) fn at(line: &str, caret: usize) -> At {
    let before = split(&line[..caret]);
    let full = split(line);
    let first = full.words.first().map(|word| word.text.clone());
    let first = first.unwrap_or_default();
    match before.words.last() {
        Some(word) if word.end == caret => {
            let whole = full.words.iter().find(|whole| whole.start == word.start);
            At {
                word: word.clone(),
                end: whole.map_or(caret, |whole| whole.end.max(caret)),
                index: before.words.len() - 1,
                quote: before.open,
                first,
            }
        }
        _ => {
            let whole = full.words.iter().find(|whole| whole.start == caret);
            At {
                word: Word {
                    start: caret,
                    end: caret,
                    name_start: caret,
                    ..Word::default()
                },
                end: whole.map_or(caret, |whole| whole.end),
                index: before.words.len(),
                quote: None,
                first,
            }
        }
    }
}

/// The folder whose entries complete the word at `caret`.
pub(crate) fn folder(line: &str, caret: usize, current: &Path, home: Option<&Path>) -> PathBuf {
    let at = at(line, caret);
    let cut = at.word.text.rfind('/').map_or(0, |i| i + 1);
    resolve(
        current,
        home,
        &at.word.text[..cut],
        at.word.tilde && cut > 0,
    )
}

/// A line after a completion, with the caret's byte offset.
#[derive(PartialEq, Eq, Debug)]
pub(crate) struct Edit {
    pub line: String,
    pub caret: usize,
}

/// Tab completion cycling through one folder's names, kept from one Tab
/// to the next. Any other key ends it.
#[derive(Debug)]
pub(crate) struct Complete {
    /// The line before the word.
    head: String,

    /// The raw text of the word from its start to the caret, before the
    /// first Tab.
    original: String,

    /// The raw text of the word after the caret.
    tail: String,

    /// The line after the word.
    after: String,

    /// The raw text of the word through its last `/`, and the quote that
    /// opens the name, if any.
    folder: String,
    quote: Option<char>,
    candidates: Vec<Candidate>,

    /// The prefix the candidates share, which the first Tab filled in.
    prefix: String,

    /// 0 for the line before the first Tab, or 1 + the candidate shown.
    index: usize,
}

#[derive(Debug)]
struct Candidate {
    name: String,
    folder: bool,
}

impl Complete {
    /// The first Tab on `line`, with the caret at `caret`, completing
    /// from `entries`, the entries of the word's `folder`. It returns the
    /// line, and the state to keep when there is more than one
    /// candidate, or `None` when there is none.
    pub(crate) fn start(
        line: &str,
        caret: usize,
        entries: &[Entry],
    ) -> Option<(Edit, Option<Complete>)> {
        let at = at(line, caret);
        let folders_only = at.index > 0 && at.first == "cd";
        let cut = at.word.text.rfind('/').map_or(0, |i| i + 1);
        let typed = &at.word.text[cut..];
        let mut candidates: Vec<Candidate> = (entries.iter())
            .filter(|entry| {
                (!entry.hidden || typed.starts_with('.'))
                    && (!folders_only || entry.is_folder())
                    && starts_with_ignore_case(&entry.name, typed)
            })
            .map(|entry| Candidate {
                name: entry.name.clone(),
                folder: entry.is_folder(),
            })
            .collect();
        if candidates.is_empty() {
            return None;
        }
        candidates.sort_by(|a, b| bash_order(&a.name, &b.name));

        // the prefix takes the first candidate's letter case, unless it
        // adds nothing to what was typed
        let mut prefix = shared_prefix(&candidates);
        if prefix.chars().count() <= typed.chars().count() {
            prefix = typed.to_string();
        }

        let quote = at.quote.map(|(quote, _)| quote);
        let mut folder = line[at.word.start..at.word.name_start].to_string();
        if let Some((quote, opened)) = at.quote
            && opened >= at.word.name_start
        {
            folder.push(quote);
        }
        let mut complete = Complete {
            head: line[..at.word.start].to_string(),
            original: line[at.word.start..caret].to_string(),
            tail: line[caret..at.end].to_string(),
            after: line[at.end..].to_string(),
            folder,
            quote,
            candidates,
            prefix,
            index: 0,
        };
        if complete.candidates.len() == 1 {
            complete.index = 1;
            return Some((complete.edit(), None));
        }
        let edit = complete.with(&escape(&complete.prefix, quote), "");
        Some((edit, Some(complete)))
    }

    /// The next Tab: the next candidate, then the line as it was before
    /// the first Tab, then the first candidate again.
    pub(crate) fn next(&mut self) -> Edit {
        self.index = (self.index + 1) % (self.candidates.len() + 1);
        self.edit()
    }

    /// Shift+Tab: the candidate before.
    pub(crate) fn back(&mut self) -> Edit {
        let count = self.candidates.len() + 1;
        self.index = (self.index + count - 1) % count;
        self.edit()
    }

    /// The candidates' names, in the order Tab goes through them.
    pub(crate) fn candidates(&self) -> impl Iterator<Item = &str> {
        self.candidates
            .iter()
            .map(|candidate| candidate.name.as_str())
    }

    /// The name of the candidate the line shows.
    pub(crate) fn current(&self) -> Option<&str> {
        let candidate = self.candidates.get(self.index.checked_sub(1)?)?;
        Some(&candidate.name)
    }

    /// The filter on the entries while Tab cycles: the prefix the first
    /// Tab filled in.
    pub(crate) fn typed(&self) -> Typed {
        if self.folder.is_empty() || self.folder == "'" || self.folder == "\"" {
            Typed::Prefix(self.prefix.clone())
        } else {
            Typed::Nothing
        }
    }

    fn edit(&self) -> Edit {
        let Some(candidate) = self.index.checked_sub(1).map(|i| &self.candidates[i]) else {
            let line = format!("{}{}{}{}", self.head, self.original, self.tail, self.after);
            let caret = self.head.len() + self.original.len();
            return Edit { line, caret };
        };
        let suffix = match (candidate.folder, self.quote) {
            (true, _) => "/".to_string(),
            (false, Some(quote)) => format!("{quote} "),
            (false, None) => " ".to_string(),
        };
        self.with(&escape(&candidate.name, self.quote), &suffix)
    }

    /// The line with `name` in place of the word's last part, then
    /// `suffix` unless the text after it starts with that already.
    fn with(&self, name: &str, suffix: &str) -> Edit {
        let core = format!("{}{name}", self.folder);

        // the text after the caret is not repeated when the inserted
        // name ends with it, as with readline's skip-completed-text
        let following = if !self.tail.is_empty() && core.ends_with(&self.tail) {
            self.after.clone()
        } else {
            format!("{}{}", self.tail, self.after)
        };
        let mut line = format!("{}{core}", self.head);
        let caret = line.len() + suffix.len();
        if !following.starts_with(suffix) {
            line.push_str(suffix);
        }
        line.push_str(&following);
        Edit { line, caret }
    }
}

/// The order bash lists completions in: by letter ignoring case, then by
/// byte.
fn bash_order(a: &str, b: &str) -> Ordering {
    let lower = |text: &str| {
        text.chars()
            .flat_map(char::to_lowercase)
            .collect::<Vec<_>>()
    };
    lower(a).cmp(&lower(b)).then_with(|| a.cmp(b))
}

/// The longest prefix every candidate shares ignoring letter case, as
/// the first candidate spells it.
fn shared_prefix(candidates: &[Candidate]) -> String {
    let first = &candidates[0].name;
    let mut length = first.chars().count();
    for candidate in &candidates[1..] {
        let same = (first.chars().zip(candidate.name.chars()))
            .take_while(|(a, b)| a.to_lowercase().eq(b.to_lowercase()))
            .count();
        length = length.min(same);
    }
    first.chars().take(length).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::EntryKind;

    fn entry(name: &str, kind: EntryKind) -> Entry {
        Entry {
            name: name.to_string(),
            kind,
            size: None,
            modified: None,
            hidden: name.starts_with('.'),
        }
    }

    fn entries() -> Vec<Entry> {
        vec![
            entry("Chapters", EntryKind::Folder),
            entry("linked", EntryKind::Link(Some(Box::new(EntryKind::Folder)))),
            entry(".chapter0.pdf", EntryKind::File),
            entry("chapter10.pdf", EntryKind::File),
            entry("chapter2.pdf", EntryKind::File),
            entry("my file.pdf", EntryKind::File),
            entry("notes.txt", EntryKind::File),
        ]
    }

    fn edit(line: &str, caret: usize) -> Edit {
        Edit {
            line: line.to_string(),
            caret,
        }
    }

    fn tab(line: &str) -> (Edit, Option<Complete>) {
        Complete::start(line, line.len(), &entries()).unwrap()
    }

    #[test]
    fn the_first_tab_fills_in_the_common_prefix_and_later_tabs_cycle_and_wrap() {
        let (first, state) = tab("cha");
        let mut state = state.unwrap();
        assert_eq!(first, edit("chapter", 7));
        let order: Vec<&str> = state.candidates().collect();
        assert_eq!(order, ["chapter10.pdf", "chapter2.pdf", "Chapters"]);
        assert_eq!(state.next(), edit("chapter10.pdf ", 14));
        assert_eq!(state.current(), Some("chapter10.pdf"));
        assert_eq!(state.next(), edit("chapter2.pdf ", 13));
        assert_eq!(state.next(), edit("Chapters/", 9));

        // past the last, the line goes back to what was typed
        assert_eq!(state.next(), edit("cha", 3));
        assert_eq!(state.current(), None);
        assert_eq!(state.next(), edit("chapter10.pdf ", 14));
    }

    #[test]
    fn shift_tab_cycles_back() {
        let (_, state) = tab("cha");
        let mut state = state.unwrap();
        assert_eq!(state.back(), edit("Chapters/", 9));
        assert_eq!(state.back(), edit("chapter2.pdf ", 13));
        state.next();
        assert_eq!(state.next(), edit("cha", 3));
    }

    #[test]
    fn completion_ignores_letter_case() {
        let (first, _) = tab("CHAPTER1");
        assert_eq!(first, edit("chapter10.pdf ", 14));
    }

    #[test]
    fn hidden_files_complete_only_after_a_typed_dot() {
        let (_, state) = tab("");
        let names: Vec<String> = state.unwrap().candidates().map(String::from).collect();
        assert!(!names.iter().any(|name| name.starts_with('.')));
        assert_eq!(tab(".").0, edit(".chapter0.pdf ", 14));
    }

    #[test]
    fn folders_and_links_to_folders_end_in_a_slash() {
        assert_eq!(tab("cd li").0, edit("cd linked/", 10));
        assert_eq!(tab("Chapters").0, edit("Chapters/", 9));
    }

    #[test]
    fn cd_completes_only_folders() {
        let (_, state) = tab("cd ");
        let names: Vec<&str> = state.as_ref().unwrap().candidates().collect();
        assert_eq!(names, ["Chapters", "linked"]);
    }

    #[test]
    fn a_completed_name_is_escaped_or_kept_inside_its_open_quote() {
        assert_eq!(tab("my").0, edit("my\\ file.pdf ", 13));
        assert_eq!(tab("\"my f").0, edit("\"my file.pdf\" ", 14));
        assert_eq!(tab("x/'my").0.line, "x/'my file.pdf' ");
    }

    #[test]
    fn completing_inside_a_word_does_not_repeat_the_text_after_the_caret() {
        let (made, _) = Complete::start("notes.txt", 2, &entries()).unwrap();
        assert_eq!(made, edit("notes.txt ", 10));
        let (made, _) = Complete::start("cd Chrs", 5, &entries()).unwrap();
        assert_eq!(made, edit("cd Chapters/", 12));
    }

    #[test]
    fn completing_mid_word_keeps_a_tail_the_name_does_not_end_with() {
        let (made, _) = Complete::start("no x", 2, &entries()).unwrap();
        assert_eq!(made, edit("notes.txt x", 10));
        let (made, _) = Complete::start("notxyz", 3, &entries()).unwrap();
        assert_eq!(made, edit("notes.txt xyz", 10));
    }

    #[test]
    fn no_candidate_gives_no_completion() {
        assert!(Complete::start("zzz", 3, &entries()).is_none());
    }

    #[test]
    fn while_tab_cycles_the_filled_in_prefix_stays_the_filter() {
        let (_, state) = tab("cha");
        let mut state = state.unwrap();
        state.next();
        assert_eq!(state.typed(), Typed::Prefix("chapter".into()));
    }

    #[test]
    fn the_word_at_the_caret_and_its_folder() {
        let at = at("cd ~/a\\ b/no", 12);
        assert_eq!(at.word.text, "~/a b/no");
        assert_eq!(at.index, 1);
        assert_eq!(at.first, "cd");
        let home = Some(Path::new("/home/jack"));
        let folder = folder("cd ~/a\\ b/no", 12, Path::new("/x"), home);
        assert_eq!(folder, Path::new("/home/jack/a b"));
        assert_eq!(
            super::folder("no", 2, Path::new("/x"), home),
            Path::new("/x")
        );
    }
}
