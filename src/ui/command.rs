use super::field::{FieldState, Selection};
use super::overlay::{Row, SCRIM, move_selection, pointer_moved, row_text};
use super::route::Typed;
use super::{Id, Layer, Length, Look, Spec, Style, Ui, hash};
use crate::grid::{Point, Rect};
use crate::input::{Chord, Event, Key, KeyEvent};
use crate::text::tail;

/// The id and title of una's own command, which opens the palette.
const PALETTE_ID: &str = "palette.open";
const PALETTE_TITLE: &str = "Command palette";
const PALETTE_CHORD: &str = "ctrl+shift+p";

/// The columns of text the palette's rows have room for.
const PALETTE_COLUMNS: i32 = 40;

/// The most rows the palette shows at once.
const PALETTE_ROWS: usize = 10;

/// The id of the palette's box.
fn palette_box() -> Id {
    Id(hash(0, "##command palette").max(1))
}

/// The id of the palette's field.
fn palette_field() -> Id {
    Id(hash(palette_box().0, "##filter").max(1))
}

/// A command one build declared.
pub(super) struct Command {
    pub id: String,
    pub title: String,
    pub chord: Option<Chord>,

    /// The index in `Ui::groups` of the group it was declared in.
    pub group: Option<usize>,

    /// The number of palette rows declared before it.
    pub declared: usize,
}

/// A command group one build declared.
pub(super) struct Group {
    title: String,

    /// The index in `Ui::groups` of the group it was declared in.
    parent: Option<usize>,

    /// The number of palette rows declared before it.
    declared: usize,
}

/// A completion one build declared.
pub(super) struct Completion {
    title: String,

    /// The text it puts in the palette's field.
    query: String,

    /// The index in `Ui::groups` of the group it was declared in.
    group: Option<usize>,

    /// The number of palette rows declared before it.
    declared: usize,
}

/// What choosing a row of the palette does.
#[derive(Clone, PartialEq)]
enum Chosen {
    /// Runs the command with this id.
    Run(String),

    /// Opens the group with this title.
    Open(String),

    /// Puts this text in the field.
    Complete(String),
}

/// What a build of the palette picked.
#[derive(Default)]
struct Picked {
    /// The id of the command to run.
    run: Option<String>,
    closed: bool,
}

/// The open command palette.
pub(super) struct CommandPalette {
    filter: String,
    selected: usize,

    /// The titles of the open groups, outermost first.
    path: Vec<String>,

    /// The build that put text in the field. The build after it selects
    /// the first command declared from that text.
    filled: Option<u64>,

    /// The focus before the palette opened, given back when it closes.
    return_focus: Id,
}

impl Ui {
    /// Declares a command for this frame, with `title` shown in the
    /// palette. Returns true when it was run. A chord the settings give
    /// `id`, a dotted name such as `pane.zoom`, replaces `chord`, and
    /// settings that unbind `id` leave it with none.
    ///
    /// # Panics
    ///
    /// In a debug build, when `chord` does not parse or another command of
    /// this frame has `id`. A release build ignores the chord, or the
    /// second command.
    pub fn command(&mut self, id: &str, title: &str, chord: Option<&str>) -> bool {
        let written = chord.and_then(|text| {
            let parsed = Chord::parse(text);
            if parsed.is_none() && cfg!(debug_assertions) {
                panic!("the chord {text:?} of the command {id:?} does not parse");
            }
            parsed
        });
        if self.commands.iter().any(|command| command.id == id) {
            if cfg!(debug_assertions) {
                panic!("two commands in one frame have the id {id:?}");
            }
            return false;
        }
        let chord = self.chords.get(id).copied().unwrap_or(written);
        self.commands.push(Command {
            id: id.to_string(),
            title: title.to_string(),
            chord,
            group: self.group,
            declared: self.declared(),
        });
        self.running.as_deref() == Some(id)
    }

    /// Declares a group of commands, shown in the palette as one row with
    /// `title` that opens the commands `children` declares. Their chords
    /// run them whether or not the group is open.
    pub fn command_group(&mut self, title: &str, children: impl FnOnce(&mut Ui)) {
        let parent = self.group;
        let found =
            (self.groups.iter()).position(|group| group.parent == parent && group.title == title);
        let index = found.unwrap_or_else(|| {
            self.groups.push(Group {
                title: title.to_string(),
                parent,
                declared: self.declared(),
            });
            self.groups.len() - 1
        });
        self.group = Some(index);
        children(self);
        self.group = parent;
    }

    /// Declares a row of the palette with `title` that puts `query` in the
    /// palette's field, with the caret at its end, and keeps the palette
    /// open. Choosing the row does it, and so does Tab while it is selected.
    pub fn completion(&mut self, title: &str, query: &str) {
        self.completions.push(Completion {
            title: title.to_string(),
            query: query.to_string(),
            group: self.group,
            declared: self.declared(),
        });
    }

    /// The text typed into the palette, inside the children of the group
    /// the palette shows, and in the build where a command chosen there
    /// runs. While an app reads it, the palette lists that group's
    /// commands unfiltered.
    pub fn palette_query(&self) -> Option<&str> {
        let open = (self.command_palette.as_ref()).or(self.running_from.as_ref())?;
        if open.path.is_empty() || !self.group_is(self.group, &open.path) {
            return None;
        }
        if self.query_read.get().is_none() {
            self.query_read.set(Some(self.declared()));
        }
        Some(&open.filter)
    }

    /// Opens the command palette.
    pub fn open_palette(&mut self) {
        if self.command_palette.is_some() {
            return;
        }
        self.command_palette = Some(CommandPalette {
            filter: String::new(),
            selected: 0,
            path: Vec::new(),
            filled: None,
            return_focus: self.route.focus,
        });
    }

