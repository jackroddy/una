use super::overlay::inside;
use super::widgets::click_or_key;
use super::{Flow, Id, Layer, Length, Look, Signal, Spec, Style, Ui, hash};
use crate::grid::{Point, Rect, Size};
use crate::input::{Event, Key};
use crate::scene::{Scene, Shape};
use crate::theme::Rgba;

/// The side of the saturation and value square, at the style's mockup cell.
const SQUARE: i32 = 144;

/// The height of the hue and alpha strips, at the style's mockup cell.
const STRIP: i32 = 14;

/// The two greys of the checkerboard that shows through a clear colour.
const CHECKS: [Rgba; 2] = [[0.4, 0.4, 0.4, 1.0], [0.6, 0.6, 0.6, 1.0]];

const BLACK: Rgba = [0.0, 0.0, 0.0, 1.0];
const WHITE: Rgba = [1.0; 4];

/// A colour picker's state from frame to frame.
#[derive(Clone, Default)]
struct ColorState {
    open: bool,

    /// The hue, saturation, value and alpha shown, each from 0 to 1.
    //
    // kept apart from the app's colour so that black keeps the hue and
    // saturation it was reached from, and a grey keeps its hue
    hsva: [f32; 4],

    /// The colour `hsva` was last made from or turned into.
    seen: Option<Rgba>,

    /// The text of the hex field.
    hex: String,
}

/// `color` as `#rrggbb`, or `#rrggbbaa` when it is not opaque.
fn hex(color: Rgba) -> String {
    let [red, green, blue, alpha] =
        color.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
    if alpha == 255 {
        format!("#{red:02x}{green:02x}{blue:02x}")
    } else {
        format!("#{red:02x}{green:02x}{blue:02x}{alpha:02x}")
    }
}

/// The colour written in `text` as six or eight hex digits, with or
/// without a `#` before them.
fn parse_hex(text: &str) -> Option<Rgba> {
    let text = text.trim();
    let digits = text.strip_prefix('#').unwrap_or(text);
    if !matches!(digits.len(), 6 | 8) || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let channel = |i: usize| {
        (digits.get(2 * i..2 * i + 2))
            .map_or(255, |pair| u8::from_str_radix(pair, 16).unwrap_or(255)) as f32
            / 255.0
    };
    Some([channel(0), channel(1), channel(2), channel(3)])
}

/// The hue, saturation and value of `color`, each from 0 to 1.
fn hsv([red, green, blue, _]: Rgba) -> [f32; 3] {
    let value = red.max(green).max(blue);
    let chroma = value - red.min(green).min(blue);
    if chroma <= 0.0 {
        return [0.0, 0.0, value];
    }
    let sixths = if value == red {
        ((green - blue) / chroma).rem_euclid(6.0)
    } else if value == green {
        (blue - red) / chroma + 2.0
    } else {
        (red - green) / chroma + 4.0
    };
    [sixths / 6.0, chroma / value, value]
}

/// The colour of `hsva`.
fn rgba([hue, saturation, value, alpha]: [f32; 4]) -> Rgba {
    let sixths = hue.rem_euclid(1.0) * 6.0;
    let channel = |offset: f32| {
        let k = (offset + sixths) % 6.0;
        value - value * saturation * (k.min(4.0 - k)).clamp(0.0, 1.0)
    };
    [channel(5.0), channel(3.0), channel(1.0), alpha]
}

/// The hue, saturation, value and alpha of `color`, keeping those of
/// `kept` that `color` leaves undefined: the hue of a grey, and the hue
/// and saturation of black.
fn hsva(color: Rgba, kept: [f32; 4]) -> [f32; 4] {
    let [hue, saturation, value] = hsv(color);
    let saturation = if value == 0.0 { kept[1] } else { saturation };
    let hue = if saturation == 0.0 || value == 0.0 {
        kept[0]
    } else {
        hue
    };
    [hue, saturation, value, color[3]]
}

/// The fraction of the way across `length` pixels that `at` is, from 0 to 1.
fn fraction(at: f64, length: i32) -> f32 {
    (at / (length - 1).max(1) as f64).clamp(0.0, 1.0) as f32
}

