use std::ops::RangeInclusive;

use super::{Align, Id, Length, Look, Signal, Spec, Ui};
use crate::input::{Cursor, Key};

/// The logical pixels of sideways travel that change a number by one step.
const STEP_PX: f64 = 4.0;

/// How many steps one change makes while Shift is held.
const COARSE: f64 = 10.0;

/// The most decimals a number shows.
const MOST_DECIMALS: usize = 10;

/// A number's state from frame to frame.
#[derive(Clone, Default)]
struct NumberState {
    /// The text being typed, while the number is a text field.
    editing: Option<String>,

    /// Travel in pixels short of a whole step, kept for the next move.
    carry: f64,

    /// The press has travelled a step's pixels, so its release is not a click.
    dragged: bool,

    /// Wheel travel short of a whole notch, kept for the next one.
    wheel: f64,
}

/// The decimals `step` is written with, as `0.25` has 2.
fn decimals(step: f64) -> usize {
    let text = step.abs().to_string();
    text.split_once('.')
        .map_or(0, |(_, fraction)| fraction.len().min(MOST_DECIMALS))
}

/// `value` rounded to `decimals` and kept inside `range`.
fn settle(value: f64, range: &RangeInclusive<f64>, decimals: usize) -> f64 {
    let scale = 10f64.powi(decimals as i32);
    let rounded = (value * scale).round() / scale;
    rounded.max(*range.start()).min(*range.end())
}

/// The number typed in `text`, or `None` when it is not one.
fn parse(text: &str) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

impl Ui {
    /// A box showing `value` with the decimals `step` has. A sideways drag
    /// changes it by `step` for every 4 logical pixels, and Up, Down and
    /// the wheel by `step`, 10 steps at a time with Shift held. A click or
    /// Enter turns it into a text field, where Enter or a move of the focus
    /// sets the typed number and Escape leaves the value as it was. The
    /// value stays inside `range`.
    pub fn number(
        &mut self,
        id: Id,
        value: &mut f64,
        range: RangeInclusive<f64>,
        step: f64,
    ) -> Signal {
        let id = if self.disabled { Id::NONE } else { id };
        let decimals = decimals(step);
        let mut state = self.state::<NumberState>(id);
        if let Some(mut text) = state.editing.take() {
            let field = self.field(id, &mut text, "");
            let left = self.route.focus != id;
            if (field.submitted || left)
                && let Some(typed) = parse(&text)
            {
                *value = settle(typed, &range, decimals);
            }
            if !(field.submitted || field.cancelled || left) {
                state.editing = Some(text);
            }
            self.set_state(id, state);
            return field.signal;
        }

        let (change, edit) = self.nudge_number(id, &mut state, step);
        if change != 0.0 {
            *value = settle(*value + change, &range, decimals);
        }
        let shown = format!("{:.*}", decimals, *value);
        if edit {
            self.focus(id);
            let mut text = shown;
            let field = self.field(id, &mut text, "");
            self.select_all(id, &text);
            state.editing = Some(text);
            self.set_state(id, state);
            return field.signal;
        }
        self.set_state(id, state);
        self.number_box(id, &shown)
    }

    /// The change the pointer, the wheel and the keys made to the number
    /// with this id, and whether a click or Enter asked to type one.
    fn nudge_number(&mut self, id: Id, state: &mut NumberState, step: f64) -> (f64, bool) {
        let signal = self.signal(id);
        let size = |shift: bool| if shift { COARSE * step } else { step };
        let pointer_step = size(self.mods().shift);
        let mut change = 0.0;
        if signal.pressed {
            state.carry = 0.0;
            state.dragged = false;
        }
        if signal.held {
            let step_px = STEP_PX * self.scale as f64 / 120.0;
            state.carry += signal.dragged.0;
            let whole = (state.carry / step_px).trunc();
            state.carry -= whole * step_px;
            change += whole * pointer_step;
            state.dragged |= whole != 0.0;
        }
        state.wheel -= signal.scrolled.1;
        let notches = state.wheel.trunc();
        state.wheel -= notches;
        change += notches * pointer_step;
        let mut edit = signal.clicked && !state.dragged;
        for key in self.take_keys(id) {
            match key.key {
                Key::Up => change += size(key.mods.shift),
                Key::Down => change -= size(key.mods.shift),
                Key::Enter => edit = true,
                _ => {}
            }
        }
        (change, edit)
    }