    /// Opens the command palette inside the groups with the titles
    /// `groups`, outermost first, with `text` in its field and the caret at
    /// its end. Where the next build declares no group on that path, the
    /// palette opens in the deepest group it found.
    pub fn open_palette_in(&mut self, groups: &[&str], text: &str) {
        let mut open = self.command_palette.take().unwrap_or(CommandPalette {
            filter: String::new(),
            selected: 0,
            path: Vec::new(),
            filled: None,
            return_focus: self.route.focus,
        });
        open.path = groups.iter().map(|title| title.to_string()).collect();
        self.fill_palette(&mut open, text.to_string());
        self.command_palette = Some(open);
    }

    /// The number of commands, groups and completions this build has
    /// declared.
    fn declared(&self) -> usize {
        self.commands.len() + self.groups.len() + self.completions.len()
    }

    /// The chords the settings give to commands, by id. `None` unbinds the
    /// command.
    pub fn set_chords(&mut self, keys: Vec<(String, Option<Chord>)>) {
        self.chords = keys.into_iter().collect();
    }

    /// Whether `group` is the group at `path`, given as titles from the
    /// outermost.
    fn group_is(&self, mut group: Option<usize>, path: &[String]) -> bool {
        for title in path.iter().rev() {
            let Some(index) = group else {
                return false;
            };
            if self.groups[index].title != *title {
                return false;
            }
            group = self.groups[index].parent;
        }
        group.is_none()
    }

    /// The index of the group at `path`, or `None` for the top level and
    /// for a path this build declared no group at.
    fn group_at(&self, path: &[String]) -> Option<usize> {
        (0..self.groups.len()).find(|&index| self.group_is(Some(index), path))
    }

    /// What each row of the palette chooses, and its title: the groups,
    /// commands and completions declared in `group`, in the order they were
    /// declared, that hold `filter` in their title in any case.
    fn palette_rows(&self, group: Option<usize>, filter: &str) -> Vec<(Chosen, String)> {
        let filter = if self.query_read.get().is_some() {
            String::new()
        } else {
            filter.to_lowercase()
        };
        let holds = |title: &str| title.to_lowercase().contains(&filter);
        let groups = (self.groups.iter())
            .filter(|inner| inner.parent == group && holds(&inner.title))
            .map(|inner| {
                (
                    inner.declared,
                    Chosen::Open(inner.title.clone()),
                    &inner.title,
                )
            });
        let commands = (self.commands.iter())
            .filter(|command| command.group == group && holds(&command.title))
            .map(|command| {
                (
                    command.declared,
                    Chosen::Run(command.id.clone()),
                    &command.title,
                )
            });
        let completions = (self.completions.iter())
            .filter(|completion| completion.group == group && holds(&completion.title))
            .map(|completion| {
                let chosen = Chosen::Complete(completion.query.clone());
                (completion.declared, chosen, &completion.title)
            });
        let mut rows: Vec<_> = groups.chain(commands).chain(completions).collect();
        rows.sort_by_key(|(declared, _, _)| *declared);
        (rows.into_iter())
            .map(|(_, chosen, title)| (chosen, title.clone()))
            .collect()
    }

    /// Declares una's own command, and builds the palette while it is open.
    pub(super) fn build_palette(&mut self) {
        if self.command(PALETTE_ID, PALETTE_TITLE, Some(PALETTE_CHORD)) {
            self.open_palette();
        }
        self.running_from = None;
        let Some(mut open) = self.command_palette.take() else {
            return;
        };
        let id = palette_box();
        let pressed_outside = (self.events.iter()).any(|event| match event {
            Event::PointerButton {
                pressed: true, at, ..
            } => self.rect(id).is_some_and(|rect| !rect.contains(at.0, at.1)),
            _ => false,
        });
        if pressed_outside {
            self.route.focus = open.return_focus;
            return;
        }
        while !open.path.is_empty() && self.group_at(&open.path).is_none() {
            open.path.pop();
        }
        let style = Style::large(&self.palette);
        let shown = (self.palette_rows(self.group_at(&open.path), &open.filter)).len();
        let rows = shown.clamp(1, PALETTE_ROWS);
        let rect = self.palette_rect(&style, rows, !open.path.is_empty());
        let mut picked = Picked::default();
        self.style(style, |ui| {
            ui.layer(Layer::Modal, |ui| {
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
                ui.panel(id, &style, rect, |ui| {
                    picked = ui.palette_body(id, &style, &mut open);
                });
            });
        });
        if picked.run.is_none() && !picked.closed {
            if open.filled.is_some() {
                self.requests.again = true;
            }
            self.command_palette = Some(open);
            return;
        }
        self.route.focus = open.return_focus;
        if picked.run.is_some() {
            self.route.run = picked.run;

            // the command runs in the next build, where the
            // group that declared it from the query must see
            // the same query to declare it again
            self.running_from = Some(open);
        }
    }