/// Fills `rect` with a checkerboard of squares `size` pixels on a side.
fn checker(scene: &mut Scene, rect: Rect, size: i32) {
    let size = size.max(1);
    for y in (rect.y..rect.bottom()).step_by(size as usize) {
        for x in (rect.x..rect.right()).step_by(size as usize) {
            let check = (((x - rect.x) / size + (y - rect.y) / size) % 2) as usize;
            let rect = Rect {
                x,
                y,
                width: size.min(rect.right() - x),
                height: size.min(rect.bottom() - y),
            };
            scene.shapes.push(Shape::Rect {
                rect,
                color: CHECKS[check],
            });
        }
    }
}

/// A mark across a strip at `x`: a white line `line` pixels wide with
/// black either side, so it shows on any colour.
fn strip_mark(scene: &mut Scene, rect: Rect, x: i32, line: i32) {
    for (width, color) in [(3 * line, BLACK), (line, WHITE)] {
        scene.shapes.push(Shape::Line {
            from: Point { x, y: rect.y },
            to: Point {
                x,
                y: rect.bottom() - 1,
            },
            width,
            color,
        });
    }
}

/// What a colour picker's open popup did in one build.
#[derive(PartialEq)]
enum Popup {
    Open,
    Closed,
    PressedOutside,
}

/// The id of a part of the colour picker with this id.
fn part(id: Id, name: &str) -> Id {
    Id(hash(id.0, name).max(1))
}

impl Ui {
    /// A swatch of `color` with its hex code beside it. A click opens a
    /// popup below it with a square for saturation and value, strips for
    /// hue and alpha, and a field for the hex code. The popup closes on a
    /// second click, on Escape, and on a press outside it.
    pub fn color(&mut self, id: Id, color: &mut Rgba) -> Signal {
        let given = id;
        let id = if self.disabled { Id::NONE } else { id };
        let mut state = self.state::<ColorState>(id);
        if state.seen != Some(*color) {
            state.hsva = hsva(*color, state.hsva);
            state.seen = Some(*color);
        }
        let popup = part(id, "##popup");
        let signal = click_or_key(self.signal(id));
        if id != Id::NONE && signal.clicked {
            state.open = !state.open;
            self.focus(if state.open { popup } else { id });
        }
        if state.open {
            let end = self.color_popup(popup, signal.rect, color, &mut state);
            state.open = end == Popup::Open;
            if end == Popup::Closed {
                self.focus(id);
            }
        }
        self.set_state(id, state);
        self.color_button(id, part(given, "##swatch"), *color)
    }

    /// Builds the open popup of a colour picker below `anchor`, and returns
    /// whether it stays open and how it closed.
    fn color_popup(
        &mut self,
        popup: Id,
        anchor: Rect,
        color: &mut Rgba,
        state: &mut ColorState,
    ) -> Popup {
        let style = Style::small(&self.palette);
        let outside = |at: &(f64, f64)| {
            let inside = |rect: Rect| rect.contains(at.0, at.1);
            !self.rect(popup).is_none_or(inside) && !inside(anchor)
        };
        let pressed_outside = (self.events.iter()).any(|event| match event {
            Event::PointerButton {
                pressed: true, at, ..
            } => outside(at),
            _ => false,
        });
        let escaped = (self.take_keys(popup).iter()).any(|key| key.key == Key::Escape);
        if pressed_outside {
            return Popup::PressedOutside;
        }
        if escaped {
            return Popup::Closed;
        }

        let px = |length| style.px(self, length);
        let (side, strip, padding) = (px(SQUARE), px(STRIP), px(style.padding));
        let size = Size {
            width: side + 2 * padding,
            height: side + 2 * strip + px(style.row) + 5 * padding,
        };
        let at = Point {
            x: anchor.x,
            y: anchor.bottom(),
        };
        let rect = inside(at, size, self.window);
        let line = self.line();
        let mut open = true;
        self.layer(Layer::Popup, |ui| {
            ui.panel(popup, &style, rect, |ui| {
                ui.style(style, |ui| {
                    let mut changed = ui.color_square(popup, side, line, state);
                    ui.space(Length::Px(padding));
                    changed |= ui.hue_strip(popup, side, strip, line, state);
                    ui.space(Length::Px(padding));
                    changed |= ui.alpha_strip(popup, side, strip, line, state);
                    if changed {
                        *color = rgba(state.hsva);
                        state.seen = Some(*color);
                    }
                    ui.space(Length::Px(padding));
                    open = ui.hex_field(popup, color, state);
                });
            });
        });
        if open { Popup::Open } else { Popup::Closed }
    }