    /// The box of a number showing `shown`, the size of a field.
    fn number_box(&mut self, id: Id, shown: &str) -> Signal {
        let style = self.style;
        let cell = self.metrics.cell(style.face);
        let side = style.px(self, style.padding);
        let spare = (style.px(self, style.row) - cell.height).max(0);
        let plain = if self.disabled {
            style.disabled
        } else {
            style.plain
        };
        let look = Look {
            border: Some(self.palette.border),
            ..plain
        };
        let live = id != Id::NONE;
        let spec = Spec {
            id,
            text: shown,
            width: Length::Fill(1),
            height: Length::Text,
            pad: [side, spare / 2, side, spare - spare / 2],
            align: Align::Center,
            face: style.face,
            radius: style.px(self, style.row_radius),
            look,
            hovered: live.then_some(Look {
                fill: style.hovered.fill,
                ..look
            }),
            focused: live.then_some(Look {
                border: style.focused.border.or(look.border),
                ..look
            }),
            click: live,
            focus: live,
            scroll: live,
            cursor: live.then_some(Cursor::ColumnResize),
            ..Spec::default()
        };
        self.leaf(spec)
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{self, click, frames, move_to, press, release};
    use super::super::*;
    use super::*;
    use crate::input::{Event, KeyEvent, Mods};

    const WINDOW: Size = Size {
        width: 400,
        height: 300,
    };

    fn key(key: Key) -> Event {
        Event::Key(test::key(key))
    }

    fn shift_key(key: Key) -> Event {
        Event::Key(KeyEvent {
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
            ..test::key(key)
        })
    }

    fn text(typed: &str) -> Event {
        Event::Text(typed.to_string())
    }

    /// The value after each step, starting from `start`, in a number box
    /// across the top of the window that goes from 0 to 10 by `step`.
    fn run(start: f64, step: f64, steps: Vec<Vec<Event>>) -> (Vec<f64>, Vec<test::Frame>) {
        let mut value = start;
        let count = steps.len();
        let steps = (steps.into_iter().enumerate())
            .map(|(i, events)| (i as u64, events))
            .collect();
        let mut seen = vec![0.0; count];
        let frames = frames(WINDOW, steps, |ui| {
            let id = ui.id("number");
            ui.number(id, &mut value, 0.0..=10.0, step);
            seen[ui.now_ms() as usize] = value;
        });
        (seen, frames)
    }

    #[test]
    fn a_number_shows_the_decimals_its_step_has() {
        assert_eq!(decimals(1.0), 0);
        assert_eq!(decimals(0.25), 2);
        assert_eq!(decimals(0.1), 1);
        assert_eq!(decimals(1e-20), MOST_DECIMALS);
        let (_, frames) = run(2.5, 0.25, vec![vec![]]);
        assert!(frames[0].shows("2.50"));
        let (_, frames) = run(2.5, 1.0, vec![vec![]]);
        assert!(frames[0].shows("2"));
    }

    #[test]
    fn a_drag_changes_the_number_by_a_step_for_every_four_pixels_and_is_not_a_click() {
        let (values, frames) = run(
            5.0,
            0.5,
            vec![
                vec![],
                vec![move_to((100.0, 10.0)), press((100.0, 10.0), 0)],
                vec![move_to((109.0, 10.0))],
                vec![move_to((112.0, 10.0))],
                vec![move_to((104.0, 10.0))],
                vec![release((104.0, 10.0), 50)],
            ],
        );
        assert_eq!(values, [5.0, 5.0, 6.0, 6.5, 5.5, 5.5]);
        assert!(frames[5].shows("5.5"));
        assert!(frames[5].requests.text_input.is_none());
    }

    #[test]
    fn a_drag_stops_at_the_ends_of_the_range() {
        let (values, _) = run(
            9.0,
            1.0,
            vec![
                vec![],
                vec![move_to((100.0, 10.0)), press((100.0, 10.0), 0)],
                vec![move_to((140.0, 10.0))],
                vec![move_to((136.0, 10.0))],
            ],
        );
        assert_eq!(values, [9.0, 9.0, 10.0, 9.0]);
    }

    #[test]
    fn up_and_down_change_the_number_by_a_step_and_shift_by_ten_steps() {
        let (values, _) = run(
            5.0,
            0.1,
            vec![
                vec![],
                click((100.0, 10.0), 0),
                vec![key(Key::Escape)],
                vec![key(Key::Up), key(Key::Up)],
                vec![key(Key::Down)],
                vec![shift_key(Key::Down)],
            ],
        );
        assert_eq!(values, [5.0, 5.0, 5.0, 5.2, 5.1, 4.1]);
    }

    #[test]
    fn the_wheel_changes_the_number_by_a_step_a_notch_and_up_raises_it() {
        let wheel = |rows| Event::Scroll {
            at: (100.0, 10.0),
            rows,
            columns: 0.0,
        };
        let (values, _) = run(
            5.0,
            1.0,
            vec![
                vec![],
                vec![wheel(-1.0)],
                vec![wheel(0.5)],
                vec![wheel(0.5), wheel(1.0)],
            ],
        );
        assert_eq!(values, [5.0, 6.0, 6.0, 4.0]);
    }

    #[test]
    fn a_click_turns_the_number_into_a_field_where_typing_replaces_it_and_enter_sets_it() {
        let (values, frames) = run(
            5.0,
            0.5,
            vec![
                vec![],
                click((100.0, 10.0), 0),
                vec![text("7.25")],
                vec![key(Key::Enter)],
            ],
        );
        assert!(frames[1].shows("5.0"));
        assert!(frames[2].requests.text_input.is_some());
        assert_eq!(values, [5.0, 5.0, 5.0, 7.3]);
        assert!(frames[3].shows("7.3"));
    }

    #[test]
    fn enter_turns_the_number_into_a_field_and_escape_leaves_the_value() {
        let (values, _) = run(
            5.0,
            1.0,
            vec![
                vec![],
                click((100.0, 10.0), 0),
                vec![key(Key::Escape)],
                vec![key(Key::Enter)],
                vec![text("8")],
                vec![key(Key::Escape)],
                vec![key(Key::Up)],
            ],
        );
        assert_eq!(values, [5.0, 5.0, 5.0, 5.0, 5.0, 5.0, 6.0]);
    }

    #[test]
    fn a_typed_number_outside_the_range_is_kept_inside_it_and_text_that_is_not_a_number_changes_nothing()
     {
        let typed = |typed: &str| {
            let (values, _) = run(
                5.0,
                1.0,
                vec![
                    vec![],
                    click((100.0, 10.0), 0),
                    vec![text(typed), key(Key::Enter)],
                ],
            );
            values[2]
        };
        assert_eq!(typed("40"), 10.0);
        assert_eq!(typed("-3"), 0.0);
        assert_eq!(typed("abc"), 5.0);
        assert_eq!(typed("inf"), 5.0);
        assert_eq!(typed(" 2 "), 2.0);
    }

    #[test]
    fn moving_the_focus_off_a_number_being_typed_sets_it() {
        let mut value = 5.0;
        let steps = vec![
            (0, vec![]),
            (10, click((100.0, 10.0), 0)),
            (20, vec![text("3")]),
            (30, vec![key(Key::Tab)]),
        ];
        frames(WINDOW, steps, |ui| {
            let id = ui.id("number");
            ui.number(id, &mut value, 0.0..=10.0, 1.0);
            ui.button("other");
        });
        assert_eq!(value, 3.0);
    }

    #[test]
    fn a_press_on_empty_space_sets_a_number_being_typed() {
        let (values, frames) = run(
            5.0,
            1.0,
            vec![
                vec![],
                click((100.0, 10.0), 0),
                vec![text("3")],
                click((300.0, 250.0), 30),
            ],
        );
        assert_eq!(values[3], 3.0);
        assert!(!frames[3].signal_of("3").focused);
    }
}