    /// The palette's path of groups, field and rows, inside the palette's
    /// box with this id.
    fn palette_body(&mut self, id: Id, style: &Style, open: &mut CommandPalette) -> Picked {
        let field = palette_field();
        let rows_id = Id(hash(id.0, "##rows").max(1));
        self.route.focus = field;
        let moves = self.take_moves(field);
        let tabbed = self.take_tabs(field);
        let mut left = None;
        for _ in 0..self.take_backspaces(field, open.filter.is_empty()) {
            left = open.path.pop().or(left);
        }
        if !open.path.is_empty() {
            let path = tail(&open.path.join(" › "), PALETTE_COLUMNS as usize);
            self.muted_row(style, &path);
        }
        let signal = self.field(field, &mut open.filter, "type to search");
        if signal.changed {
            open.selected = 0;
        }
        let rows = self.palette_rows(self.group_at(&open.path), &open.filter);
        if let Some(title) = left {
            let came_from = Chosen::Open(title);
            open.selected = (rows.iter())
                .position(|(chosen, _)| *chosen == came_from)
                .unwrap_or(0);
            self.scroll_to(rows_id, open.selected);
        }
        if open.filled.is_some_and(|build| build < self.builds) {
            open.filled = None;
            open.selected = self.first_from_query(&rows).unwrap_or(0);
            self.scroll_to(rows_id, open.selected);
        }
        let mut moved = false;
        for key in &moves {
            moved |= move_selection(key, &mut open.selected, rows.len());
        }
        open.selected = open.selected.min(rows.len().saturating_sub(1));
        if moved {
            self.scroll_to(rows_id, open.selected);
        }
        let mut chosen = (rows.get(open.selected))
            .filter(|(chosen, _)| {
                signal.submitted || (tabbed && matches!(chosen, Chosen::Complete(_)))
            })
            .map(|(chosen, _)| chosen.clone());
        self.rule(style, style.rule_above, style.rule_below);
        if rows.is_empty() {
            self.muted_row(style, "no matches");
        } else {
            let hovering = pointer_moved(&self.events);
            let row_height = style.px(self, style.row);
            let list = Spec {
                id: rows_id,
                width: Length::Fill(1),
                height: Length::Px(row_height * rows.len().min(PALETTE_ROWS) as i32),
                ..Spec::default()
            };
            self.rows(list, rows.len(), row_height, |ui, index| {
                let (choice, title) = &rows[index];
                let row = Row {
                    icon: None,
                    label: title,
                    destructive: false,
                    available: true,
                    selected: index == open.selected,
                    opens: matches!(choice, Chosen::Open(_)),
                };
                let id = ui.id("command");
                let signal = ui.overlay_row(style, id, &row);
                if signal.hovered && hovering {
                    open.selected = index;
                }
                if signal.clicked {
                    chosen.get_or_insert_with(|| choice.clone());
                }
            });
        }
        let mut picked = Picked {
            run: None,
            closed: signal.cancelled,
        };
        match chosen {
            Some(Chosen::Run(id)) => picked.run = Some(id),
            Some(Chosen::Open(title)) => {
                open.path.push(title);
                open.filter.clear();
                open.selected = 0;
            }
            Some(Chosen::Complete(query)) => self.fill_palette(open, query),
            None => {}
        }
        picked
    }

    /// Puts `text` in the palette's field with the caret at its end.
    fn fill_palette(&mut self, open: &mut CommandPalette, text: String) {
        let field = palette_field();
        let state = self.state::<FieldState>(field);
        let selection = Selection::at(text.len());
        self.set_state(field, FieldState { selection, ..state });
        open.filter = text;
        open.selected = 0;
        open.filled = Some(self.builds);
    }

    /// The index in `rows` of the first command declared after the app
    /// read `Ui::palette_query`.
    fn first_from_query(&self, rows: &[(Chosen, String)]) -> Option<usize> {
        let read = self.query_read.get()?;
        let from_query = |id: &str| {
            (self.commands.iter()).any(|command| command.id == id && command.declared >= read)
        };
        (rows.iter()).position(|(chosen, _)| matches!(chosen, Chosen::Run(id) if from_query(id)))
    }

    /// The Up and Down presses meant for the box with this id, if it has
    /// focus. They are removed, so the field does not see them.
    fn take_moves(&mut self, id: Id) -> Vec<KeyEvent> {
        let mut moves = Vec::new();
        if self.route.focus != id {
            return moves;
        }
        self.route.input.retain(|typed| match typed {
            Typed::Key(key) if matches!(key.key, Key::Up | Key::Down) => {
                moves.push(key.clone());
                false
            }
            _ => true,
        });
        moves
    }

    /// Whether Tab was pressed without Shift on the box with this id, if it
    /// has focus. Tab goes to the box in place of moving focus, and the
    /// presses are removed.
    fn take_tabs(&mut self, id: Id) -> bool {
        self.tab_takers.insert(id);
        let mut tabbed = false;
        if self.route.focus != id {
            return tabbed;
        }
        self.route.input.retain(|typed| match typed {
            Typed::Key(key) if key.key == Key::Tab => {
                tabbed |= !key.mods.shift;
                false
            }
            _ => true,
        });
        tabbed
    }

    /// The number of Backspace presses meant for the field with this id, if
    /// it has focus, that come while it is `empty` and before anything else
    /// typed. They are removed, so the field does not see them.
    fn take_backspaces(&mut self, id: Id, mut empty: bool) -> usize {
        let mut backspaces = 0;
        if self.route.focus != id {
            return backspaces;
        }
        self.route.input.retain(|typed| match typed {
            Typed::Key(key) if empty && key.key == Key::Backspace => {
                backspaces += 1;
                false
            }
            _ => {
                empty = false;
                true
            }
        });
        backspaces
    }

