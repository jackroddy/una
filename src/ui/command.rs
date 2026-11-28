use super::overlay::{Row, SCRIM, move_selection, pointer_moved, row_text};
use super::route::Typed;
use super::{Id, Layer, Length, Look, Spec, Style, Ui, hash};
use crate::grid::{Point, Rect};
use crate::input::{Chord, Event, Key, KeyEvent};

/// The id and title of una's own command, which opens the palette.
const PALETTE_ID: &str = "palette.open";
const PALETTE_TITLE: &str = "Command palette";
const PALETTE_CHORD: &str = "ctrl+shift+p";

/// The columns of text the palette's rows have room for.
const PALETTE_COLUMNS: i32 = 40;

/// The most rows the palette shows at once.
const PALETTE_ROWS: usize = 10;

/// A command one build declared.
pub(super) struct Command {
    pub id: String,
    pub title: String,
    pub chord: Option<Chord>,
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

    /// The focus before the palette opened, given back when it closes.
    return_focus: Id,
}

/// The id and title of each command whose title holds `filter`, ignoring
/// case.
fn matching(commands: &[Command], filter: &str) -> Vec<(String, String)> {
    let filter = filter.to_lowercase();
    (commands.iter())
        .filter(|command| command.title.to_lowercase().contains(&filter))
        .map(|command| (command.id.clone(), command.title.clone()))
        .collect()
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
        });
        self.running.as_deref() == Some(id)
    }

    /// Opens the command palette.
    pub fn open_palette(&mut self) {
        if self.command_palette.is_some() {
            return;
        }
        self.command_palette = Some(CommandPalette {
            filter: String::new(),
            selected: 0,
            return_focus: self.route.focus,
        });
    }

    /// The chords the settings give to commands, by id. `None` unbinds the
    /// command.
    pub fn set_chords(&mut self, keys: Vec<(String, Option<Chord>)>) {
        self.chords = keys.into_iter().collect();
    }

    /// Declares una's own command, and builds the palette while it is open.
    pub(super) fn build_palette(&mut self) {
        if self.command(PALETTE_ID, PALETTE_TITLE, Some(PALETTE_CHORD)) {
            self.open_palette();
        }
        let Some(mut open) = self.command_palette.take() else {
            return;
        };
        let id = Id(hash(0, "##command palette").max(1));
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
        let style = Style::large(&self.palette);
        let shown = matching(&self.last.commands, &open.filter).len();
        let rect = self.palette_rect(&style, shown.clamp(1, PALETTE_ROWS));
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
        if picked.run.is_some() {
            self.route.run = picked.run;
        } else if !picked.closed {
            self.command_palette = Some(open);
            return;
        }
        self.route.focus = open.return_focus;
    }

    /// The palette's field and its rows, inside the palette's box with
    /// this id.
    fn palette_body(&mut self, id: Id, style: &Style, open: &mut CommandPalette) -> Picked {
        let field = Id(hash(id.0, "##filter").max(1));
        let rows_id = Id(hash(id.0, "##rows").max(1));
        self.route.focus = field;
        let moves = self.take_moves(field);
        let signal = self.field(field, &mut open.filter, "type to search");
        if signal.changed {
            open.selected = 0;
        }
        let rows = matching(&self.last.commands, &open.filter);
        let mut moved = false;
        for key in &moves {
            moved |= move_selection(key, &mut open.selected, rows.len());
        }
        open.selected = open.selected.min(rows.len().saturating_sub(1));
        if moved {
            self.scroll_to(rows_id, open.selected);
        }
        let mut picked = Picked {
            run: (rows.get(open.selected))
                .filter(|_| signal.submitted)
                .map(|(id, _)| id.clone()),
            closed: signal.cancelled,
        };
        self.rule(style, style.rule_above, style.rule_below);
        if rows.is_empty() {
            self.no_matches(style);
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
                let (command, title) = &rows[index];
                let row = Row {
                    icon: None,
                    label: title,
                    destructive: false,
                    available: true,
                    selected: index == open.selected,
                };
                let id = ui.id("command");
                let signal = ui.overlay_row(style, id, &row);
                if signal.hovered && hovering {
                    open.selected = index;
                }
                if signal.clicked {
                    picked.run.get_or_insert_with(|| command.clone());
                }
            });
        }
        picked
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

    /// The palette's box with room for `rows` rows: centred across the
    /// window, a seventh of the way down, and no larger than the window.
    fn palette_rect(&self, style: &Style, rows: usize) -> Rect {
        let cell = self.metrics.cell(style.face);
        let px = |length| style.px(self, length);
        let (padding, row, line) = (px(style.padding), px(style.row), self.line_of(style));

        let field = row + px(style.rule_above) + line + px(style.rule_below);
        let list = rows as i32 * row;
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

    /// "no matches", greyed, in a box one row of `style` high.
    fn no_matches(&mut self, style: &Style) {
        let cell = self.metrics.cell(style.face);
        let (inset, row) = (style.px(self, style.inset), style.px(self, style.row));
        let top = (row - cell.height) / 2;
        let muted = self.palette.muted;
        self.leaf(Spec {
            height: Length::Px(row - top),
            pad: [inset, top, inset, 0],
            ..row_text("no matches", style.face, Length::Fill(1), muted)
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
}