    /// The square of saturation across and value down. Returns whether a
    /// press or a drag on it changed them.
    fn color_square(&mut self, popup: Id, side: i32, line: i32, state: &mut ColorState) -> bool {
        let id = part(popup, "##square");
        let signal = self.leaf(Spec {
            id,
            width: Length::Px(side),
            height: Length::Px(side),
            click: true,
            ..Spec::default()
        });
        let mut changed = false;
        if (signal.pressed || signal.held)
            && let Some(at) = signal.at
        {
            state.hsva[1] = fraction(at.0, signal.rect.width);
            state.hsva[2] = 1.0 - fraction(at.1, signal.rect.height);
            changed = true;
        }
        let [hue, saturation, value, _] = state.hsva;
        let pure = rgba([hue, 1.0, 1.0, 1.0]);
        self.draw(id, move |scene, rect| {
            scene.shapes.push(Shape::Gradient {
                rect,
                corners: [WHITE, pure, BLACK, BLACK],
            });
            let x = rect.x + (saturation * (rect.width - 1) as f32).round() as i32;
            let y = rect.y + ((1.0 - value) * (rect.height - 1) as f32).round() as i32;
            let radius = 3 * line;
            for (grow, color) in [(line, BLACK), (0, WHITE)] {
                let reach = radius + grow;
                scene.shapes.push(Shape::Rounded {
                    rect: Rect {
                        x: x - reach,
                        y: y - reach,
                        width: 2 * reach + 1,
                        height: 2 * reach + 1,
                    },
                    radius: reach,
                    fill: [0.0; 4],
                    border: color,
                    border_width: line,
                });
            }
        });
        changed
    }

    /// The strip of hues, red to red. Returns whether a press or a drag on
    /// it changed the hue.
    fn hue_strip(
        &mut self,
        popup: Id,
        width: i32,
        height: i32,
        line: i32,
        state: &mut ColorState,
    ) -> bool {
        let id = part(popup, "##hue");
        let changed = self.strip(id, width, height, &mut state.hsva[0]);
        let hue = state.hsva[0];
        self.draw(id, move |scene, rect| {
            // a gradient mixes two colours linearly, and the hues
            // pass through six corners: red, yellow, green, cyan,
            // blue, magenta and back to red
            for sixth in 0..6 {
                let left = rect.x + rect.width * sixth / 6;
                let right = rect.x + rect.width * (sixth + 1) / 6;
                let from = rgba([sixth as f32 / 6.0, 1.0, 1.0, 1.0]);
                let to = rgba([(sixth + 1) as f32 / 6.0, 1.0, 1.0, 1.0]);
                scene.shapes.push(Shape::Gradient {
                    rect: Rect {
                        x: left,
                        width: right - left,
                        ..rect
                    },
                    corners: [from, to, from, to],
                });
            }
            let x = rect.x + (hue * (rect.width - 1) as f32).round() as i32;
            strip_mark(scene, rect, x, line);
        });
        changed
    }

    /// The strip of alpha, clear to opaque over a checkerboard. Returns
    /// whether a press or a drag on it changed the alpha.
    fn alpha_strip(
        &mut self,
        popup: Id,
        width: i32,
        height: i32,
        line: i32,
        state: &mut ColorState,
    ) -> bool {
        let id = part(popup, "##alpha");
        let changed = self.strip(id, width, height, &mut state.hsva[3]);
        let alpha = state.hsva[3];
        let [red, green, blue, _] = rgba(state.hsva);
        self.draw(id, move |scene, rect| {
            checker(scene, rect, rect.height / 2);
            scene.shapes.push(Shape::Gradient {
                rect,
                corners: [
                    [red, green, blue, 0.0],
                    [red, green, blue, 1.0],
                    [red, green, blue, 0.0],
                    [red, green, blue, 1.0],
                ],
            });
            let x = rect.x + (alpha * (rect.width - 1) as f32).round() as i32;
            strip_mark(scene, rect, x, line);
        });
        changed
    }