    /// The palette's box with room for `rows` rows, and for the path of
    /// groups when `path` is true: centred across the window, a seventh of
    /// the way down, and no larger than the window.
    fn palette_rect(&self, style: &Style, rows: usize, path: bool) -> Rect {
        let cell = self.metrics.cell(style.face);
        let px = |length| style.px(self, length);
        let (padding, row, line) = (px(style.padding), px(style.row), self.line_of(style));

        let field = row + px(style.rule_above) + line + px(style.rule_below);
        let list = (rows + usize::from(path)) as i32 * row;
        let width = PALETTE_COLUMNS * cell.width + 2 * (padding + px(style.inset));
        let height = 2 * padding + field + list;
        let (width, height) = (width.min(self.window.width), height.min(self.window.height));
        Rect {
            x: (self.window.width - width).max(0) / 2,
            y: (self.window.height / 7)
                .min(self.window.height - height)
                .max(0),
            width,
            height,
        }
    }

    /// The width of a rule in `style`.
    fn line_of(&self, style: &Style) -> i32 {
        (self.metrics.cell(style.face).width / 8).max(1)
    }

    /// A rule across the parent, `above` and `below` pixels at the style's
    /// mockup from what is either side of it.
    fn rule(&mut self, style: &Style, above: i32, below: i32) {
        self.space(Length::Px(style.px(self, above)));
        self.leaf(Spec {
            width: Length::Fill(1),
            height: Length::Px(self.line_of(style)),
            look: Look {
                fill: Some(self.palette.selection),
                ..Look::default()
            },
            ..Spec::default()
        });
        self.space(Length::Px(style.px(self, below)));
    }

