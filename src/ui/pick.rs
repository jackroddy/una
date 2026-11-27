use std::ops::Range;
use std::path::{Path, PathBuf};

use super::field::one_line;
use super::overlay::SCRIM;
use super::route::Typed as Input;
use super::{Id, Layer, Length, Look, Spec, Style, Ui, hash};
use crate::app::Waker;
use crate::folder::{Entry, Folder};
use crate::grid::{Point, Rect, Size};
use crate::input::{Cursor, Key, KeyEvent};
use crate::picker::{
    Columns, Complete, Confirm, ICON, Item, ItemKind, LISTED, Line, Ls, Memory, Mode, NodeKind,
    Outcome, PickFile, PickMode, Picked, Recall, Typed, ancestors, date_text, escape, folder,
    header, list, parse, prompt_name, reply, run, size_text, split, spread, tree, visible,
};
use crate::scene::Face;
use crate::text::columns;
use crate::theme::Rgba;

/// The box's grid, in cells of the menu face, before it shrinks to fit
/// the window.
const COLUMNS: usize = 80;
const ROWS: usize = 24;

/// The scrollback's rows, with the line being typed.
const SHELL_ROWS: usize = 5;

/// The tree's rows: the row of folders, a list, and its count.
const TREE_ROWS: usize = 1 + LISTED + 1;

/// The row the tree starts on, after the shell and a blank row.
const TREE_TOP: usize = SHELL_ROWS + 1;

/// The row of the filters, after the tree and a blank row.
const HEADER_ROW: usize = TREE_TOP + TREE_ROWS + 1;

const PROMPT: &str = "❯";
const FAILED: &str = "✗";

const FOLDER_ICON: char = '\u{f024b}';
const FILE_ICON: char = '\u{f0214}';
const TEXT_ICON: char = '\u{f0219}';
const IMAGE_ICON: char = '\u{f021f}';
const PDF_ICON: char = '\u{f0226}';

/// The open picker.
pub(super) struct Picking {
    id: Id,

    /// The build that last built the picker.
    pub built: u64,

    /// The focus before the picker opened, given back when it answers.
    return_focus: Id,
    mode: PickMode,
    home: Option<PathBuf>,
    waker: Option<Waker>,
    folder: Folder,

    /// The listings of the folders above `folder`, from the root down.
    above: Vec<Folder>,

    /// The folder `cd -` goes back to.
    last: Option<PathBuf>,
    ls: Ls,
    said: Vec<Said>,

    /// The last command failed, so the prompt shows `✗`.
    failed: bool,
    line: Line,
    complete: Option<Complete>,
    recall: Option<Recall>,
    confirm: Option<Confirm>,
    memory: Memory,
    memory_path: Option<PathBuf>,

    /// The tree node whose whole list shows, by the folders of the path
    /// it stands for.
    expanded: Option<Range<usize>>,

    /// The entries scroll back to their first row in the next build.
    rewind: bool,

    /// The Tab candidate changed, and the entries scroll to show it.
    reveal: bool,
}

/// A line of the scrollback.
enum Said {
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
#[derive(Clone)]
enum Click {
    Cd(PathBuf),
    Choose(PathBuf),

    /// Shows or hides the whole list of the tree node standing for
    /// these folders of the path.
    Expand(Range<usize>),
}

/// The box's grid of cells.
#[derive(Clone, Copy)]
struct Grid {
    cell: Size,
    columns: usize,
    rows: usize,

    /// Where the grid sits in the box.
    origin: Point,
}

impl Grid {
    fn at(&self, column: usize, row: usize) -> Point {
        Point {
            x: column as i32 * self.cell.width,
            y: row as i32 * self.cell.height,
        }
    }
}

/// The colours the picker draws in.
#[derive(Clone, Copy)]
struct Colors {
    foreground: Rgba,
    light: Rgba,
    muted: Rgba,
    accent: Rgba,
    cyan: Rgba,
    track: Rgba,
}

fn list_folder(waker: &Option<Waker>, path: &Path) -> Folder {
    match waker {
        Some(waker) => Folder::open(path, waker.clone()),
        None => Folder::list_now(path),
    }
}

/// The icon shown before an entry's name.
fn icon(entry: &Entry) -> char {
    if entry.is_folder() {
        return FOLDER_ICON;
    }
    let extension = (entry.name.rsplit_once('.')).map(|(_, extension)| extension);
    match extension.map(str::to_ascii_lowercase).as_deref() {
        Some("pdf") => PDF_ICON,
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp") => IMAGE_ICON,
        Some("txt" | "md") => TEXT_ICON,
        _ => FILE_ICON,
    }
}

/// An entry's name as the entries show it, with a `/` after a folder.
fn shown_name(entry: &Entry) -> String {
    if entry.is_folder() {
        format!("{}/", entry.name)
    } else {
        entry.name.clone()
    }
}

/// `text` from its column `skip` on.
fn from_column(text: &str, skip: usize) -> &str {
    let mut seen = 0;
    for (i, c) in text.char_indices() {
        if seen >= skip {
            return &text[i..];
        }
        seen += crate::text::char_columns(c);
    }
    ""
}

impl Picking {
    fn open(
        id: Id,
        request: &PickFile,
        return_focus: Id,
        waker: Option<Waker>,
        memory_path: Option<PathBuf>,
    ) -> Picking {
        let memory = memory_path
            .as_deref()
            .map_or_else(Memory::default, Memory::read);
        let start = (memory.folder.clone())
            .filter(|folder| folder.is_dir())
            .unwrap_or_else(|| request.start.to_path_buf());
        let mut picking = Picking {
            id,
            built: 0,
            return_focus,
            mode: request.mode,
            home: std::env::var_os("HOME").map(PathBuf::from),
            folder: list_folder(&waker, &start),
            waker,
            above: Vec::new(),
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
            expanded: None,
            rewind: false,
            reveal: false,
        };
        picking.above = picking.list_above(Vec::new());
        if let Some(pattern) = request.pattern {
            picking.execute(&format!("ls {pattern}"), false);
        }
        picking
    }

    /// The listings of the folders above the current one, taken from
    /// `old` where it has them.
    fn list_above(&self, mut old: Vec<Folder>) -> Vec<Folder> {
        let chain = ancestors(self.folder.path(), self.home.as_deref());
        (chain[..chain.len() - 1].iter())
            .map(
                |(_, path)| match old.iter().position(|f| f.path() == path) {
                    Some(found) => old.swap_remove(found),
                    None => list_folder(&self.waker, path),
                },
            )
            .collect()
    }

    /// Takes in what the folders' workers found.
    fn update(&mut self) {
        self.folder.update();
        for folder in &mut self.above {
            folder.update();
        }
    }

