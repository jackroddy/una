use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};

use super::super::Id;
use super::super::field::one_line;
use super::super::route::Typed as Input;
use super::Slide;
use crate::app::Waker;
use crate::folder::{Entry, Folder};
use crate::input::{Key, KeyEvent};
use crate::picker::{
    Complete, Confirm, Line, Ls, Memory, Outcome, PickFile, PickMode, Picked, Recall, Typed,
    ancestors, at, escape, folder, parse, prompt_name, reply, run, split, visible,
};

/// The commands whose argument the view follows, besides a bare path.
const COMMANDS: [&str; 3] = ["cd", "ls", "touch"];

/// The open picker.
pub(in crate::ui) struct Picking {
    pub id: Id,

    /// The build that last built the picker.
    pub built: u64,

    /// The focus before the picker opened, given back when it answers.
    pub return_focus: Id,
    mode: PickMode,
    pub home: Option<PathBuf>,
    waker: Option<Waker>,

    /// Every folder listed while the picker is open, so each is listed
    /// once.
    listings: HashMap<PathBuf, Folder>,

    /// The folder commands run in, which the prompt names.
    pub current: PathBuf,

    /// The folder `cd -` goes back to.
    last: Option<PathBuf>,
    pub ls: Ls,
    pub said: Vec<Said>,

    /// The last command failed, so the prompt shows `✗`.
    pub failed: bool,
    pub line: Line,

    /// Tab completion while it cycles, with the folder it completes in.
    complete: Option<(Complete, PathBuf)>,
    recall: Option<Recall>,
    pub confirm: Option<Confirm>,
    memory: Memory,
    memory_path: Option<PathBuf>,

    /// The tree shows its lists, over the shell.
    pub tree_open: bool,

    /// The tree node whose whole list shows, by the folders of the path
    /// it stands for.
    pub expanded: Option<Range<usize>>,

    /// The entries scroll back to their first row in the next build.
    pub rewind: bool,

    /// The Tab candidate changed, and the entries scroll to show it.
    pub reveal: bool,
    pub slide: Slide,
}

/// A line of the scrollback.
pub(in crate::ui) enum Said {
    Command {
        prompt: String,
        failed: bool,
        text: String,
    },
    Error(String),

    /// A confirmation with its reply.
    Asked(String),
}

/// What a click in the tree or the entries does.
#[derive(Clone, PartialEq, Debug)]
pub(in crate::ui) enum Click {
    Cd(PathBuf),
    Choose(PathBuf),

    /// Shows or hides the whole list of the tree node standing for
    /// these folders of the path.
    Expand(Range<usize>),

    /// Opens the tree's lists, or closes them.
    Tree,
}

fn list_folder(waker: &Option<Waker>, path: &Path) -> Folder {
    match waker {
        Some(waker) => Folder::open(path, waker.clone()),
        None => Folder::list_now(path),
    }
}

impl Picking {
    pub fn open(
        id: Id,
        request: &PickFile,
        return_focus: Id,
        waker: Option<Waker>,
        memory_path: Option<PathBuf>,
    ) -> Picking {
        let memory = (memory_path.as_deref()).map_or_else(Memory::default, Memory::read);
        let start = (memory.folder.clone())
            .filter(|folder| folder.is_dir())
            .unwrap_or_else(|| request.start.to_path_buf());
        let mut picking = Picking {
            id,
            built: 0,
            return_focus,
            mode: request.mode,
            home: std::env::var_os("HOME").map(PathBuf::from),
            waker,
            listings: HashMap::new(),
            current: start,
            last: None,
            ls: Ls::default(),
            said: Vec::new(),
            failed: false,
            line: Line::new(),
            complete: None,
            recall: None,
            confirm: None,
            memory,
            memory_path,
            tree_open: false,
            expanded: None,
            rewind: false,
            reveal: false,
            slide: Slide::default(),
        };
        picking.line.insert(&one_line(request.line));
        picking
    }

    /// The listing of `path`, started now if it has none.
    fn listing(&mut self, path: &Path) -> &Folder {
        let waker = &self.waker;
        (self.listings)
            .entry(path.to_path_buf())
            .or_insert_with(|| list_folder(waker, path))
    }

    /// The listing of `path`, if it was started.
    pub fn folder(&self, path: &Path) -> Option<&Folder> {
        self.listings.get(path)
    }

    /// Takes in what the folders' workers found, and starts listing the
    /// folders the view needs.
    pub fn update(&mut self) {
        for folder in self.listings.values_mut() {
            folder.update();
        }
        let view = self.view();
        for (_, path) in ancestors(&view, self.home.as_deref()) {
            self.listing(&path);
        }
    }