    /// `text`, greyed, in a box one row of `style` high.
    fn muted_row(&mut self, style: &Style, text: &str) {
        let cell = self.metrics.cell(style.face);
        let (inset, row) = (style.px(self, style.inset), style.px(self, style.row));
        let top = (row - cell.height) / 2;
        let muted = self.palette.muted;
        self.leaf(Spec {
            height: Length::Px(row - top),
            pad: [inset, top, inset, 0],
            ..row_text(text, style.face, Length::Fill(1), muted)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{Frame, chord, click, frames, key};
    use super::super::*;
    use crate::input::{Event, Key, KeyEvent};

    const WINDOW: Size = Size {
        width: 800,
        height: 600,
    };

    fn press(pressed: Key) -> Event {
        Event::Key(key(pressed))
    }

    fn typed(character: char) -> Event {
        Event::Key(KeyEvent {
            text: Some(character.to_string()),
            ..key(Key::Char(character))
        })
    }

    #[test]
    fn a_chord_runs_its_command_in_the_build_after_the_press_and_only_once() {
        let mut runs = Vec::new();
        let steps = vec![(0, vec![]), (1, vec![chord("ctrl+o")]), (2, vec![])];
        frames(WINDOW, steps, |ui| {
            runs.push(ui.command("file.open", "Open a file", Some("ctrl+o")));
        });
        assert_eq!(runs, [false, false, true, false]);
    }

    #[test]
    fn a_plain_key_goes_to_a_focused_field_before_the_key_map_and_a_ctrl_key_does_not() {
        let mut text = String::new();
        let mut runs = Vec::new();
        let steps = vec![
            (0, vec![]),
            (1, vec![typed('x')]),
            (2, vec![press(Key::Tab)]),
            (3, vec![typed('x'), typed('x')]),
            (4, vec![chord("ctrl+k")]),
        ];
        frames(WINDOW, steps, |ui| {
            if ui.command("mark", "Mark", Some("x")) {
                runs.push("Mark");
            }
            if ui.command("clear", "Clear", Some("ctrl+k")) {
                runs.push("Clear");
            }
            let id = ui.id("field");
            ui.field(id, &mut text, "");
        });
        assert_eq!(runs, ["Mark", "Clear"]);
        assert_eq!(text, "xx");
    }

    #[test]
    fn a_key_that_matches_no_chord_goes_to_the_focused_box() {
        let mut keys = Vec::new();
        let mut runs = 0;
        let steps = vec![
            (0, vec![]),
            (1, vec![press(Key::Tab)]),
            (2, vec![chord("ctrl+p"), chord("ctrl+o")]),
        ];
        frames(WINDOW, steps, |ui| {
            if ui.command("file.open", "Open a file", Some("ctrl+o")) {
                runs += 1;
            }
            let list = ui.leaf(Spec {
                id: ui.id("list"),
                focus: true,
                ..Spec::default()
            });
            keys.extend(ui.take_keys(list.id).into_iter().map(|key| key.key));
        });
        assert_eq!(keys, [Key::Char('p')]);
        assert_eq!(runs, 1);
    }

    #[test]
    fn a_command_that_stops_being_declared_neither_runs_nor_is_listed() {
        let mut runs = 0;
        let mut keys = 0;
        let mut offered = true;
        let steps = vec![
            (0, vec![]),
            (1, vec![press(Key::Tab)]),
            (2, vec![]),
            (3, vec![chord("ctrl+o")]),
            (4, vec![chord("ctrl+shift+p")]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            if ui.now_ms() == 2 {
                offered = false;
            }
            if offered && ui.command("file.open", "Open a file", Some("ctrl+o")) {
                runs += 1;
            }
            let list = ui.leaf(Spec {
                id: ui.id("list"),
                focus: true,
                ..Spec::default()
            });
            keys += ui.take_keys(list.id).len();
        });
        assert_eq!(runs, 0);
        assert_eq!(keys, 1);
        assert!(frames[4].shows("Command palette"));
        assert!(!frames[4].shows("Open a file"));
    }

    #[test]
    fn the_first_of_two_commands_with_one_chord_runs() {
        let mut runs = Vec::new();
        frames(
            WINDOW,
            vec![(0, vec![]), (1, vec![chord("ctrl+o")])],
            |ui| {
                if ui.command("file.open", "Open a file", Some("ctrl+o")) {
                    runs.push("Open a file");
                }
                if ui.command("folder.open", "Open a folder", Some("ctrl+o")) {
                    runs.push("Open a folder");
                }
            },
        );
        assert_eq!(runs, ["Open a file"]);
    }

    #[test]
    fn a_chord_from_the_settings_replaces_the_one_in_the_code() {
        let mut runs = 0;
        let steps = vec![
            (0, vec![]),
            (1, vec![chord("ctrl+o")]),
            (2, vec![chord("alt+o")]),
        ];
        frames(WINDOW, steps, |ui| {
            let keys = vec![("file.open".to_string(), Chord::parse("alt+o"))];
            ui.set_chords(keys);
            if ui.command("file.open", "Open a file", Some("ctrl+o")) {
                runs += 1;
            }
        });
        assert_eq!(runs, 1);
    }

    #[test]
    fn settings_that_unbind_a_command_leave_it_with_no_chord() {
        let mut runs = 0;
        let steps = vec![(0, vec![]), (1, vec![chord("ctrl+o")])];
        frames(WINDOW, steps, |ui| {
            ui.set_chords(vec![("file.open".to_string(), None)]);
            if ui.command("file.open", "Open a file", Some("ctrl+o")) {
                runs += 1;
            }
        });
        assert_eq!(runs, 0);
    }

    #[test]
    #[should_panic(expected = "two commands in one frame")]
    fn two_commands_with_one_id_panic_in_a_debug_build() {
        frames(WINDOW, vec![(0, vec![])], |ui| {
            ui.command("file.open", "Open a file", None);
            ui.command("file.open", "Open the file", None);
        });
    }

    #[test]
    fn two_commands_with_one_title_are_both_listed_and_each_runs_by_its_id() {
        let mut runs = Vec::new();
        let steps = vec![
            (0, vec![]),
            (1, vec![chord("ctrl+shift+p")]),
            (2, vec![press(Key::Down)]),
            (3, vec![press(Key::Enter)]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            if ui.command("file.open", "Open", Some("ctrl+o")) {
                runs.push("file.open");
            }
            if ui.command("folder.open", "Open", Some("alt+o")) {
                runs.push("folder.open");
            }
        });
        assert_eq!(frames[1].rects_of("Open").len(), 2);
        assert_eq!(runs, ["folder.open"]);
    }

    #[test]
    #[should_panic(expected = "does not parse")]
    fn a_chord_that_does_not_parse_panics_in_a_debug_build() {
        frames(WINDOW, vec![(0, vec![])], |ui| {
            ui.command("file.open", "Open a file", Some("ctrl+nope"));
        });
    }

    const COMMANDS: [(&str, &str, Option<&str>); 3] = [
        ("file.open", "Open a file", Some("ctrl+o")),
        ("file.save", "Save the File", None),
        ("pane.close", "Close the pane", None),
    ];

    /// The frames of `steps` over an app that declares `COMMANDS`, with the
    /// palette opened in the second frame, and the commands run.
    fn palette(steps: Vec<(u64, Vec<Event>)>) -> (Vec<Frame>, Vec<&'static str>) {
        let mut runs = Vec::new();
        let mut all = vec![(0, vec![]), (1, vec![chord("ctrl+shift+p")])];
        all.extend(steps);
        let frames = frames(WINDOW, all, |ui| {
            for (id, title, chord) in COMMANDS {
                if ui.command(id, title, chord) {
                    runs.push(id);
                }
            }
        });
        (frames, runs)
    }

    #[test]
    fn the_palette_lists_every_command_by_title_alone_in_the_large_style() {
        let (frames, runs) = palette(vec![]);
        assert!(runs.is_empty());
        assert!(!frames[0].shows("Open a file"));
        let open = &frames[1];
        for (_, title, _) in COMMANDS {
            assert!(open.shows(title), "{title}");
        }
        assert!(open.shows("Command palette"));
        assert!(!open.shows("file.open"));
        assert!(!open.shows("palette.open"));
        assert!(!open.shows("ctrl+o"));
        assert!(!open.shows("ctrl+shift+p"));
        assert!(!open.shows("esc"));
        assert!(open.shows("type to search"));

        // 40 columns of 12 pixels with the padding and the row inset each
        // side, centred, a seventh of the way down
        let rect = open.rect_of("Open a file");
        assert_eq!(rect.x, (800 - 532) / 2 + 16 + 10);

        // the padding, the field and its rule, and four rows fill the box
        // from a seventh of the way down
        let height = 2 * 16 + (40 + 6 + 1 + 8) + 4 * 40;
        let last = open.rect_of("Command palette");
        assert_eq!(last.bottom() + 8 + 16, 600 / 7 + height);
    }

    #[test]
    fn the_palette_keeps_the_commands_whose_title_holds_the_filter_in_any_case() {
        let steps = vec![(2, vec![Event::Text("FILE".into())])];
        let (frames, _) = palette(steps);
        let filtered = &frames[2];
        assert!(filtered.shows("Open a file"));
        assert!(filtered.shows("Save the File"));
        assert!(!filtered.shows("Close the pane"));
        assert!(!filtered.shows("Command palette"));
        let steps = vec![(2, vec![Event::Text("he p".into())])];
        let (frames, _) = palette(steps);
        assert!(frames[2].shows("Close the pane"));
        assert!(!frames[2].shows("Open a file"));
        let steps = vec![(2, vec![Event::Text("zzz".into())])];
        let (frames, _) = palette(steps);
        assert!(frames[2].shows("no matches"));
    }

    #[test]
    fn down_and_enter_run_the_selected_command_and_close_the_palette() {
        let steps = vec![
            (2, vec![Event::Text("file".into())]),
            (3, vec![press(Key::Down), press(Key::Down)]),
            (4, vec![press(Key::Enter)]),
        ];
        let (frames, runs) = palette(steps);
        assert_eq!(runs, ["file.save"]);
        assert!(!frames[4].shows("Open a file"));
    }

    #[test]
    fn escape_closes_the_palette_and_runs_nothing() {
        let (frames, runs) = palette(vec![(2, vec![press(Key::Escape)])]);
        assert!(runs.is_empty());
        assert!(frames[1].shows("Open a file"));
        assert!(!frames[2].shows("Open a file"));
    }

    #[test]
    fn a_click_on_a_row_runs_its_command_and_a_press_outside_closes_the_palette() {
        let (frames, _) = palette(vec![]);
        let rect = frames[1].rect_of("Close the pane");
        let at = ((rect.x + 5) as f64, (rect.y + 5) as f64);
        let (_, runs) = palette(vec![(2, click(at, 2))]);
        assert_eq!(runs, ["pane.close"]);
        let (frames, runs) = palette(vec![(2, click((5.0, 5.0), 2))]);
        assert!(runs.is_empty());
        assert!(!frames[2].shows("Open a file"));
    }

    #[test]
    fn the_palette_gives_focus_back_when_it_closes() {
        let mut focused = Vec::new();
        let steps = vec![
            (0, vec![]),
            (1, vec![press(Key::Tab)]),
            (2, vec![chord("ctrl+shift+p")]),
            (3, vec![]),
            (4, vec![press(Key::Escape)]),
        ];
        frames(WINDOW, steps, |ui| {
            let list = ui.leaf(Spec {
                id: ui.id("list"),
                focus: true,
                ..Spec::default()
            });
            focused.push(list.focused);
        });
        // the palette opens after the list is built, so the list keeps
        // focus through the frame of the chord
        let expected = [false, true, true, true, true, false, false, true];
        assert_eq!(focused, expected);
    }

    /// The frames of `steps` over an app with a group `Panes` between two
    /// commands, and a group `Split` inside it, with the palette opened in
    /// the second frame, and the commands run. With `read`, the app reads
    /// `Ui::palette_query` inside each group, and what it returned in the
    /// last frame is returned.
    fn grouped(
        steps: Vec<(u64, Vec<Event>)>,
        read: bool,
    ) -> (Vec<Frame>, Vec<&'static str>, [Option<String>; 2]) {
        let mut runs = Vec::new();
        let mut queries = [None, None];
        let mut all = vec![(0, vec![]), (1, vec![chord("ctrl+shift+p")])];
        all.extend(steps);
        let frames = frames(WINDOW, all, |ui| {
            let mut run = |ui: &mut Ui, id, title, chord| {
                if ui.command(id, title, chord) {
                    runs.push(id);
                }
            };
            run(ui, "file.open", "Open a file", Some("ctrl+o"));
            ui.command_group("Panes", |ui| {
                if read {
                    queries[0] = ui.palette_query().map(str::to_string);
                }
                run(ui, "pane.close", "Close the pane", Some("ctrl+w"));
                run(ui, "pane.zoom", "Zoom the pane", None);
                ui.command_group("Split", |ui| {
                    if read {
                        queries[1] = ui.palette_query().map(str::to_string);
                    }
                    run(ui, "pane.split", "Split the pane", None);
                });
            });
            run(ui, "file.save", "Save the file", None);
        });
        (frames, runs, queries)
    }

    #[test]
    fn a_group_is_one_row_marked_with_an_arrow_in_the_order_it_was_declared() {
        let (frames, _, _) = grouped(vec![], false);
        let open = &frames[1];
        let ys = ["Open a file", "Panes", "Save the file", "Command palette"]
            .map(|title| open.rect_of(title).y);
        assert!(ys.is_sorted(), "{ys:?}");
        assert_eq!(open.rect_of("›").y, ys[1]);
        assert!(!open.shows("Close the pane"));
        assert!(!open.shows("Split"));
    }

    #[test]
    fn enter_on_a_group_shows_its_commands_under_its_path_and_runs_nothing() {
        let steps = vec![
            (2, vec![press(Key::Down)]),
            (3, vec![press(Key::Enter)]),
            (4, vec![Event::Text("spl".into())]),
            (5, vec![press(Key::Enter)]),
        ];
        let (frames, runs, _) = grouped(steps, false);
        assert!(runs.is_empty());
        let panes = &frames[3];
        assert!(panes.shows("Panes"));
        assert!(panes.shows("Close the pane"));
        assert!(panes.shows("Zoom the pane"));
        assert!(panes.shows("Split"));
        assert!(!panes.shows("Open a file"));
        assert!(panes.rect_of("Panes").y < panes.rect_of("type to search").y);
        let split = &frames[5];
        assert!(split.shows("Panes › Split"));
        assert!(split.shows("Split the pane"));
        assert!(!split.shows("Close the pane"));
        assert!(split.shows("type to search"));
    }

    #[test]
    fn backspace_on_an_empty_field_goes_up_a_group_and_selects_the_group_it_left() {
        let steps = vec![
            (2, vec![Event::Text("pan".into())]),
            (3, vec![press(Key::Enter)]),
            (4, vec![Event::Text("z".into())]),
            (5, vec![press(Key::Backspace)]),
            (6, vec![press(Key::Backspace)]),
            (7, vec![press(Key::Backspace)]),
            (8, vec![press(Key::Enter)]),
        ];
        let (frames, runs, _) = grouped(steps, false);
        assert!(frames[4].shows("Zoom the pane"));
        assert!(!frames[4].shows("Close the pane"));
        assert!(frames[5].shows("Close the pane"));
        assert!(frames[5].shows("Panes"));
        assert!(frames[6].shows("Open a file"));
        assert!(!frames[6].shows("Close the pane"));

        // a Backspace at the top level leaves the palette open
        assert!(frames[7].shows("Open a file"));
        assert!(frames[8].shows("Close the pane"));
        assert!(runs.is_empty());
    }

    #[test]
    fn a_command_in_a_group_runs_from_the_palette_and_by_its_chord_with_the_group_closed() {
        let steps = vec![
            (2, vec![Event::Text("panes".into())]),
            (3, vec![press(Key::Enter)]),
            (4, vec![press(Key::Enter)]),
            (5, vec![chord("ctrl+w")]),
        ];
        let (frames, runs, _) = grouped(steps, false);
        assert_eq!(runs, ["pane.close", "pane.close"]);
        assert!(!frames[4].shows("Close the pane"));
    }

    #[test]
    fn the_filter_keeps_only_the_titles_of_the_level_the_palette_shows() {
        let (frames, _, _) = grouped(vec![(2, vec![Event::Text("pane".into())])], false);
        assert!(frames[2].shows("Panes"));
        assert!(!frames[2].shows("Close the pane"));
        assert!(!frames[2].shows("Split the pane"));
    }

    #[test]
    fn the_palette_query_is_the_typed_text_inside_the_open_group_alone() {
        let steps = vec![
            (2, vec![Event::Text("panes".into())]),
            (3, vec![press(Key::Enter)]),
            (4, vec![Event::Text("zzz".into())]),
        ];
        let (frames, _, queries) = grouped(steps, true);
        assert_eq!(queries, [Some("zzz".to_string()), None]);

        // an app that reads the query lists its own matches, so the
        // palette lists every command of the group
        assert!(frames[4].shows("Close the pane"));
        assert!(!frames[4].shows("no matches"));
        let (_, _, queries) = grouped(vec![(2, vec![Event::Text("panes".into())])], true);
        assert_eq!(queries, [None, None]);
    }

    #[test]
    fn two_groups_with_one_title_in_one_group_are_one_row() {
        let steps = vec![(2, vec![press(Key::Enter)])];
        let mut all = vec![(0, vec![]), (1, vec![chord("ctrl+shift+p")])];
        all.extend(steps);
        let frames = frames(WINDOW, all, |ui| {
            ui.command_group("Panes", |ui| {
                ui.command("pane.close", "Close the pane", None);
            });
            ui.command_group("Panes", |ui| {
                ui.command("pane.zoom", "Zoom the pane", None);
            });
        });
        assert_eq!(frames[1].rects_of("Panes").len(), 1);
        assert!(frames[2].shows("Close the pane"));
        assert!(frames[2].shows("Zoom the pane"));
    }

    #[test]
    fn a_group_that_stops_being_declared_closes_back_to_the_level_above() {
        let steps = vec![(2, vec![press(Key::Enter)]), (3, vec![]), (4, vec![])];
        let mut all = vec![(0, vec![]), (1, vec![chord("ctrl+shift+p")])];
        all.extend(steps);
        let frames = frames(WINDOW, all, |ui| {
            if ui.now_ms() < 3 {
                ui.command_group("Panes", |ui| {
                    ui.command("pane.close", "Close the pane", None);
                });
            }
            ui.command("file.open", "Open a file", None);
        });
        assert!(frames[2].shows("Close the pane"));
        assert!(frames[4].shows("Open a file"));
        assert!(!frames[4].shows("Panes"));
    }

    #[test]
    fn a_command_declared_from_the_query_runs_when_it_is_chosen() {
        let mut runs = Vec::new();
        let steps = vec![
            (0, vec![]),
            (1, vec![chord("ctrl+shift+p")]),
            (2, vec![press(Key::Enter)]),
            (3, vec![Event::Text("src".into())]),
            (4, vec![press(Key::Enter)]),
            (5, vec![]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.command_group("Open a folder", |ui| {
                let Some(query) = ui.palette_query().map(str::to_string) else {
                    return;
                };
                if ui.command("folder.open", &format!("Open {query}"), None) {
                    runs.push(query);
                }
            });
        });
        assert!(frames[3].shows("Open src"));
        assert_eq!(runs, ["src"]);
        assert!(!frames[4].shows("Open src"));
    }

    /// The frames of `steps` over an app with a group `Folders` that
    /// declares the folder of the typed text and completes it to each of
    /// two folders, with the palette opened in the second frame and the
    /// group opened in the third, and the queries the app read.
    fn folders(steps: Vec<(u64, Vec<Event>)>) -> (Vec<Frame>, Vec<String>) {
        let mut queries = Vec::new();
        let mut all = vec![
            (0, vec![]),
            (1, vec![chord("ctrl+shift+p")]),
            (2, vec![press(Key::Enter)]),
        ];
        all.extend(steps);
        let frames = frames(WINDOW, all, |ui| {
            ui.command_group("Folders", |ui| {
                let Some(query) = ui.palette_query().map(str::to_string) else {
                    return;
                };
                ui.command("folder.open", &format!("Open {query}"), None);
                for name in ["src", "docs"] {
                    ui.completion(name, &format!("{query}{name}/"));
                }
                queries.push(query);
            });
        });
        (frames, queries)
    }

    #[test]
    fn tab_on_a_completion_puts_its_text_in_the_field_and_keeps_the_palette_open() {
        let steps = vec![
            (3, vec![Event::Text("~/".into())]),
            (4, vec![press(Key::Down)]),
            (5, vec![press(Key::Tab)]),
            (6, vec![Event::Text("x".into())]),
        ];
        let (frames, queries) = folders(steps);
        assert!(frames[3].shows("Open ~/"));
        assert!(frames[5].shows("Open ~/src/"));
        assert!(frames[5].shows("~/src/"));

        // the caret is at the end of the completed text
        assert_eq!(queries.last().unwrap(), "~/src/x");
    }

    #[test]
    fn enter_on_a_completion_puts_its_text_in_the_field_and_runs_nothing() {
        let steps = vec![
            (3, vec![press(Key::Down), press(Key::Down)]),
            (4, vec![press(Key::Enter)]),
        ];
        let (frames, queries) = folders(steps);
        assert!(frames[4].shows("Open docs/"));
        assert_eq!(queries.last().unwrap(), "docs/");
    }

    #[test]
    fn tab_on_a_command_does_nothing() {
        let (frames, queries) = folders(vec![(3, vec![press(Key::Tab)])]);
        assert!(frames[3].shows("Open "));
        assert!(frames[3].shows("src"));
        assert_eq!(queries.last().unwrap(), "");
    }

    /// Declares a group `Name` that declares a command before it reads the
    /// query and completes the query to two names. With `set`, it declares
    /// a command from the query after it reads it. The commands run are
    /// pushed to `runs`.
    fn name_group(ui: &mut Ui, set: bool, runs: &mut Vec<String>) {
        ui.command_group("Name", |ui| {
            if ui.command("name.clear", "Clear the name", None) {
                runs.push("cleared".to_string());
            }
            let Some(query) = ui.palette_query().map(str::to_string) else {
                return;
            };
            if set && ui.command("name.set", &format!("Name it {query}"), None) {
                runs.push(query.clone());
            }
            for name in ["Alan", "Ada"] {
                if name != query {
                    ui.completion(name, name);
                }
            }
        });
    }

    /// The commands run over `steps` in an app that declares `name_group`,
    /// with the palette opened in the second frame, the group in the third,
    /// and "a" typed in the fourth.
    fn names(steps: Vec<(u64, Vec<Event>)>, set: bool) -> Vec<String> {
        let mut runs = Vec::new();
        let mut all = vec![
            (0, vec![]),
            (1, vec![chord("ctrl+shift+p")]),
            (2, vec![press(Key::Enter)]),
            (3, vec![Event::Text("a".into())]),
        ];
        all.extend(steps);
        frames(WINDOW, all, |ui| name_group(ui, set, &mut runs));
        runs
    }

    /// The frames of `steps` over an app that declares `name_group` with
    /// `set`, and opens the palette in `groups` with `text` in the second
    /// frame, a frame with no events, and the commands run.
    fn opened_in(
        groups: &[&str],
        text: &str,
        steps: Vec<(u64, Vec<Event>)>,
    ) -> (Vec<Frame>, Vec<String>) {
        let mut runs = Vec::new();
        let mut all = vec![(0, vec![]), (1, vec![])];
        all.extend(steps);
        let frames = frames(WINDOW, all, |ui| {
            if ui.now_ms() == 1 {
                ui.open_palette_in(groups, text);
            }
            name_group(ui, true, &mut runs);
        });
        (frames, runs)
    }

    #[test]
    fn opening_the_palette_in_a_group_shows_its_commands_from_the_text_and_selects_one() {
        let steps = vec![(2, vec![]), (3, vec![press(Key::Enter)])];
        let (frames, runs) = opened_in(&["Name"], "A", steps);
        assert!(frames[1].requests.again);
        let shown = &frames[2];
        assert!(shown.shows("Name it A"));
        assert!(shown.shows("Alan"));
        assert!(!shown.shows("Command palette"));
        assert_eq!(runs, ["A"]);
    }

    #[test]
    fn opening_the_palette_in_a_group_puts_the_caret_at_the_end_of_the_text() {
        let steps = vec![(2, vec![]), (3, vec![Event::Text("l".into())])];
        let (frames, _) = opened_in(&["Name"], "A", steps);
        assert!(frames[3].shows("Name it Al"));
    }

    #[test]
    fn opening_the_palette_in_groups_not_declared_opens_it_at_the_deepest_level_found() {
        let (frames, _) = opened_in(&["Name", "Nope"], "A", vec![(2, vec![])]);
        assert!(frames[2].shows("Name it A"));
        assert!(!frames[2].shows("Name › Nope"));
        let (frames, _) = opened_in(&["Nope"], "a", vec![(2, vec![])]);
        assert!(frames[2].shows("Name"));
        assert!(frames[2].shows("Command palette"));
        assert!(!frames[2].shows("Clear the name"));
    }

    #[test]
    fn a_completion_selects_the_first_command_declared_after_the_query_was_read() {
        let steps = vec![
            (4, vec![press(Key::Down), press(Key::Down)]),
            (5, vec![press(Key::Tab)]),
            (6, vec![press(Key::Enter)]),
        ];
        assert_eq!(names(steps, true), ["Alan"]);
    }

    #[test]
    fn a_completion_selects_the_first_row_when_no_command_is_declared_after_the_query_was_read() {
        let steps = vec![
            (4, vec![press(Key::Down)]),
            (5, vec![press(Key::Tab)]),
            (6, vec![press(Key::Enter)]),
        ];
        assert_eq!(names(steps, false), ["cleared"]);
    }

    #[test]
    fn completions_are_listed_among_the_commands_in_the_order_they_were_declared() {
        let (frames, _) = folders(vec![]);
        let ys = ["Open ", "src", "docs"].map(|title| frames[2].rect_of(title).y);
        assert!(ys.is_sorted(), "{ys:?}");
    }
}