    /// A strip that sets `value` to how far across it a press or a drag
    /// is. Returns whether it changed `value`.
    fn strip(&mut self, id: Id, width: i32, height: i32, value: &mut f32) -> bool {
        let signal = self.leaf(Spec {
            id,
            width: Length::Px(width),
            height: Length::Px(height),
            click: true,
            ..Spec::default()
        });
        let at = signal.at.filter(|_| signal.pressed || signal.held);
        if let Some(at) = at {
            *value = fraction(at.0, signal.rect.width);
        }
        at.is_some()
    }

    /// The field for the hex code. A valid code sets `color` as it is
    /// typed. Returns whether the popup stays open, which it does not
    /// after Escape.
    fn hex_field(&mut self, popup: Id, color: &mut Rgba, state: &mut ColorState) -> bool {
        let id = part(popup, "##hex");
        if self.route.focus != id {
            state.hex = hex(*color);
        }
        let mut text = std::mem::take(&mut state.hex);
        let field = self.field(id, &mut text, "#rrggbb");
        if field.changed
            && let Some(typed) = parse_hex(&text)
        {
            *color = typed;
            state.hsva = hsva(typed, state.hsva);
            state.seen = Some(typed);
        }
        if field.submitted {
            text = hex(*color);
        }
        state.hex = text;
        !field.cancelled
    }