    fn cd(&mut self, path: PathBuf) {
        let mut old = std::mem::take(&mut self.above);
        let folder = match old.iter().position(|folder| folder.path() == path) {
            Some(found) => old.swap_remove(found),
            None => list_folder(&self.waker, &path),
        };
        let left = std::mem::replace(&mut self.folder, folder);
        self.last = Some(left.path().to_path_buf());
        old.push(left);
        self.above = self.list_above(old);
        self.ls = Ls::default();
        self.expanded = None;
        self.rewind = true;
    }

    /// Runs `text` as if typed at the prompt, and remembers it in the
    /// history when `remember` is set.
    fn execute(&mut self, text: &str, remember: bool) -> Option<Picked> {
        let home = self.home.as_deref();
        self.said.push(Said::Command {
            prompt: prompt_name(self.folder.path(), home),
            failed: self.failed,
            text: text.to_string(),
        });
        if remember {
            self.memory.remember(text);
        }
        self.complete = None;
        self.recall = None;
        let current = self.folder.path();
        let outcome = match parse(text, current, home) {
            Ok(command) => run(
                command,
                self.mode,
                current,
                self.last.as_deref(),
                self.folder.entries(),
            ),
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
            Outcome::Made(_) => self.folder = list_folder(&self.waker, self.folder.path()),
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
    fn take(&mut self, input: Vec<Input>, clipboard: Option<&str>) -> Option<Picked> {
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

    /// Tab, or Shift+Tab when `back` is set: the first fills in the
    /// prefix the candidates share, and each after cycles through them.
    fn tab(&mut self, back: bool) -> Option<Picked> {
        self.recall = None;
        self.reveal = true;
        if let Some(complete) = &mut self.complete {
            let edit = if back {
                complete.back()
            } else {
                complete.next()
            };
            self.line.set(&edit.line, edit.caret);
            return None;
        }
        let (text, caret) = (&self.line.text, self.line.caret);
        let current = self.folder.path();
        let completed = folder(text, caret, current, self.home.as_deref());

        // the current folder's entries go in the order shown, so the lit
        // candidate walks down each column
        let entries: Vec<Entry> = if completed == current {
            let all = self.folder.entries();
            let ls = Ls {
                hidden: true,
                ..self.ls.clone()
            };
            (visible(all, &ls, &Typed::Nothing).into_iter())
                .map(|i| all[i].clone())
                .collect()
        } else {
            Folder::list_now(&completed).entries().to_vec()
        };
        let (edit, state) = Complete::start(text, caret, &entries)?;
        self.line.set(&edit.line, edit.caret);
        self.complete = state;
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
    fn typed(&self) -> Typed {
        match &self.complete {
            Some(complete) => complete.typed(),
            None => Typed::at(&self.line.text, self.line.caret),
        }
    }

    /// The name of the entry to light: the Tab candidate, or the last
    /// word before the caret when an entry has that name.
    fn lit(&self) -> Option<String> {
        if let Some(complete) = &self.complete {
            return complete.current().map(str::to_string);
        }
        let words = split(&self.line.text[..self.line.caret]).words;
        let word = words
            .last()
            .filter(|_| words.len() > 1 || self.line.caret > 0)?;
        let name = word.text.strip_suffix('/').unwrap_or(&word.text);
        (!name.is_empty() && !name.contains('/')).then(|| name.to_string())
    }

    /// `path` as the scrollback shows a click on it: a name in the
    /// current folder, or a path from the home folder or the root.
    fn quoted(&self, path: &Path) -> String {
        if path.parent() == Some(self.folder.path())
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

    fn click(&mut self, click: Click) -> Option<Picked> {
        match click {
            Click::Cd(path) => self.execute(&format!("cd {}", self.quoted(&path)), false),
            Click::Choose(path) => self.execute(&self.quoted(&path), false),
            Click::Expand(range) => {
                let open = self.expanded.as_ref() == Some(&range);
                self.expanded = (!open).then_some(range);
                None
            }
        }
    }

    /// Keeps the last folder and the history for the next picker.
    fn remember(&mut self) {
        self.memory.folder = Some(self.folder.path().to_path_buf());
        if let Some(path) = &self.memory_path {
            let _ = self.memory.write(path);
        }
    }
}

impl Ui {
    /// A file picker on `Layer::Modal`, shown while the app keeps asking
    /// for it. Returns the answer once there is one.
    pub fn pick_file(&mut self, id: Id, request: &PickFile) -> Option<Picked> {
        if id == Id::NONE {
            return None;
        }
        let mut picking = match self.picking.take() {
            Some(picking) if picking.id == id => picking,
            other => {
                let return_focus = other.map_or(self.route.focus, |other| other.return_focus);
                let (waker, memory) = (self.waker.clone(), self.picker_memory.clone());
                Picking::open(id, request, return_focus, waker, memory)
            }
        };
        picking.built = self.builds;
        picking.update();
        self.route.focus = id;
        let input = self.take_typed(id);
        let mut answer = picking.take(input, self.clipboard.as_deref());
        if answer.is_none() {
            answer = self.picker_box(id, &mut picking);
        }
        let Some(picked) = answer else {
            self.picking = Some(picking);
            return None;
        };
        picking.remember();
        self.route.focus = picking.return_focus;
        Some(picked)
    }

    /// Builds the picker's scrim and box, and returns the answer a
    /// click gave.
    fn picker_box(&mut self, id: Id, picking: &mut Picking) -> Option<Picked> {
        let style = Style::large(&self.palette);
        let cell = self.metrics.cell(Face::Menu);
        let (padding, inset) = (style.px(self, style.padding), style.px(self, style.inset));
        let side = padding + inset;
        let fit = |room: i32, cell: i32, most: usize| (room / cell.max(1)).clamp(1, most as i32);
        let grid = Grid {
            cell,
            columns: fit(
                self.window.width - 2 * (padding + side),
                cell.width,
                COLUMNS,
            ) as usize,
            rows: fit(self.window.height - 4 * padding, cell.height, ROWS) as usize,
            origin: Point {
                x: side,
                y: padding,
            },
        };
        let size = Size {
            width: grid.columns as i32 * cell.width + 2 * side,
            height: grid.rows as i32 * cell.height + 2 * padding,
        };
        let rect = Rect {
            x: (self.window.width - size.width).max(0) / 2,
            y: (self.window.height - size.height).max(0) / 2,
            width: size.width,
            height: size.height,
        };
        let palette = &self.palette;
        let colors = Colors {
            foreground: palette.foreground,
            light: palette.light_foreground,
            muted: palette.muted,
            accent: palette.accent,
            cyan: palette.cyan,
            track: palette.background,
        };
        let fill = palette.dark_background;
        let mut clicks = Vec::new();
        self.layer(Layer::Modal, |ui| {
            ui.leaf(Spec {
                width: Length::Fill(1),
                height: Length::Fill(1),
                float: Some(Point { x: 0, y: 0 }),
                look: Look {
                    fill: Some(SCRIM),
                    ..Look::default()
                },
                ..Spec::default()
            });
            ui.panel_filled(id, &style, rect, fill, |ui| {
                let spec = Spec {
                    width: Length::Px(grid.columns as i32 * cell.width),
                    height: Length::Px(grid.rows as i32 * cell.height),
                    float: Some(grid.origin),
                    ..Spec::default()
                };
                ui.group(spec, |ui| {
                    ui.picker_shell(id, picking, grid, colors);
                    ui.picker_tree(picking, grid, colors, &mut clicks);
                    ui.picker_entries(id, picking, grid, colors, &mut clicks);
                });
            });
        });
        if let Some(node) = self.boxes.iter_mut().find(|node| node.id == id) {
            node.types = true;
            node.terminal = true;
        }
        let mut answer = None;
        for click in clicks {
            answer = answer.or(picking.click(click));
        }
        answer
    }

    /// A leaf showing `text` at a cell, `room` cells wide.
    fn cell_text(&mut self, at: Point, room: usize, text: &str, face: Face, color: Rgba) {
        let cell = self.metrics.cell(Face::Menu);
        let spec = Spec {
            width: Length::Px(room as i32 * cell.width),
            height: Length::Px(cell.height),
            face,
            float: Some(at),
            look: Look {
                text: Some(color),
                ..Look::default()
            },
            ..Spec::default()
        };
        self.verbatim(spec, text);
    }

    /// A filled rectangle, for the tree's lines, the caret and the
    /// scroll bar.
    fn fill_rect(&mut self, rect: Rect, color: Rgba, radius: i32) {
        self.leaf(Spec {
            width: Length::Px(rect.width.max(1)),
            height: Length::Px(rect.height.max(1)),
            float: Some(Point {
                x: rect.x,
                y: rect.y,
            }),
            radius,
            look: Look {
                fill: Some(color),
                ..Look::default()
            },
            ..Spec::default()
        });
    }

    /// The scrollback, then the line being typed with its caret.
    fn picker_shell(&mut self, id: Id, picking: &Picking, grid: Grid, colors: Colors) {
        let shown = picking.said.len().min(SHELL_ROWS - 1);
        let first = picking.said.len() - shown;
        for (row, said) in picking.said[first..].iter().enumerate() {
            match said {
                Said::Command {
                    prompt,
                    failed,
                    text,
                } => {
                    let start = self.prompt(row, prompt, *failed, grid, colors.light, colors);
                    let at = grid.at(start, row);
                    self.cell_text(at, grid.columns - start, text, Face::Menu, colors.light);
                }
                Said::Error(text) => self.cell_text(
                    grid.at(0, row),
                    grid.columns,
                    text,
                    Face::Menu,
                    colors.muted,
                ),
                Said::Asked(text) => self.cell_text(
                    grid.at(0, row),
                    grid.columns,
                    text,
                    Face::Menu,
                    colors.light,
                ),
            }
        }
        self.live_line(id, picking, shown, grid, colors);
    }

    /// A prompt on `row`: the folder's name and its mark. Returns the
    /// column the command starts at.
    fn prompt(
        &mut self,
        row: usize,
        name: &str,
        failed: bool,
        grid: Grid,
        color: Rgba,
        colors: Colors,
    ) -> usize {
        let width = columns(name);
        self.cell_text(grid.at(0, row), width, name, Face::Menu, color);
        let mark = if failed { FAILED } else { PROMPT };
        self.cell_text(
            grid.at(width + 1, row),
            1,
            mark,
            Face::MenuBold,
            colors.cyan,
        );
        (width + 3).min(grid.columns)
    }

    /// The line being typed, or the open confirmation, on `row`, scrolled
    /// to keep the caret in view.
    fn live_line(&mut self, id: Id, picking: &Picking, row: usize, grid: Grid, colors: Colors) {
        let composing = self.composing(id).unwrap_or_default().to_string();
        let (start, text, caret) = match &picking.confirm {
            Some(confirm) => {
                let question = format!("{} ", confirm.question(picking.home.as_deref()));
                let caret = question.len();
                (0, question, caret)
            }
            None => {
                let home = picking.home.as_deref();
                let name = prompt_name(picking.folder.path(), home);
                let fg = colors.foreground;
                let start = self.prompt(row, &name, picking.failed, grid, fg, colors);
                let line = &picking.line;
                let text = [
                    &line.text[..line.caret],
                    &composing,
                    &line.text[line.caret..],
                ];
                (start, text.concat(), line.caret + composing.len())
            }
        };
        let room = grid.columns - start;
        let caret_column = columns(&text[..caret]);
        let scroll = (caret_column + 1).saturating_sub(room);
        let shown = from_column(&text, scroll);
        self.cell_text(
            grid.at(start, row),
            room,
            shown,
            Face::Menu,
            colors.foreground,
        );

        let cell = grid.cell;
        let at = grid.at(start + caret_column - scroll, row);
        if !composing.is_empty() {
            let width = columns(&composing) as i32 * cell.width;
            let x = at.x - width;
            let under = Rect {
                x,
                y: at.y + cell.height - 1,
                width,
                height: 1,
            };
            self.fill_rect(under, colors.foreground, 0);
        }
        let caret_rect = Rect {
            x: at.x,
            y: at.y + 1,
            width: (cell.width / 6).max(1),
            height: cell.height - 2,
        };
        if self.route.focus == id
            && let Some(rect) = self.rect(id)
        {
            self.requests.text_input = Some(Rect {
                x: rect.x + grid.origin.x + caret_rect.x,
                y: rect.y + grid.origin.y + caret_rect.y,
                ..caret_rect
            });
        }
        if picking.line.mode == Mode::Normal && picking.confirm.is_none() {
            self.leaf(Spec {
                width: Length::Px(cell.width),
                height: Length::Px(cell.height),
                float: Some(at),
                look: Look {
                    border: Some(colors.accent),
                    ..Look::default()
                },
                ..Spec::default()
            });
        } else {
            self.fill_rect(caret_rect, colors.accent, 0);
        }
    }

    /// The tree's row of folders from the root to the current folder,
    /// with the lists under them.
    fn picker_tree(
        &mut self,
        picking: &Picking,
        grid: Grid,
        colors: Colors,
        clicks: &mut Vec<Click>,
    ) {
        let chain = ancestors(picking.folder.path(), picking.home.as_deref());
        let names: Vec<&str> = chain.iter().map(|(name, _)| name.as_str()).collect();
        let listings: Vec<&[Entry]> = picking.above.iter().map(Folder::entries).collect();
        let nodes = tree(&names, &listings, grid.columns);
        let (cell, half) = (grid.cell, grid.cell.width / 2);
        let path_line = (3 * self.scale as i32 / 240).max(1);
        let middle = grid.at(0, TREE_TOP).y + cell.height / 2;
        let mut edges = Vec::new();
        for (index, node) in nodes.iter().enumerate() {
            let boxed = matches!(node.kind, NodeKind::Current | NodeKind::Collapsed);
            let text_column = node.column + usize::from(boxed);
            let text_width = node.width - 2 * usize::from(boxed);
            let left = text_column as i32 * cell.width - half;
            let right = (text_column + text_width) as i32 * cell.width + half;
            edges.push((left, right));
            let click = match node.kind {
                NodeKind::Root | NodeKind::Folder => {
                    Some(Click::Cd(chain[node.path.start].1.clone()))
                }
                NodeKind::Collapsed => Some(Click::Expand(node.path.clone())),
                NodeKind::Current => None,
            };
            self.keyed(("node", index), |ui| {
                let signal = ui.tree_node(node, text_column, (left, right), grid, colors);
                if signal && let Some(click) = click {
                    clicks.push(click);
                }
            });
        }
        for pair in edges.windows(2) {
            let line = Rect {
                x: pair[0].1,
                y: middle - path_line / 2,
                width: pair[1].0 - pair[0].1,
                height: path_line,
            };
            self.fill_rect(line, colors.light, 0);
        }

        let expanded = (picking.expanded.as_ref())
            .and_then(|range| nodes.iter().find(|node| node.path == *range));
        for (index, node) in nodes.iter().enumerate() {
            if expanded.is_some_and(|expanded| expanded.path != node.path) {
                continue;
            }
            let items = self.tree_items(picking, node, &chain, &names, expanded.is_some(), grid);
            self.keyed(("list", index), |ui| {
                ui.tree_list(node.column, &items, grid, colors, clicks);
            });
        }
    }

    /// One node of the tree's row. Returns whether it was clicked.
    fn tree_node(
        &mut self,
        node: &crate::picker::Node,
        text_column: usize,
        (left, right): (i32, i32),
        grid: Grid,
        colors: Colors,
    ) -> bool {
        let cell = grid.cell;
        let (border, icon, name, face) = match node.kind {
            NodeKind::Root => (None, None, colors.foreground, Face::MenuBold),
            NodeKind::Folder => (None, Some(colors.light), colors.foreground, Face::Menu),
            NodeKind::Current => (
                Some(colors.accent),
                (text_column > node.column && node.width > columns(&node.text) + 2)
                    .then_some(colors.accent),
                colors.accent,
                Face::MenuBold,
            ),
            NodeKind::Collapsed => (Some(colors.muted), None, colors.muted, Face::Menu),
        };
        let clickable = !matches!(node.kind, NodeKind::Current);
        let id = if clickable { self.id("node") } else { Id::NONE };
        let top = grid.at(0, TREE_TOP).y;
        let spec = Spec {
            id,
            width: Length::Px(right - left),
            height: Length::Px(cell.height),
            float: Some(Point { x: left, y: top }),
            radius: Style::large(&self.palette).px(self, 6),
            look: Look {
                border,
                ..Look::default()
            },
            click: clickable,
            cursor: clickable.then_some(Cursor::Pointer),
            ..Spec::default()
        };
        let text_x = text_column as i32 * cell.width - left;
        let signal = self.group(spec, |ui| {
            let mut x = text_x;
            if let Some(color) = icon {
                let at = Point { x, y: 0 };
                ui.cell_text(at, 1, &FOLDER_ICON.to_string(), Face::Menu, color);
                x += ICON as i32 * cell.width;
            }
            let at = Point { x, y: 0 };
            ui.cell_text(at, columns(&node.text), &node.text, face, name);
        });
        signal.clicked
    }

    /// The items under `node`, each with its row under the tree's row and
    /// what a click on it does: up to three, or all of them when the
    /// node's list is expanded.
    fn tree_items(
        &self,
        picking: &Picking,
        node: &crate::picker::Node,
        chain: &[(String, PathBuf)],
        names: &[&str],
        expanded: bool,
        grid: Grid,
    ) -> Vec<(Item, usize, Click)> {
        let start = node.path.start;
        let (items, paths): (Vec<Item>, Vec<PathBuf>) = if node.kind == NodeKind::Collapsed {
            if !expanded {
                return Vec::new();
            }
            (chain[node.path.clone()].iter())
                .map(|(name, path)| {
                    let item = Item {
                        column: 0,
                        text: format!("{name}/"),
                        kind: ItemKind::Folder,
                    };
                    (item, path.clone())
                })
                .unzip()
        } else if expanded {
            let listing = picking.above.get(start).map_or(&[][..], Folder::entries);
            let items = list(listing, names[start + 1], usize::MAX);
            let paths = (items.iter())
                .map(|item| chain[start].1.join(item.text.trim_end_matches('/')))
                .collect();
            (items, paths)
        } else {
            let paths = (node.list.iter())
                .map(|item| chain[start].1.join(item.text.trim_end_matches('/')))
                .collect();
            (node.list.clone(), paths)
        };
        let placed = if expanded {
            spread(items, node.column + ICON, LISTED + 1, grid.columns)
        } else {
            (items.into_iter().enumerate())
                .map(|(row, item)| (item, row))
                .collect()
        };
        (placed.into_iter())
            .enumerate()
            .map(|(i, (item, row))| {
                let click = match item.kind {
                    ItemKind::Folder => Click::Cd(paths[i].clone()),
                    ItemKind::File => Click::Choose(paths[i].clone()),
                    ItemKind::More => Click::Expand(node.path.clone()),
                };
                (item, row, click)
            })
            .collect()
    }

    /// A node's list: a line down from under the node's first cell, a
    /// tick into each item of the first column, and the items.
    fn tree_list(
        &mut self,
        column: usize,
        items: &[(Item, usize, Click)],
        grid: Grid,
        colors: Colors,
        clicks: &mut Vec<Click>,
    ) {
        let cell = grid.cell;
        let thin = (self.scale as i32 / 120).max(1);
        let x = column as i32 * cell.width + cell.width / 2;
        let first_column = column + ICON;
        let first = (items.iter()).filter(|(item, _, _)| item.column == first_column);
        let Some(last_row) = first.clone().map(|(_, row, _)| *row).max() else {
            return;
        };
        let top = grid.at(0, TREE_TOP + 1).y;
        let middle = |row: usize| top + row as i32 * cell.height + cell.height / 2;
        let down = Rect {
            x,
            y: top,
            width: thin,
            height: middle(last_row) - top + thin,
        };
        self.fill_rect(down, colors.muted, 0);
        for (item, row, _) in first {
            let tick = Rect {
                x,
                y: middle(*row),
                width: item.column as i32 * cell.width - cell.width / 4 - x,
                height: thin,
            };
            self.fill_rect(tick, colors.muted, 0);
        }
        for (index, (item, row, click)) in items.iter().enumerate() {
            let color = match item.kind {
                ItemKind::More => colors.muted,
                _ => colors.light,
            };
            let width = columns(&item.text);
            let at = grid.at(item.column, TREE_TOP + 1 + row);
            let mut clicked = false;
            self.keyed(index, |ui| {
                let spec = Spec {
                    id: ui.id("item"),
                    width: Length::Px(width as i32 * cell.width),
                    height: Length::Px(cell.height),
                    float: Some(at),
                    click: true,
                    cursor: Some(Cursor::Pointer),
                    ..Spec::default()
                };
                clicked = ui
                    .group(spec, |ui| {
                        let origin = Point { x: 0, y: 0 };
                        ui.cell_text(origin, width, &item.text, Face::Menu, color);
                    })
                    .clicked;
            });
            if clicked {
                clicks.push(click.clone());
            }
        }
    }

    /// The filters' header, then the entries in columns or one to a
    /// line, or the error that stopped the listing.
    fn picker_entries(
        &mut self,
        id: Id,
        picking: &mut Picking,
        grid: Grid,
        colors: Colors,
        clicks: &mut Vec<Click>,
    ) {
        let typed = picking.typed();
        self.entries_header(&header(&picking.ls, &typed), grid, colors);

        let top = HEADER_ROW + 1;
        let rows = grid.rows.saturating_sub(top).max(1);
        if let Some(error) = picking.folder.error() {
            let shown = crate::picker::shown(picking.folder.path(), picking.home.as_deref());
            let text = format!("ls: cannot read {shown}: {}", error.kind());
            self.cell_text(
                grid.at(0, top),
                grid.columns,
                &text,
                Face::Menu,
                colors.muted,
            );
            return;
        }
        let entries = picking.folder.entries();
        let shown = visible(entries, &picking.ls, &typed);
        let lit = picking.lit();
        let names: Vec<String> = shown.iter().map(|&i| shown_name(&entries[i])).collect();
        let layout = if picking.ls.long {
            None
        } else {
            let widths: Vec<usize> = names.iter().map(|name| ICON + columns(name)).collect();
            Some(Columns::new(&widths, grid.columns))
        };
        let count = layout.as_ref().map_or(shown.len(), |layout| layout.rows);
        let rows_id = Id(hash(id.0, "##entries").max(1));
        if std::mem::take(&mut picking.rewind) {
            self.scroll_rows_to(rows_id, 0);
        }
        if std::mem::take(&mut picking.reveal)
            && let Some(at) = shown
                .iter()
                .position(|&i| Some(&entries[i].name) == lit.as_ref())
        {
            let row = layout.as_ref().map_or(at, |layout| at % layout.rows.max(1));
            self.scroll_to(rows_id, row);
        }

        let long = picking.ls.long.then(|| long_columns(entries, &shown));
        let spec = Spec {
            id: rows_id,
            width: Length::Px(grid.columns as i32 * grid.cell.width),
            height: Length::Px(rows as i32 * grid.cell.height),
            float: Some(grid.at(0, top)),
            ..Spec::default()
        };
        let visible_rows = self
            .rows(spec, count, grid.cell.height, |ui, row| {
                let mut cells = Vec::new();
                match &layout {
                    Some(layout) => {
                        for (column, &start) in layout.starts.iter().enumerate() {
                            if let Some(at) = layout.at(row, column) {
                                cells.push((at, start));
                            }
                        }
                    }
                    None => cells.push((row, long.map_or(0, |long| long.name))),
                }
                for (at, start) in cells {
                    let entry = &entries[shown[at]];
                    if let Some(long) = long {
                        ui.long_details(entry, long, grid, colors);
                    }
                    let lit = lit.as_deref() == Some(entry.name.as_str());
                    let click = if entry.is_folder() {
                        Click::Cd(picking.folder.path().join(&entry.name))
                    } else {
                        Click::Choose(picking.folder.path().join(&entry.name))
                    };
                    ui.keyed(shown[at], |ui| {
                        if ui.entry_cell(entry, &names[at], start, lit, grid, colors) {
                            clicks.push(click);
                        }
                    });
                }
            })
            .visible;
        self.entries_thumb(visible_rows, count, rows, top, grid, colors);
    }

    /// The filters over the entries, with the words `ls` and `typed` dim.
    fn entries_header(&mut self, filters: &str, grid: Grid, colors: Colors) {
        let mut column = 0;
        for part in filters.split(' ') {
            let color = match part {
                "ls" | "typed" => colors.muted,
                _ => colors.light,
            };
            let width = columns(part);
            let at = grid.at(column, HEADER_ROW);
            self.cell_text(at, width, part, Face::Menu, color);
            column += width + 1;
        }
    }

    /// One entry's icon and name at column `start`. Returns whether it
    /// was clicked.
    fn entry_cell(
        &mut self,
        entry: &Entry,
        name: &str,
        start: usize,
        lit: bool,
        grid: Grid,
        colors: Colors,
    ) -> bool {
        let width = ICON + columns(name);
        let (icon_color, name_color, face) = if lit {
            (colors.accent, colors.accent, Face::MenuBold)
        } else {
            (colors.light, colors.foreground, Face::Menu)
        };
        let spec = Spec {
            id: self.id("entry"),
            width: Length::Px(width as i32 * grid.cell.width),
            height: Length::Px(grid.cell.height),
            float: Some(grid.at(start, 0)),
            click: true,
            cursor: Some(Cursor::Pointer),
            ..Spec::default()
        };
        self.group(spec, |ui| {
            let icon = icon(entry).to_string();
            ui.cell_text(grid.at(0, 0), 1, &icon, Face::Menu, icon_color);
            ui.cell_text(grid.at(ICON, 0), columns(name), name, face, name_color);
        })
        .clicked
    }

    /// The size and the date of an entry in the long view.
    fn long_details(&mut self, entry: &Entry, long: Long, grid: Grid, colors: Colors) {
        let size = entry.size.map(size_text).unwrap_or_default();
        let at = grid.at(long.size - columns(&size), 0);
        self.cell_text(at, columns(&size), &size, Face::Menu, colors.light);
        let date = entry.modified.map(date_text).unwrap_or_default();
        let at = grid.at(long.size + 2, 0);
        self.cell_text(at, columns(&date), &date, Face::Menu, colors.light);
    }

    /// A thumb in the box's padding, right of the entries, when they do
    /// not all fit.
    fn entries_thumb(
        &mut self,
        visible: Range<usize>,
        count: usize,
        rows: usize,
        top: usize,
        grid: Grid,
        colors: Colors,
    ) {
        if count <= rows {
            return;
        }
        let cell = grid.cell;
        let style = Style::large(&self.palette);
        let width = style.px(self, 4);
        let x = grid.columns as i32 * cell.width + style.px(self, style.padding);
        let y = grid.at(0, top).y;
        let room = rows as i32 * cell.height;
        let track = Rect {
            x,
            y,
            width,
            height: room,
        };
        self.fill_rect(track, colors.track, width / 2);
        let length = (room as i64 * rows as i64 / count as i64) as i32;
        let thumb = Rect {
            x,
            y: y + (room as i64 * visible.start as i64 / count as i64) as i32,
            width,
            height: length.max(width),
        };
        self.fill_rect(thumb, colors.muted, width / 2);
    }
}

/// Where the long view's columns go: the size right-aligned to end at
/// `size`, the date after it, then the icon and the name at `name`.
#[derive(Clone, Copy)]
struct Long {
    size: usize,
    name: usize,
}

fn long_columns(entries: &[Entry], shown: &[usize]) -> Long {
    let size = (shown.iter())
        .filter_map(|&i| entries[i].size.map(size_text))
        .map(|text| columns(&text))
        .max()
        .unwrap_or(0);
    Long {
        size,
        name: size + 2 + columns("2026-11-26 14:03") + 2,
    }
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::super::test::{self, Frame, chord, click, frames, frames_sized};
    use super::*;
    use crate::folder::tests::scratch_dir;
    use crate::input::{Event, Mods};
    use crate::scene::Shape;

    const WINDOW: Size = Size {
        width: 1200,
        height: 760,
    };

    // at the test's large cell of 12 by 25, the box is 80 by 24 cells
    // with 26 pixels each side and 16 above and below: 1012 by 632,
    // centred at (94, 64), so the grid starts at (120, 80)
    const GRID: Point = Point { x: 120, y: 80 };

    fn cell(column: usize, row: usize) -> (f64, f64) {
        let x = GRID.x + column as i32 * 12 + 6;
        let y = GRID.y + row as i32 * 25 + 12;
        (x as f64, y as f64)
    }

    /// A folder holding `a.pdf`, `b.pdf`, `notes.txt` and a folder `drafts`.
    fn fixture(name: &str) -> PathBuf {
        let dir = scratch_dir(name);
        for file in ["a.pdf", "b.pdf", "notes.txt"] {
            fs::write(dir.join(file), "").unwrap();
        }
        fs::create_dir(dir.join("drafts")).unwrap();
        dir
    }

    fn typed(text: &str) -> Vec<Event> {
        vec![Event::Text(text.to_string())]
    }

    fn press(key: Key) -> Vec<Event> {
        vec![Event::Key(test::key(key))]
    }

    fn shift_tab() -> Vec<Event> {
        let mut key = test::key(Key::Tab);
        key.mods = Mods {
            shift: true,
            ..Mods::default()
        };
        vec![Event::Key(key)]
    }

    /// The frames of a picker in `dir` with each step's events, and the
    /// answers it gave. The picker is asked for until it answers.
    fn pick(
        dir: &Path,
        mode: PickMode,
        pattern: Option<&str>,
        memory: Option<PathBuf>,
        steps: Vec<Vec<Event>>,
    ) -> (Vec<Frame>, Vec<Picked>) {
        let mut answers = Vec::new();
        let mut first = true;
        let steps = std::iter::once(Vec::new()).chain(steps);
        let steps = steps.enumerate().map(|(i, events)| (i as u64, events));
        let frames = frames(WINDOW, steps.collect(), |ui| {
            if first {
                ui.set_picker_memory(memory.clone());
                first = false;
            }
            if !answers.is_empty() {
                return;
            }
            let request = PickFile {
                title: "Pick",
                mode,
                start: dir,
                pattern,
            };
            let id = ui.id("picker");
            answers.extend(ui.pick_file(id, &request));
        });
        (frames, answers)
    }

    fn chosen(paths: &[PathBuf]) -> Vec<Picked> {
        vec![Picked::Chosen(paths.to_vec())]
    }

    /// The colour an entry's name `shown` was drawn in.
    fn color_of(frame: &Frame, shown: &str) -> Rgba {
        let entries = GRID.y + 13 * 25;
        (frame.scene.shapes.iter())
            .find_map(|shape| match shape {
                Shape::Text {
                    text, color, at, ..
                } if text == shown && at.y >= entries => Some(*color),
                _ => None,
            })
            .unwrap_or_else(|| panic!("no text {shown:?}"))
    }

    #[test]
    fn in_open_a_name_and_enter_chooses_the_file() {
        let dir = fixture("pick-open");
        let steps = vec![typed("a.pdf"), press(Key::Enter)];
        let (_, answers) = pick(&dir, PickMode::Open, None, None, steps);
        assert_eq!(answers, chosen(&[dir.join("a.pdf")]));
    }

    #[test]
    fn in_open_many_a_glob_chooses_every_matching_file() {
        let dir = fixture("pick-many");
        let steps = vec![typed("*.pdf"), press(Key::Enter)];
        let (_, answers) = pick(&dir, PickMode::OpenMany, None, None, steps);
        assert_eq!(answers, chosen(&[dir.join("a.pdf"), dir.join("b.pdf")]));
    }

    #[test]
    fn in_folder_a_folder_and_enter_chooses_it_and_a_dot_chooses_the_current_one() {
        let dir = fixture("pick-folder");
        let steps = vec![typed("drafts"), press(Key::Enter)];
        let (_, answers) = pick(&dir, PickMode::Folder, None, None, steps);
        assert_eq!(answers, chosen(&[dir.join("drafts")]));
        let steps = vec![typed("."), press(Key::Enter)];
        let (_, answers) = pick(&dir, PickMode::Folder, None, None, steps);
        assert_eq!(answers, chosen(std::slice::from_ref(&dir)));
    }

    #[test]
    fn in_save_an_existing_file_asks_before_it_is_overwritten() {
        let dir = fixture("pick-save");
        let steps = vec![typed("a.pdf"), press(Key::Enter), typed("x"), typed("y")];
        let (frames, answers) = pick(&dir, PickMode::Save, None, None, steps);
        let question = format!("overwrite {}? [y/N] ", dir.join("a.pdf").display());
        assert!(frames[2].shows(&question));
        assert!(frames[3].shows(&question));
        assert_eq!(answers, chosen(&[dir.join("a.pdf")]));
    }

    #[test]
    fn in_save_no_to_a_new_file_leaves_the_question_and_reply_in_the_scrollback() {
        let dir = fixture("pick-create");
        let steps = vec![typed("new.pdf"), press(Key::Enter), typed("n")];
        let (frames, answers) = pick(&dir, PickMode::Save, None, None, steps);
        let asked = format!("create {}? [y/N] n", dir.join("new.pdf").display());
        assert!(frames[3].shows(&asked));
        assert!(answers.is_empty());
    }

    #[test]
    fn ctrl_c_cancels() {
        let dir = fixture("pick-cancel");
        let steps = vec![typed("a.p"), vec![chord("ctrl+c")]];
        let (_, answers) = pick(&dir, PickMode::Open, None, None, steps);
        assert_eq!(answers, [Picked::Cancelled]);
    }

    #[test]
    fn tab_fills_the_prefix_then_cycles_in_the_order_shown_lighting_the_candidate() {
        let dir = scratch_dir("pick-tab");
        for file in ["chapter10.pdf", "chapter2.pdf", "other.txt"] {
            fs::write(dir.join(file), "").unwrap();
        }
        fs::create_dir(dir.join("Chapters")).unwrap();
        let steps = vec![
            typed("cha"),
            press(Key::Tab),
            press(Key::Tab),
            press(Key::Tab),
            press(Key::Tab),
            shift_tab(),
        ];
        let (frames, _) = pick(&dir, PickMode::Open, None, None, steps);
        let palette = crate::theme::Palette::default();
        assert!(frames[2].shows("Chapter"));
        assert!(frames[3].shows("Chapters/"));
        assert_eq!(color_of(&frames[3], "Chapters/"), palette.accent);
        assert_eq!(color_of(&frames[3], "chapter2.pdf"), palette.foreground);
        assert!(frames[4].shows("chapter2.pdf "));
        assert_eq!(color_of(&frames[4], "chapter2.pdf"), palette.accent);
        assert_eq!(color_of(&frames[5], "chapter10.pdf"), palette.accent);
        assert_eq!(color_of(&frames[6], "chapter2.pdf"), palette.accent);

        // other.txt is filtered out by the prefix, which the header names
        assert!(!frames[4].shows("other.txt"));
        assert!(frames[4].shows("Chapter"));
    }

    #[test]
    fn a_click_on_a_folder_runs_cd_in_the_scrollback_and_a_click_on_a_file_chooses_it() {
        let dir = fixture("pick-click");
        fs::write(dir.join("drafts/plan.txt"), "").unwrap();

        // the entries' row is the 14th, and drafts/ is first
        let (frames, answers) = pick(
            &dir,
            PickMode::Open,
            None,
            None,
            vec![click(cell(3, 13), 1), click(cell(3, 13), 900)],
        );
        assert!(frames[1].shows("cd drafts"));
        assert!(frames[1].shows("plan.txt"));
        assert_eq!(answers, chosen(&[dir.join("drafts/plan.txt")]));
    }

    #[test]
    fn up_and_down_recall_history_lines_that_start_with_what_is_typed() {
        let dir = fixture("pick-history");
        let steps = vec![
            typed("ls -l"),
            press(Key::Enter),
            typed("cd drafts"),
            press(Key::Enter),
            typed("l"),
            press(Key::Up),
            press(Key::Up),
            press(Key::Down),
            press(Key::Down),
        ];
        let (frames, _) = pick(&dir, PickMode::Open, None, None, steps);
        let live = |frame: &Frame, text: &str| {
            (frame.rects_of(text).iter()).any(|rect| rect.y == GRID.y + 2 * 25)
        };
        assert!(live(&frames[5], "l"));

        // the one line starting with l, which a second Up keeps
        assert!(live(&frames[6], "ls -l"));
        assert!(live(&frames[7], "ls -l"));

        // Down past the newest goes back to what was typed
        assert!(live(&frames[8], "l"));
        assert!(live(&frames[9], "l"));
    }

    #[test]
    fn escape_goes_to_normal_mode_where_vi_keys_edit_the_line() {
        let dir = fixture("pick-vi");
        let steps = vec![
            typed("cd draftsx"),
            press(Key::Escape),
            typed("x"),
            typed("0cwls"),
            press(Key::Escape),
            typed("u"),
        ];
        let (frames, _) = pick(&dir, PickMode::Open, None, None, steps);
        assert!(frames[3].shows("cd drafts"));
        assert!(frames[4].shows("ls drafts"));
        assert!(frames[6].shows("cd drafts"));
    }

    #[test]
    fn the_pattern_shows_as_an_ls_line_and_filters_the_entries() {
        let dir = fixture("pick-pattern");
        let (frames, _) = pick(&dir, PickMode::Open, Some("*.pdf"), None, vec![]);
        let frame = &frames[0];
        assert!(frame.shows("ls *.pdf"));
        assert!(frame.shows("a.pdf"));
        assert!(!frame.shows("notes.txt"));
        assert_eq!(frame.rect_of("*.pdf").y, GRID.y + HEADER_ROW as i32 * 25);
        assert_eq!(frame.rect_of("*.pdf").x, GRID.x + 3 * 12);
    }

    #[test]
    fn the_tree_and_the_entries_sit_on_the_grid_at_a_known_size() {
        let dir = scratch_dir("pick-layout");
        fs::write(dir.join("x1"), "").unwrap();
        let here = dir.join("here");
        fs::create_dir(&here).unwrap();
        for i in 0..30 {
            fs::write(here.join(format!("f{i:02}.txt")), "").unwrap();
        }
        let (frames, _) = pick(&here, PickMode::Open, None, None, vec![]);
        let frame = &frames[0];

        // the current folder ends a cell inside the grid's right edge
        let tree_row = GRID.y + TREE_TOP as i32 * 25;
        let name = (frame.rects_of("here").into_iter())
            .find(|rect| rect.y == tree_row)
            .unwrap();
        assert_eq!(name.x + name.width, GRID.x + 79 * 12);

        // the parent's list starts under its name, on the row below
        let parent = dir.file_name().unwrap().to_string_lossy().into_owned();
        let item = frame.rect_of("x1");
        assert_eq!(item.x, frame.rect_of(&parent).x);
        assert_eq!(item.y, GRID.y + (TREE_TOP + 1) as i32 * 25);

        // 30 names 9 cells wide fit 7 across in 80 cells, in 5 rows
        // going down each column, so f05 heads the second
        let first = frame.rect_of("f00.txt");
        assert_eq!((first.x, first.y), (GRID.x + 24, GRID.y + 13 * 25));
        let second = frame.rect_of("f05.txt");
        assert_eq!(second.y, first.y);
        assert!(second.x > first.x);
    }

    #[test]
    fn ls_dash_l_shows_one_entry_to_a_line_with_its_size_and_date() {
        let dir = scratch_dir("pick-long");
        fs::write(dir.join("a.txt"), "abc").unwrap();
        fs::write(dir.join("b.txt"), "").unwrap();
        let steps = vec![typed("ls -l"), press(Key::Enter)];
        let (frames, _) = pick(&dir, PickMode::Open, None, None, steps);
        let frame = &frames[2];
        let (a, b) = (frame.rect_of("a.txt"), frame.rect_of("b.txt"));
        // a size 3 cells wide, the date and the icon go before the name
        assert_eq!((a.x, b.x), (GRID.x + 25 * 12, GRID.x + 25 * 12));
        assert_eq!(b.y, a.y + 25);
        assert_eq!(frame.rect_of("3 B").x, GRID.x);
        assert!(frame.shows("ls -l"));
    }

    #[test]
    fn a_click_on_a_lists_count_shows_the_rest_of_that_folder() {
        let dir = scratch_dir("pick-more");
        for i in 1..=5 {
            fs::write(dir.join(format!("a{i}")), "").unwrap();
        }
        let here = dir.join("here");
        fs::create_dir(&here).unwrap();
        let (frames, _) = pick(&here, PickMode::Open, None, None, vec![]);
        assert!(!frames[0].shows("a4"));
        let more = frames[0].rect_of("(+2)");
        let at = (more.x as f64 + 6.0, more.y as f64 + 12.0);
        let (frames, _) = pick(&here, PickMode::Open, None, None, vec![click(at, 1)]);
        assert!(frames[1].shows("a4"));
        assert!(frames[1].shows("a5"));
        assert!(!frames[1].shows("(+2)"));
    }

    #[test]
    fn a_folder_una_may_not_read_shows_its_error_in_place_of_the_entries() {
        use std::os::unix::fs::PermissionsExt;
        let dir = scratch_dir("pick-locked");
        let locked = dir.join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::read_dir(&locked).is_ok() {
            return;
        }
        let steps = vec![typed("cd locked"), press(Key::Enter)];
        let (frames, _) = pick(&dir, PickMode::Open, None, None, steps);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        let error = format!("ls: cannot read {}: permission denied", locked.display());
        assert!(frames[2].shows(&error));
    }

    #[test]
    fn the_picker_remembers_its_folder_and_history_for_the_next_one() {
        let dir = fixture("pick-memory");
        let memory = dir.join("state/una/picker");
        let steps = vec![typed("cd drafts"), press(Key::Enter), vec![chord("ctrl+c")]];
        pick(&dir, PickMode::Open, None, Some(memory.clone()), steps);
        let kept = Memory::read(&memory);
        assert_eq!(kept.folder, Some(dir.join("drafts")));
        assert_eq!(kept.history, ["cd drafts"]);

        let (frames, _) = pick(&dir, PickMode::Open, None, Some(memory), vec![]);
        assert_eq!(frames[0].rect_of("drafts").x, GRID.x);
    }

    /// The frames of an `Open` picker in `dir` filtered to `*.pdf`, one
    /// for each window size, with no events.
    fn sized(dir: &Path, windows: &[Size]) -> Vec<Frame> {
        let steps = (windows.iter().enumerate())
            .map(|(i, &window)| (window, i as u64, Vec::new()))
            .collect();
        frames_sized([None, None], steps, |ui| {
            let request = PickFile {
                title: "Pick",
                mode: PickMode::Open,
                start: dir,
                pattern: Some("*.pdf"),
            };
            let id = ui.id("picker");
            ui.pick_file(id, &request);
        })
    }

    /// A folder of `count` PDFs, chapter10.pdf on, each 15 cells wide
    /// with its icon, so 4 go across 80 cells.
    fn chapters(name: &str, count: usize) -> PathBuf {
        let dir = scratch_dir(name);
        for i in 0..count {
            fs::write(dir.join(format!("chapter{}.pdf", 10 + i)), "").unwrap();
        }
        dir
    }

    /// The rows of entries drawn whole above `bottom`, the grid's lower
    /// edge, counted down the first column.
    fn rows_shown(frame: &Frame, count: usize, bottom: i32) -> usize {
        let drawn = |i: usize| {
            let rects = frame.rects_of(&format!("chapter{}.pdf", 10 + i));
            rects.iter().any(|rect| rect.y + 25 <= bottom)
        };
        (0..count).take_while(|&i| drawn(i)).count()
    }

    /// Whether a scroll bar's thumb is drawn at the grid's right, which
    /// starts at `right`.
    fn thumb(frame: &Frame, right: i32) -> bool {
        let muted = crate::theme::Palette::default().muted;
        (frame.scene.shapes.iter()).any(|shape| match shape {
            Shape::Rounded { rect, fill, .. } => *fill == muted && rect.x == right + 16,
            _ => false,
        })
    }

    #[test]
    fn the_entries_fill_the_rows_under_the_header_and_scroll_past_them() {
        // 24 rows leave 11 for the entries under the header
        let dir = chapters("pick-rows-fit", 44);
        let bottom = GRID.y + 24 * 25;
        let frame = &sized(&dir, &[WINDOW])[0];
        assert_eq!(rows_shown(frame, 11, bottom), 11);
        assert!(!thumb(frame, GRID.x + 960));

        // 60 names need 15 rows, so 11 show and a scroll bar with them
        let dir = chapters("pick-rows-more", 60);
        let frame = &sized(&dir, &[WINDOW])[0];
        assert_eq!(rows_shown(frame, 15, bottom), 11);
        assert!(thumb(frame, GRID.x + 960));
    }

    #[test]
    fn a_box_shrunk_to_fit_the_window_shows_the_rows_it_has_room_for() {
        // 560 - 64 pixels hold 19 rows of 25, leaving 6 for the
        // entries; the box is 507 high, so the grid starts at 26 + 16
        let small = Size {
            width: 1200,
            height: 560,
        };
        let dir = chapters("pick-rows-small", 60);
        let frame = &sized(&dir, &[small, small])[1];
        assert_eq!(rows_shown(frame, 15, 42 + 19 * 25), 6);
        assert!(thumb(frame, GRID.x + 960));
    }

    #[test]
    fn after_the_window_grows_the_entries_fill_the_new_room_in_that_frame() {
        let small = Size {
            width: 1200,
            height: 480,
        };
        let dir = chapters("pick-rows-grow", 44);
        // 16 rows at 480, 3 of them for the entries, in a grid from 40
        let frames = sized(&dir, &[small, small, WINDOW]);
        assert_eq!(rows_shown(&frames[1], 11, 40 + 16 * 25), 3);
        assert_eq!(rows_shown(&frames[2], 11, GRID.y + 24 * 25), 11);
    }
}