    /// The folder the entries and the tree show: the one the word at the
    /// caret points into, or the current folder.
    pub fn view(&self) -> PathBuf {
        if let Some((_, folder)) = &self.complete {
            return folder.clone();
        }
        let (text, caret) = (&self.line.text, self.line.caret);
        let word = at(text, caret);
        if word.index > 0 && !COMMANDS.contains(&word.first.as_str()) {
            return self.current.clone();
        }
        folder(text, caret, &self.current, self.home.as_deref())
    }

    fn cd(&mut self, path: PathBuf) {
        self.last = Some(std::mem::replace(&mut self.current, path));
        self.ls = Ls::default();
        self.rewind = true;
    }

    /// Runs `text` as if typed at the prompt, and remembers it in the
    /// history when `remember` is set.
    pub fn execute(&mut self, text: &str, remember: bool) -> Option<Picked> {
        let home = self.home.as_deref();
        self.said.push(Said::Command {
            prompt: prompt_name(&self.current, home),
            failed: self.failed,
            text: text.to_string(),
        });
        if remember {
            self.memory.remember(text);
        }
        self.complete = None;
        self.recall = None;
        self.tree_open = false;
        self.expanded = None;
        let listings = &self.listings;
        let entries = |path: &Path| {
            (listings.get(path)).map_or_else(Vec::new, |folder| folder.entries().to_vec())
        };
        let outcome = match parse(text, &self.current, home) {
            Ok(command) => run(command, self.mode, self.last.as_deref(), &entries),
            Err(error) => Outcome::Error(error),
        };
        self.apply(outcome)
    }

    fn apply(&mut self, outcome: Outcome) -> Option<Picked> {
        self.failed = false;
        match outcome {
            Outcome::Nothing => {}
            Outcome::Open(path) => self.cd(path),
            Outcome::Ls(ls) => {
                self.ls = ls;
                self.rewind = true;
            }
            Outcome::Chosen(paths) => return Some(Picked::Chosen(paths)),
            Outcome::Confirm(confirm) => self.confirm = Some(confirm),
            Outcome::Made(_) => {
                let folder = list_folder(&self.waker, &self.current);
                self.listings.insert(self.current.clone(), folder);
            }
            Outcome::Error(error) => {
                self.said.push(Said::Error(error));
                self.failed = true;
            }
        }
        None
    }

    /// The reply to the open confirmation.
    fn answer(&mut self, yes: bool) -> Option<Picked> {
        let confirm = self.confirm.take()?;
        let question = confirm.question(self.home.as_deref());
        let typed = if yes { "y" } else { "n" };
        self.said.push(Said::Asked(format!("{question} {typed}")));
        self.apply(confirm.answer(yes))
    }

    /// Applies what was typed and pressed, and returns the answer if one
    /// of them gave it.
    pub fn take(&mut self, input: Vec<Input>, clipboard: Option<&str>) -> Option<Picked> {
        for typed in input {
            let answer = match typed {
                Input::Text(text) => self.text(&text),
                Input::Key(key) => self.key(&key, clipboard),
            };
            if answer.is_some() {
                return answer;
            }
        }
        None
    }

    fn text(&mut self, text: &str) -> Option<Picked> {
        if self.confirm.is_some() {
            let mut buffer = [0; 4];
            let yes = (text.chars()).find_map(|c| reply(c.encode_utf8(&mut buffer)))?;
            return self.answer(yes);
        }
        self.line.typed(text);
        self.complete = None;
        self.recall = None;
        None
    }

    fn key(&mut self, key: &KeyEvent, clipboard: Option<&str>) -> Option<Picked> {
        let ctrl = key.mods.ctrl;
        if ctrl && key.key == Key::Char('c') {
            return Some(Picked::Cancelled);
        }
        if self.confirm.is_some() {
            return match key.key {
                Key::Enter => self.answer(false),
                _ => None,
            };
        }
        match key.key {
            Key::Tab => return self.tab(key.mods.shift),
            Key::Up => return self.recall(true),
            Key::Down => return self.recall(false),
            Key::Enter => {
                let text = std::mem::take(&mut self.line.text);
                self.line.clear();
                return self.execute(&text, true);
            }
            Key::Char('v') if ctrl => {
                if let Some(clipboard) = clipboard {
                    self.line.insert(&one_line(clipboard));
                }
            }
            other => self.line.key(other, ctrl),
        }
        self.complete = None;
        self.recall = None;
        None
    }