    /// The button of a colour picker: a swatch of `color` and its hex code.
    fn color_button(&mut self, id: Id, swatch: Id, color: Rgba) -> Signal {
        let style = self.style;
        let cell = self.metrics.cell(style.face);
        let room = (style.px(self, style.row) - cell.height).max(0);
        let side = style.px(self, style.padding);
        let look = if self.disabled {
            style.disabled
        } else {
            style.plain
        };
        let spec = self.clickable(Spec {
            id,
            flow: Flow::Row,
            pad: [side, room / 2, side, room - room / 2],
            radius: style.px(self, style.row_radius),
            look,
            ..Spec::default()
        });
        let code = hex(color);
        let signal = self.group(spec, |ui| {
            ui.leaf(Spec {
                id: swatch,
                width: Length::Px(2 * cell.width),
                height: Length::Px(cell.height),
                ..Spec::default()
            });
            ui.space(Length::Cells(1));
            ui.leaf(Spec {
                text: &code,
                width: Length::Text,
                height: Length::Text,
                face: style.face,
                look: Look {
                    text: look.text,
                    ..Look::default()
                },
                ..Spec::default()
            });
        });
        let border = self.palette.border;
        self.draw(swatch, move |scene, rect| {
            checker(scene, rect, rect.height / 2);
            scene.shapes.push(Shape::Rounded {
                rect,
                radius: 0,
                fill: color,
                border,
                border_width: 1,
            });
        });
        click_or_key(signal)
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{self, click, frames, move_to, press, release};
    use super::super::*;
    use super::*;
    use crate::input::Event;

    const WINDOW: Size = Size {
        width: 400,
        height: 400,
    };

    const BLUE: Rgba = [0.0, 0.0, 1.0, 1.0];

    fn center(rect: Rect) -> (f64, f64) {
        (
            rect.x as f64 + rect.width as f64 / 2.0,
            rect.y as f64 + rect.height as f64 / 2.0,
        )
    }

    /// The colour after each step, starting from `start`.
    fn run(start: Rgba, steps: Vec<Vec<Event>>) -> (Vec<Rgba>, Vec<test::Frame>) {
        let mut color = start;
        let count = steps.len();
        let steps = (steps.into_iter().enumerate())
            .map(|(i, events)| (i as u64, events))
            .collect();
        let mut seen = vec![[0.0; 4]; count];
        let frames = frames(WINDOW, steps, |ui| {
            let id = ui.id("color");
            ui.color(id, &mut color);
            seen[ui.now_ms() as usize] = color;
        });
        (seen, frames)
    }

    /// The rectangle of a part of the popup of the picker `run` builds.
    fn rect_of(name: &str) -> Rect {
        let mut rect = None;
        let steps = vec![(0, vec![]), (1, click((10.0, 10.0), 0)), (2, vec![])];
        let mut color = BLUE;
        frames(WINDOW, steps, |ui| {
            let id = ui.id("color");
            ui.color(id, &mut color);
            rect = ui.rect(part(part(id, "##popup"), name)).or(rect);
        });
        rect.unwrap()
    }

    #[test]
    fn a_colour_is_written_as_six_hex_digits_or_eight_when_it_is_not_opaque() {
        assert_eq!(hex([1.0, 0.5, 0.0, 1.0]), "#ff8000");
        assert_eq!(hex([0.0, 0.0, 1.0, 0.5]), "#0000ff80");
        assert_eq!(hex([2.0, -1.0, 0.0, 1.0]), "#ff0000");
    }

    #[test]
    fn a_hex_code_is_read_with_or_without_its_hash_and_anything_else_is_not() {
        assert_eq!(parse_hex("#ff0000"), Some([1.0, 0.0, 0.0, 1.0]));
        assert_eq!(parse_hex(" 00ff00 "), Some([0.0, 1.0, 0.0, 1.0]));
        assert_eq!(parse_hex("#0000ff00"), Some([0.0, 0.0, 1.0, 0.0]));
        for bad in ["", "#fff", "#ff00000", "#gg0000", "##ff0000", "#ff0000ff0"] {
            assert_eq!(parse_hex(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn hue_saturation_and_value_go_to_a_colour_and_back() {
        for color in [
            [1.0, 0.0, 0.0, 1.0],
            [1.0, 1.0, 0.0, 1.0],
            [0.0, 0.5, 0.25, 1.0],
            [0.2, 0.4, 0.8, 0.5],
            [0.9, 0.1, 0.6, 1.0],
        ] {
            let back = rgba(hsva(color, [0.0; 4]));
            for (a, b) in color.iter().zip(back) {
                assert!((a - b).abs() < 1e-6, "{color:?} came back as {back:?}");
            }
        }
        assert_eq!(hsv([0.0, 0.0, 1.0, 1.0]), [2.0 / 3.0, 1.0, 1.0]);
    }

    #[test]
    fn black_keeps_the_hue_and_saturation_it_had_and_a_grey_keeps_its_hue() {
        let kept = [0.3, 0.7, 0.9, 1.0];
        assert_eq!(hsva([0.0, 0.0, 0.0, 1.0], kept), [0.3, 0.7, 0.0, 1.0]);
        assert_eq!(hsva([0.5, 0.5, 0.5, 1.0], kept), [0.3, 0.0, 0.5, 1.0]);
    }

    #[test]
    fn a_click_on_the_swatch_opens_the_popup_and_a_second_click_or_escape_closes_it() {
        let square = rect_of("##square");
        let (_, frames) = run(
            BLUE,
            vec![
                vec![],
                click((10.0, 10.0), 0),
                vec![],
                click((10.0, 10.0), 1000),
                click((10.0, 10.0), 2000),
                vec![Event::Key(test::key(Key::Escape))],
            ],
        );
        let open: Vec<bool> = (frames.iter())
            .map(|frame| frame_has(frame, square))
            .collect();
        assert_eq!(open, [false, true, true, false, true, false]);
    }

    /// Whether a gradient was drawn at `rect`.
    fn frame_has(frame: &test::Frame, rect: Rect) -> bool {
        frame
            .scene
            .shapes
            .iter()
            .any(|shape| matches!(shape, Shape::Gradient { rect: at, .. } if *at == rect))
    }

    #[test]
    fn a_press_outside_the_popup_closes_it() {
        let square = rect_of("##square");
        let (_, frames) = run(
            BLUE,
            vec![vec![], click((10.0, 10.0), 0), click((390.0, 390.0), 1000)],
        );
        assert!(frame_has(&frames[1], square));
        assert!(!frame_has(&frames[2], square));
    }

    /// Whether the swatch, and a focusable box at the bottom right, have
    /// focus after each step.
    fn focus_after(steps: Vec<Vec<Event>>) -> Vec<[bool; 2]> {
        let mut color = BLUE;
        let count = steps.len();
        let steps = (steps.into_iter().enumerate())
            .map(|(i, events)| (i as u64, events))
            .collect();
        let mut seen = vec![[false; 2]; count];
        frames(WINDOW, steps, |ui| {
            let id = ui.id("color");
            ui.color(id, &mut color);
            let other = ui.leaf(Spec {
                id: ui.id("other"),
                float: Some(Point { x: 300, y: 350 }),
                width: Length::Px(50),
                height: Length::Px(20),
                click: true,
                focus: true,
                ..Spec::default()
            });
            seen[ui.now_ms() as usize] = [ui.signal(id).focused, other.focused];
        });
        seen
    }

    #[test]
    fn escape_closes_the_popup_and_gives_the_focus_back_to_the_swatch() {
        let focus = focus_after(vec![
            vec![],
            click((10.0, 10.0), 0),
            vec![Event::Key(test::key(Key::Escape))],
        ]);
        assert_eq!(focus[1], [false, false]);
        assert_eq!(focus[2], [true, false]);
    }

    #[test]
    fn a_press_outside_the_popup_leaves_the_focus_where_the_press_put_it() {
        let on_space = focus_after(vec![
            vec![],
            click((10.0, 10.0), 0),
            click((390.0, 390.0), 1000),
        ]);
        assert_eq!(on_space[2], [false, false]);
        let on_box = focus_after(vec![
            vec![],
            click((10.0, 10.0), 0),
            click((320.0, 360.0), 1000),
        ]);
        assert_eq!(on_box[2], [false, true]);
    }

    #[test]
    fn a_drag_in_the_square_sets_saturation_and_value_and_black_keeps_the_hue() {
        let square = rect_of("##square");
        let top_right = (square.right() as f64 - 1.0, square.y as f64);
        let bottom_right = (square.right() as f64 - 1.0, square.bottom() as f64 - 1.0);
        let middle = center(square);
        let (colors, _) = run(
            BLUE,
            vec![
                vec![],
                click((10.0, 10.0), 0),
                vec![],
                vec![move_to(bottom_right), press(bottom_right, 1000)],
                vec![move_to(middle)],
                vec![move_to(top_right)],
                vec![release(top_right, 1100)],
            ],
        );
        assert_eq!(colors[3], [0.0, 0.0, 0.0, 1.0]);
        let [red, green, blue, alpha] = colors[4];
        assert!(
            red == green && blue > red && alpha == 1.0,
            "{:?}",
            colors[4]
        );
        assert_eq!(colors[5], BLUE);
        assert_eq!(colors[6], BLUE);
    }

    #[test]
    fn the_hue_and_alpha_strips_set_the_hue_and_the_alpha() {
        let (hue, alpha) = (rect_of("##hue"), rect_of("##alpha"));
        let left_of = |rect: Rect| (rect.x as f64, rect.y as f64 + 1.0);
        let (colors, _) = run(
            BLUE,
            vec![
                vec![],
                click((10.0, 10.0), 0),
                vec![],
                click(left_of(hue), 1000),
                click(left_of(alpha), 2000),
            ],
        );
        assert_eq!(colors[3], [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(colors[4], [1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn a_hex_code_typed_in_the_field_sets_the_colour_and_text_that_is_not_one_does_not() {
        let field = center(rect_of("##hex"));
        let all = test::chord("ctrl+a");
        let typed = |text: &str| Event::Text(text.to_string());
        let enter = Event::Key(test::key(Key::Enter));
        let (colors, frames) = run(
            BLUE,
            vec![
                vec![],
                click((10.0, 10.0), 0),
                vec![],
                click(field, 1000),
                vec![all.clone(), typed("#ff000080")],
                vec![all, typed("nope"), enter],
                vec![],
            ],
        );
        assert_eq!(colors[4], [1.0, 0.0, 0.0, 128.0 / 255.0]);
        assert_eq!(colors[5], colors[4]);
        assert!(frames[4].shows("#ff000080"));
        assert!(!frames[6].shows("nope"));
    }
}