    /// The entries of `path` that `ls` keeps, in the order they show, or
    /// none while it has no listing.
    pub fn shown(&self, path: &Path, typed: &Typed, hidden: bool) -> Vec<Entry> {
        let Some(folder) = self.folder(path) else {
            return Vec::new();
        };
        let all = folder.entries();
        let ls = Ls {
            hidden: self.ls.hidden || hidden,
            ..self.ls.clone()
        };
        (visible(all, &ls, typed).into_iter())
            .map(|i| all[i].clone())
            .collect()
    }

    /// Tab, or Shift+Tab when `back` is set: the first fills in the
    /// prefix the candidates share, and each after cycles through them.
    fn tab(&mut self, back: bool) -> Option<Picked> {
        self.recall = None;
        self.reveal = true;
        if let Some((complete, _)) = &mut self.complete {
            let edit = if back {
                complete.back()
            } else {
                complete.next()
            };
            self.line.set(&edit.line, edit.caret);
            return None;
        }

        // the entries go in the order shown, so the lit candidate walks
        // down each column
        let view = self.view();
        let entries = self.shown(&view, &Typed::Nothing, true);
        let (edit, state) = Complete::start(&self.line.text, self.line.caret, &entries)?;
        self.line.set(&edit.line, edit.caret);
        self.complete = state.map(|state| (state, view));
        None
    }

    /// Up, or Down when `older` is not set: the history line before or
    /// after the one shown that starts with what was typed.
    fn recall(&mut self, older: bool) -> Option<Picked> {
        self.complete = None;
        if !older && self.recall.is_none() {
            return None;
        }
        let typed = &self.line.text;
        let recall = self.recall.get_or_insert_with(|| Recall::new(typed));
        let history = &self.memory.history;
        let found = if older {
            recall.older(history)
        } else {
            recall.newer(history)
        };
        if let Some(found) = found.map(str::to_string) {
            self.line.set(&found, found.len());
        }
        None
    }

    /// What the word being typed keeps of the entries.
    pub fn typed(&self) -> Typed {
        match &self.complete {
            Some((complete, _)) => complete.typed(),
            None => Typed::at(&self.line.text, self.line.caret),
        }
    }

    /// The name of the entry to light: the Tab candidate, or the part
    /// after the last `/` of the last word before the caret.
    pub fn lit(&self) -> Option<String> {
        if let Some((complete, _)) = &self.complete {
            return complete.current().map(str::to_string);
        }
        let words = split(&self.line.text[..self.line.caret]).words;
        let word = words.last()?;
        let text = word.text.strip_suffix('/').unwrap_or(&word.text);
        let name = &text[text.rfind('/').map_or(0, |i| i + 1)..];
        (!name.is_empty()).then(|| name.to_string())
    }

    /// `path` as the scrollback shows a click on it: a name in the
    /// current folder, or a path from the home folder or the root.
    fn quoted(&self, path: &Path) -> String {
        if path.parent() == Some(&self.current)
            && let Some(name) = path.file_name()
        {
            return escape(&name.to_string_lossy(), None);
        }
        if let Some(home) = &self.home
            && let Ok(rest) = path.strip_prefix(home)
        {
            if rest.as_os_str().is_empty() {
                return "~".to_string();
            }
            return format!("~/{}", escape(&rest.to_string_lossy(), None));
        }
        escape(&path.to_string_lossy(), None)
    }

    /// Runs what a click does. A click that runs a command empties the
    /// line, so the view goes back to the current folder.
    pub fn click(&mut self, click: Click) -> Option<Picked> {
        let command = match click {
            Click::Cd(path) => format!("cd {}", self.quoted(&path)),
            Click::Choose(path) => self.quoted(&path),
            Click::Expand(range) => {
                let open = self.expanded.as_ref() == Some(&range);
                self.expanded = (!open).then_some(range);
                return None;
            }
            Click::Tree => {
                if self.tree_open {
                    self.close_tree();
                } else {
                    self.tree_open = true;
                }
                return None;
            }
        };
        self.line.clear();
        self.execute(&command, false)
    }

    fn close_tree(&mut self) {
        self.tree_open = false;
        self.expanded = None;
    }

    /// Keeps the last folder and the history for the next picker.
    pub fn remember(&mut self) {
        self.memory.folder = Some(self.current.clone());
        if let Some(path) = &self.memory_path {
            let _ = self.memory.write(path);
        }
    }
}
