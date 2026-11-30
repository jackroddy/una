use std::any::Any;
use std::collections::HashMap;

use super::{Id, Layer, Node, Pinch, Signal, Tree};
use crate::grid::Rect;
use crate::input::{Button, Chord, Cursor, Event, Key, KeyEvent, KeyRepeat, Locks, Mods};

const DOUBLE_CLICK_MS: u32 = 400;
const DOUBLE_CLICK_PX: f64 = 4.0;

/// What one build's events did to one box.
#[derive(Clone, Copy, Default)]
struct Hits {
    pressed: bool,
    clicked: bool,
    double_clicked: bool,
    right_clicked: bool,
    middle_clicked: bool,
    activated: bool,
    dragged: (f64, f64),
    scrolled: (f64, f64),

    /// The pinches, with `at` in the window's pixels.
    pinched: Option<Pinch>,
}

/// A key press or a piece of text meant for the focused box.
#[derive(Clone, PartialEq, Debug)]
pub(super) enum Typed {
    Key(KeyEvent),
    Text(String),
}

#[derive(Clone, Copy)]
struct Click {
    id: Id,
    time_ms: u32,
    at: (f64, f64),
}

/// Where the pointer and the keyboard are, across frames, and what the
/// events of the current build did.
#[derive(Default)]
pub(super) struct Route {
    pointer: Option<(f64, f64)>,

    /// The box the pointer is over, among those that take it.
    hot: Id,

    /// The box the left button went down on, while it is down.
    pub capture: Id,

    /// The box the left button went down on in this build.
    pub pressed: Id,

    /// The boxes the right and middle buttons went down on.
    down: [Id; 2],
    last_click: Option<Click>,
    pub focus: Id,
    pub mods: Mods,
    pub locks: Locks,
    pub repeat: Option<KeyRepeat>,

    /// The raw codes of the keys held, in the order they went down.
    pub held: Vec<u32>,

    /// The raw codes of the keys whose press ran a command or moved
    /// focus, so their release reaches no box.
    swallowed: Vec<u32>,
    pub composing: String,
    hits: HashMap<Id, Hits>,

    /// The key presses and text for the focused box, in the order they came.
    pub input: Vec<Typed>,

    /// The compositor asked the window to close in this build.
    pub close: bool,

    /// The id of the command a chord or the palette ran, which runs
    /// in the next build.
    pub run: Option<String>,

    /// Where the left button last went down.
    pub press_at: Option<(f64, f64)>,

    /// The payload of the drag going on, from one of the app's boxes or
    /// from another app.
    pub drag: Option<Box<dyn Any>>,

    /// The drop site under the pointer while a drag goes on.
    drop_hot: Id,

    /// The payload dropped in this build, with the drop site it was
    /// dropped on.
    pub dropped: Option<(Id, Box<dyn Any>)>,
}

impl Tree {
    /// Whether the modal layer has boxes, so the layers under it take no input.
    fn modal(&self) -> bool {
        self.roots[Layer::Modal as usize].is_some_and(|root| self.boxes[root].first_child.is_some())
    }

    fn takes_input(&self, node: &Node) -> bool {
        !self.modal() || node.layer >= Layer::Modal
    }

    /// The topmost box at `at` that `wants` picks. A box on `Popup` or
    /// higher stops the search whether or not it is picked, and passes
    /// the hit to the nearest of its ancestors at `at` that is picked.
    fn hit(&self, at: (f64, f64), wants: impl Fn(&Node) -> bool) -> Id {
        self.hit_below(Layer::Tooltip, at, wants)
    }

    /// The drop site at `at`. The boxes on `Layer::Tooltip` are passed
    /// through, since a drag's ghost is there under the pointer.
    fn drop_site(&self, at: (f64, f64)) -> Id {
        self.hit_below(Layer::Modal, at, |node| self.drop_takers.contains(&node.id))
    }

    /// `hit` among the boxes on `top` and the layers below it.
    fn hit_below(&self, top: Layer, at: (f64, f64), wants: impl Fn(&Node) -> bool) -> Id {
        let picked = |node: &Node| node.id != Id::NONE && wants(node);
        let found = (self.order.iter().rev())
            .map(|&i| &self.boxes[i])
            .filter(|node| node.layer <= top)
            .find(|node| {
                // a layer root is the whole window and stops nothing
                let blocks = node.stops || (node.layer >= Layer::Popup && node.parent.is_some());
                (picked(node) || blocks)
                    && self.takes_input(node)
                    && node.visible.contains(at.0, at.1)
            });
        let mut node = found;
        while let Some(found) = node {
            if picked(found) {
                return found.id;
            }
            node = (found.parent)
                .map(|parent| &self.boxes[parent])
                .filter(|parent| parent.visible.contains(at.0, at.1));
        }
        Id::NONE
    }

    /// Whether a press at `at` lands on a box on `Popup` or higher, or
    /// under a modal layer that has boxes.
    fn over_overlay(&self, at: (f64, f64)) -> bool {
        self.modal()
            || (self.boxes.iter()).any(|node| {
                node.layer >= Layer::Popup
                    && node.parent.is_some()
                    && node.visible.contains(at.0, at.1)
            })
    }

    /// The boxes Tab moves through: those that take focus on the modal
    /// layer while it has boxes, else on the highest layer that has one.
    fn tab_order(&self) -> Vec<Id> {
        let focusable = |layer: Layer| {
            (self.boxes.iter())
                .filter(move |node| node.focus && node.id != Id::NONE && node.layer == layer)
                .map(|node| node.id)
        };
        if self.modal() {
            return focusable(Layer::Modal).collect();
        }
        (LAYERS_DOWN.iter())
            .map(|&layer| focusable(layer).collect::<Vec<Id>>())
            .find(|ids| !ids.is_empty())
            .unwrap_or_default()
    }
}

const LAYERS_DOWN: [Layer; 4] = [Layer::Tooltip, Layer::Modal, Layer::Popup, Layer::Window];

fn clickable(node: &Node) -> bool {
    node.click || node.focus
}

impl Route {
    /// Routes one build's events to the boxes of `tree`, the last build.
    pub fn take(&mut self, events: &[Event], tree: &Tree) {
        self.hits.clear();
        self.pressed = Id::NONE;
        self.input.clear();
        self.close = false;
        self.dropped = None;
        for event in events {
            match event {
                Event::Key(key) => {
                    self.hold(key);
                    self.key(key, tree);
                }
                Event::Text(text) => {
                    if self.focused(tree).is_some() {
                        self.input.push(Typed::Text(text.clone()));
                    }
                }
                Event::Composing(text) => self.composing.clone_from(text),
                Event::PointerMoved { at } => self.move_to(*at),
                Event::PointerButton {
                    button,
                    pressed,
                    at,
                    time_ms,
                } => {
                    self.move_to(*at);
                    self.button(*button, *pressed, *at, *time_ms, tree);
                }
                Event::Scroll {
                    at, rows, columns, ..
                } => {
                    self.move_to(*at);
                    let target = tree.hit(*at, |node| node.scroll);
                    if target != Id::NONE {
                        let hits = self.hits.entry(target).or_default();
                        hits.scrolled.0 += columns;
                        hits.scrolled.1 += rows;
                    }
                }
                Event::Pinch { at, scale } => {
                    self.move_to(*at);
                    let target = tree.hit(*at, |node| node.surface.is_some());
                    if target != Id::NONE {
                        let pinched = &mut self.hits.entry(target).or_default().pinched;
                        let before = pinched.map_or(1.0, |pinch| pinch.scale);
                        *pinched = Some(Pinch {
                            scale: before * scale,
                            at: *at,
                        });
                    }
                }
                Event::PointerLeft => self.pointer = None,
                Event::Mods(mods) => self.mods = *mods,
                Event::KeysHeld(codes) => self.held.clone_from(codes),
                Event::Locks(locks) => self.locks = *locks,
                Event::KeyRepeat(repeat) => self.repeat = *repeat,
                Event::Focus(false) => {
                    self.mods = Mods::default();
                    self.held.clear();
                    self.swallowed.clear();
                }
                Event::Focus(true) => {}
                Event::CloseRequested => self.close = true,
                Event::DragEntered { paths } => self.drag = Some(Box::new(paths.clone())),
                Event::DragLeft => self.drag = None,
                Event::Dropped { at } => {
                    self.move_to(*at);
                    self.drop(*at, tree);
                }
            }
        }
        self.hot = self.pointer.map_or(Id::NONE, |at| tree.hit(at, clickable));
        self.drop_hot = match (&self.drag, self.pointer) {
            (Some(_), Some(at)) => tree.drop_site(at),
            _ => Id::NONE,
        };
    }

    /// Ends the drag going on with a drop at `at`, on the drop site there
    /// if there is one.
    fn drop(&mut self, at: (f64, f64), tree: &Tree) {
        let Some(payload) = self.drag.take() else {
            return;
        };
        let site = tree.drop_site(at);
        if site != Id::NONE {
            self.dropped = Some((site, payload));
        }
    }

    fn move_to(&mut self, at: (f64, f64)) {
        if let (Some(from), true) = (self.pointer, self.capture != Id::NONE) {
            let dragged = &mut self.hits.entry(self.capture).or_default().dragged;
            dragged.0 += at.0 - from.0;
            dragged.1 += at.1 - from.1;
        }
        self.pointer = Some(at);
    }

    fn button(&mut self, button: Button, pressed: bool, at: (f64, f64), time_ms: u32, tree: &Tree) {
        let target = tree.hit(at, clickable);
        match (button, pressed) {
            (Button::Left, true) => {
                self.capture = target;
                self.pressed = target;
                self.press_at = Some(at);
                if target != Id::NONE {
                    self.hits.entry(target).or_default().pressed = true;
                    if tree.find(target).is_some_and(|node| node.focus) {
                        self.focus = target;
                    }
                } else if !tree.over_overlay(at) {
                    self.focus = Id::NONE;
                }
            }
            (Button::Left, false) => {
                let captured = std::mem::take(&mut self.capture);
                if captured != Id::NONE {
                    self.drop(at, tree);
                }
                if captured != Id::NONE && captured == target {
                    self.click(target, time_ms, at);
                }
            }
            (Button::Right, true) => self.down[0] = target,
            (Button::Middle, true) => self.down[1] = target,
            (Button::Right, false) => {
                if std::mem::take(&mut self.down[0]) == target && target != Id::NONE {
                    self.hits.entry(target).or_default().right_clicked = true;
                }
            }
            (Button::Middle, false) => {
                if std::mem::take(&mut self.down[1]) == target && target != Id::NONE {
                    self.hits.entry(target).or_default().middle_clicked = true;
                }
            }
            (Button::Other(_), _) => {}
        }
    }

    fn click(&mut self, id: Id, time_ms: u32, at: (f64, f64)) {
        let double = self.last_click.is_some_and(|last| {
            last.id == id
                && time_ms.wrapping_sub(last.time_ms) <= DOUBLE_CLICK_MS
                && (at.0 - last.at.0).hypot(at.1 - last.at.1) <= DOUBLE_CLICK_PX
        });
        let hits = self.hits.entry(id).or_default();
        hits.clicked = true;
        if double {
            hits.double_clicked = true;
            self.last_click = None;
        } else {
            self.last_click = Some(Click { id, time_ms, at });
        }
    }

    /// The focused box, while it is in the last build and not under a modal.
    pub fn focused<'t>(&self, tree: &'t Tree) -> Option<&'t Node> {
        (tree.find(self.focus)).filter(|node| tree.takes_input(node))
    }

    /// Adds a pressed key to `held`, or takes a released one out.
    fn hold(&mut self, key: &KeyEvent) {
        let at = self.held.iter().position(|&code| code == key.code);
        match (key.pressed, at) {
            (true, None) => self.held.push(key.code),
            (false, Some(at)) => _ = self.held.remove(at),
            _ => {}
        }
    }

    fn key(&mut self, key: &KeyEvent, tree: &Tree) {
        let focused = self.focused(tree);
        let raw = focused.is_some_and(|node| node.raw);
        if !key.pressed {
            if let Some(at) = self.swallowed.iter().position(|&code| code == key.code) {
                self.swallowed.swap_remove(at);
            } else if raw {
                self.input.push(Typed::Key(key.clone()));
            }
            return;
        }
        let plain = !key.mods.ctrl && !key.mods.alt && !key.mods.logo;
        let terminal = focused.is_some_and(|node| node.terminal);
        let takes_tab = focused.is_some_and(|node| tree.tab_takers.contains(&node.id));
        if key.key == Key::Tab && plain && !terminal && !takes_tab && !raw {
            self.tab(key.mods.shift, tree);
            self.swallow(key.code);
            return;
        }
        let takes = |node: &Node| node.types || tree.key_takers.contains(&node.id);
        let typing = if raw {
            plain
        } else {
            terminal || (plain && focused.is_some_and(takes))
        };
        let chord = Chord {
            mods: key.mods,
            key: key.key,
        };
        let bound = (tree.commands.iter()).find(|command| command.chord == Some(chord));
        if let Some(command) = bound
            && !typing
        {
            self.run = Some(command.id.clone());
            self.swallow(key.code);
            return;
        }
        let Some(node) = focused else {
            return;
        };
        if raw {
            if !key.repeat {
                self.input.push(Typed::Key(key.clone()));
            }
            return;
        }
        let types = plain && matches!(key.key, Key::Char(_) | Key::Space);
        if types && node.types {
            if let Some(text) = &key.text {
                self.input.push(Typed::Text(text.clone()));
            }
            return;
        }
        if matches!(key.key, Key::Enter | Key::Space) {
            self.hits.entry(self.focus).or_default().activated = true;
        }
        self.input.push(Typed::Key(key.clone()));
    }

    fn swallow(&mut self, code: u32) {
        if !self.swallowed.contains(&code) {
            self.swallowed.push(code);
        }
    }

    fn tab(&mut self, back: bool, tree: &Tree) {
        let order = tree.tab_order();
        if order.is_empty() {
            return;
        }
        let last = order.len() - 1;
        let next = match (order.iter().position(|&id| id == self.focus), back) {
            (Some(i), false) => (i + 1) % order.len(),
            (Some(i), true) => i.checked_sub(1).unwrap_or(last),
            (None, false) => 0,
            (None, true) => last,
        };
        self.focus = order[next];
    }

    /// Where the pointer is in the window, while it is in the window.
    pub fn pointer(&self) -> Option<(f64, f64)> {
        self.pointer
    }

    /// Whether the pointer is over the box with this id, and no other
    /// box holds it, or it is the drop site under a drag.
    pub fn hovered(&self, id: Id) -> bool {
        (self.hot == id && (self.capture == Id::NONE || self.capture == id))
            || (id != Id::NONE && self.drop_hot == id)
    }

    pub fn signal(&self, id: Id, rect: Rect) -> Signal {
        let hits = self.hits.get(&id).copied().unwrap_or_default();
        let hovered = self.hovered(id);
        let held = self.capture == id;
        let at = (self.pointer)
            .filter(|_| hovered || held)
            .map(|(x, y)| (x - rect.x as f64, y - rect.y as f64));
        Signal {
            id,
            rect,
            hovered,
            pressed: hits.pressed,
            held,
            clicked: hits.clicked,
            double_clicked: hits.double_clicked,
            right_clicked: hits.right_clicked,
            middle_clicked: hits.middle_clicked,
            dragged: hits.dragged,
            scrolled: hits.scrolled,
            pinched: (hits.pinched).map(|pinch| Pinch {
                at: (pinch.at.0 - rect.x as f64, pinch.at.1 - rect.y as f64),
                ..pinch
            }),
            at,
            focused: self.focus == id,
            activated: hits.activated,
        }
    }

    /// Drops focus from a box the new build no longer has.
    pub fn forget_missing(&mut self, tree: &Tree) {
        if tree.find(self.focus).is_none() {
            self.focus = Id::NONE;
        }
    }

    /// The pointer's shape over `tree`, or `None` where it is hidden,
    /// while the pointer is in the window.
    pub fn cursor(&self, tree: &Tree) -> Option<Option<Cursor>> {
        self.pointer?;
        let over = if self.capture != Id::NONE {
            self.capture
        } else {
            self.hot
        };
        let Some(node) = tree.find(over) else {
            return Some(Some(Cursor::Default));
        };
        if let Some(shown) = &node.surface {
            return Some(shown.cursor);
        }
        Some(Some(node.cursor.unwrap_or(Cursor::Default)))
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::{click, frames, key, move_to, press, release};
    use super::super::*;
    use crate::input::{Button, Event, Key, KeyEvent, KeyRepeat, Locks, Mods};

    const WINDOW: Size = Size {
        width: 400,
        height: 300,
    };

    /// A clickable box with this text, 100 by 20 pixels.
    fn button<'a>(ui: &Ui, text: &'a str) -> Spec<'a> {
        Spec {
            id: ui.id(text),
            text,
            width: Length::Px(100),
            height: Length::Px(20),
            click: true,
            ..Spec::default()
        }
    }

    fn focusable<'a>(ui: &Ui, text: &'a str) -> Spec<'a> {
        Spec {
            focus: true,
            ..button(ui, text)
        }
    }

    #[test]
    fn a_press_and_release_on_a_box_is_a_click() {
        let frames = frames(
            WINDOW,
            vec![(0, vec![]), (10, click((50.0, 10.0), 10))],
            |ui| {
                ui.leaf(button(ui, "ok"));
            },
        );
        let signal = frames[1].signal_of("ok");
        assert!(signal.clicked && signal.pressed && signal.hovered);
        assert!(!signal.held);
        assert_eq!(signal.at, Some((50.0, 10.0)));
        assert!(!frames[0].signal_of("ok").clicked);
    }

    #[test]
    fn a_press_that_leaves_the_box_and_returns_is_still_held_and_clicks() {
        let steps = vec![
            (0, vec![]),
            (10, vec![press((50.0, 10.0), 10)]),
            (20, vec![move_to((300.0, 200.0))]),
            (30, vec![move_to((60.0, 12.0))]),
            (40, vec![release((60.0, 12.0), 40)]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.leaf(button(ui, "ok"));
        });
        let away = frames[2].signal_of("ok");
        assert!(away.held && !away.hovered && !away.clicked);
        assert_eq!(away.at, Some((300.0, 200.0)));
        let back = frames[3].signal_of("ok");
        assert!(back.held && back.hovered);
        assert!(frames[4].signal_of("ok").clicked);
    }

    #[test]
    fn a_release_off_the_box_is_not_a_click() {
        let steps = vec![
            (0, vec![]),
            (10, vec![press((50.0, 10.0), 10)]),
            (20, vec![release((300.0, 200.0), 20)]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.leaf(button(ui, "ok"));
        });
        assert!(!frames[2].signal_of("ok").clicked);
        assert!(!frames[2].signal_of("ok").held);
    }

    #[test]
    fn a_drag_past_the_box_edge_keeps_reporting_travel_to_the_held_box() {
        let steps = vec![
            (0, vec![]),
            (10, vec![press((50.0, 10.0), 10)]),
            (20, vec![move_to((150.0, 10.0)), move_to((250.0, 60.0))]),
            (30, vec![move_to((250.0, 70.0))]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.leaf(button(ui, "ok"));
            ui.leaf(button(ui, "other"));
        });
        let dragged: Vec<(f64, f64)> = (frames.iter())
            .map(|frame| frame.signal_of("ok").dragged)
            .collect();
        assert_eq!(
            dragged,
            [(0.0, 0.0), (0.0, 0.0), (200.0, 50.0), (0.0, 10.0)]
        );
        assert!(frames[3].signal_of("ok").held);
        assert!(!frames[2].signal_of("other").hovered);
    }

    #[test]
    fn two_clicks_close_in_time_and_place_are_a_double_click() {
        let mut quick = click((50.0, 10.0), 100);
        quick.extend(click((52.0, 12.0), 450));
        let mut slow = click((50.0, 10.0), 1000);
        slow.extend(click((50.0, 10.0), 1500));
        let mut far = click((10.0, 10.0), 2000);
        far.extend(click((90.0, 10.0), 2100));
        let steps = vec![(0, vec![]), (1, quick), (2, slow), (3, far)];
        let frames = frames(WINDOW, steps, |ui| {
            ui.leaf(button(ui, "ok"));
        });
        assert!(frames[1].signal_of("ok").double_clicked);
        assert!(!frames[2].signal_of("ok").double_clicked);
        assert!(!frames[3].signal_of("ok").double_clicked);
    }

    #[test]
    fn a_box_hidden_under_a_later_box_gets_no_click() {
        let frames = frames(
            WINDOW,
            vec![(0, vec![]), (10, click((20.0, 10.0), 10))],
            |ui| {
                ui.leaf(button(ui, "under"));
                ui.leaf(Spec {
                    float: Some(Point { x: 0, y: 0 }),
                    ..button(ui, "over")
                });
            },
        );
        assert!(frames[1].signal_of("over").clicked);
        assert!(!frames[1].signal_of("under").clicked);
        assert!(!frames[1].signal_of("under").hovered);
    }

    #[test]
    fn a_box_cut_off_by_a_clipping_parent_is_not_hit_where_it_is_cut() {
        let steps = vec![
            (0, vec![]),
            (10, click((80.0, 10.0), 10)),
            (20, click((20.0, 10.0), 20)),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.leaf(Spec {
                width: Length::Px(200),
                ..button(ui, "behind")
            });
            let clip = Spec {
                width: Length::Px(50),
                height: Length::Px(20),
                clip: true,
                float: Some(Point { x: 0, y: 0 }),
                ..Spec::default()
            };
            ui.group(clip, |ui| {
                ui.leaf(button(ui, "cut"));
            });
        });
        assert!(!frames[1].signal_of("cut").clicked);
        assert!(frames[1].signal_of("behind").clicked);
        assert!(frames[2].signal_of("cut").clicked);
        assert!(!frames[2].signal_of("behind").clicked);
    }

    #[test]
    fn a_box_on_a_higher_layer_is_hit_before_one_drawn_later_below_it() {
        let frames = frames(
            WINDOW,
            vec![(0, vec![]), (10, click((20.0, 10.0), 10))],
            |ui| {
                ui.layer(Layer::Popup, |ui| {
                    ui.leaf(Spec {
                        float: Some(Point { x: 0, y: 0 }),
                        ..button(ui, "popup")
                    });
                });
                ui.leaf(button(ui, "window"));
            },
        );
        assert!(frames[1].signal_of("popup").clicked);
        assert!(!frames[1].signal_of("window").clicked);
    }

    #[test]
    fn a_popup_panel_without_click_stops_a_click_from_reaching_the_window_under_it() {
        let frames = frames(
            WINDOW,
            vec![(0, vec![]), (10, click((20.0, 10.0), 10))],
            |ui| {
                ui.leaf(button(ui, "window"));
                ui.layer(Layer::Popup, |ui| {
                    ui.leaf(Spec {
                        text: "panel",
                        float: Some(Point { x: 0, y: 0 }),
                        width: Length::Px(200),
                        height: Length::Px(100),
                        ..Spec::default()
                    });
                });
            },
        );
        let window = frames[1].signal_of("window");
        assert!(!window.clicked && !window.hovered);
    }

    #[test]
    fn a_label_inside_a_clickable_popup_box_passes_the_click_to_it() {
        let frames = frames(
            WINDOW,
            vec![(0, vec![]), (10, click((20.0, 10.0), 10))],
            |ui| {
                ui.leaf(button(ui, "window"));
                ui.layer(Layer::Popup, |ui| {
                    let row = Spec {
                        float: Some(Point { x: 0, y: 0 }),
                        ..button(ui, "row")
                    };
                    ui.group(row, |ui| {
                        ui.leaf(Spec {
                            text: "label",
                            width: Length::Px(50),
                            height: Length::Px(20),
                            ..Spec::default()
                        });
                    });
                });
            },
        );
        assert!(frames[1].signal_of("row").clicked);
        assert!(!frames[1].signal_of("window").clicked);
    }

    #[test]
    fn right_and_middle_clicks_are_reported_apart_from_left_clicks() {
        let at = (50.0, 10.0);
        let steps = vec![
            (0, vec![]),
            (
                10,
                vec![
                    Event::PointerButton {
                        button: Button::Right,
                        pressed: true,
                        at,
                        time_ms: 10,
                    },
                    Event::PointerButton {
                        button: Button::Right,
                        pressed: false,
                        at,
                        time_ms: 11,
                    },
                ],
            ),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.leaf(button(ui, "ok"));
        });
        let signal = frames[1].signal_of("ok");
        assert!(signal.right_clicked && !signal.clicked && !signal.middle_clicked);
    }

    #[test]
    fn tab_and_shift_tab_move_focus_through_focus_boxes_in_build_order() {
        let shift_tab = Event::Key(KeyEvent {
            mods: Mods {
                shift: true,
                ..Mods::default()
            },
            ..key(Key::Tab)
        });
        let steps = vec![
            (0, vec![]),
            (1, vec![Event::Key(key(Key::Tab))]),
            (2, vec![Event::Key(key(Key::Tab))]),
            (3, vec![Event::Key(key(Key::Tab))]),
            (4, vec![Event::Key(key(Key::Tab))]),
            (5, vec![shift_tab]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.leaf(focusable(ui, "a"));
            ui.leaf(button(ui, "not focusable"));
            ui.group(Spec::default(), |ui| {
                ui.leaf(focusable(ui, "b"));
            });
            ui.leaf(focusable(ui, "c"));
        });
        let focused: Vec<&str> = (frames.iter())
            .map(|frame| {
                ["a", "b", "c"]
                    .into_iter()
                    .find(|text| frame.signal_of(text).focused)
                    .unwrap_or("")
            })
            .collect();
        assert_eq!(focused, ["", "a", "b", "c", "a", "c"]);
    }

    #[test]
    fn a_press_on_a_focus_box_focuses_it_and_its_keys_go_to_it_alone() {
        let steps = vec![
            (0, vec![]),
            (10, click((50.0, 30.0), 10)),
            (20, vec![Event::Key(key(Key::Down))]),
        ];
        let mut taken = Vec::new();
        frames(WINDOW, steps, |ui| {
            let first = ui.leaf(focusable(ui, "first"));
            let second = ui.leaf(focusable(ui, "second"));
            taken.push((ui.take_keys(first.id).len(), ui.take_keys(second.id).len()));
        });
        assert!(taken.contains(&(0, 1)));
        assert!(taken.iter().all(|&(first, _)| first == 0));
    }

    #[test]
    fn a_typing_press_goes_to_take_text_only_for_a_box_that_types() {
        let typed = |character: char| {
            Event::Key(KeyEvent {
                text: Some(character.to_string()),
                ..key(Key::Char(character))
            })
        };
        let ctrl_a = Event::Key(KeyEvent {
            mods: Mods {
                ctrl: true,
                ..Mods::default()
            },
            ..key(Key::Char('a'))
        });
        let steps = vec![
            (0, vec![]),
            (1, vec![Event::Key(key(Key::Tab))]),
            (
                2,
                vec![typed('h'), typed('i'), ctrl_a, Event::Text("!".into())],
            ),
            (3, vec![Event::Key(key(Key::Tab))]),
            (4, vec![typed('h')]),
        ];
        let mut seen = Vec::new();
        frames(WINDOW, steps, |ui| {
            let field = ui.leaf(Spec {
                types: true,
                ..focusable(ui, "field")
            });
            let list = ui.leaf(focusable(ui, "list"));
            for id in [field.id, list.id] {
                let keys = ui.take_keys(id);
                let text = ui.take_text(id);
                if !keys.is_empty() || !text.is_empty() {
                    seen.push((keys.len(), text));
                }
            }
        });
        assert_eq!(seen, [(1, "hi!".to_string()), (1, String::new())]);
    }

    #[test]
    fn enter_or_space_activates_the_focused_box() {
        let steps = vec![
            (0, vec![]),
            (1, vec![Event::Key(key(Key::Tab))]),
            (2, vec![Event::Key(key(Key::Space))]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.leaf(focusable(ui, "ok"));
        });
        assert!(!frames[1].signal_of("ok").activated);
        assert!(frames[2].signal_of("ok").activated);
    }

    #[test]
    fn mods_follow_the_mods_event_and_clear_when_the_window_loses_focus() {
        let ctrl = Mods {
            ctrl: true,
            ..Mods::default()
        };
        let steps = vec![
            (0, vec![Event::Mods(ctrl)]),
            (1, vec![]),
            (2, vec![Event::Focus(false)]),
        ];
        let mut mods = Vec::new();
        frames(WINDOW, steps, |ui| mods.push(ui.mods()));
        assert_eq!(mods, [ctrl, ctrl, ctrl, Mods::default(), Mods::default()]);
    }

    #[test]
    fn composing_text_is_shown_to_the_focused_box_until_it_ends() {
        let steps = vec![
            (0, vec![]),
            (1, vec![Event::Key(key(Key::Tab))]),
            (2, vec![Event::Composing("に".into())]),
            (3, vec![Event::Composing(String::new())]),
        ];
        let mut composing = Vec::new();
        frames(WINDOW, steps, |ui| {
            let field = ui.leaf(focusable(ui, "field"));
            composing.push(ui.composing(field.id).map(str::to_string));
        });
        let last_of_each: Vec<Option<String>> = vec![
            composing[0].clone(),
            composing[2].clone(),
            composing[4].clone(),
            composing[6].clone(),
        ];
        assert_eq!(last_of_each, [None, None, Some("に".to_string()), None]);
    }

    #[test]
    fn a_modal_layer_blocks_the_window_and_keeps_tab_inside() {
        let steps = vec![
            (0, vec![]),
            (10, click((50.0, 10.0), 10)),
            (20, vec![Event::Key(key(Key::Tab))]),
            (30, vec![Event::Key(key(Key::Tab))]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.leaf(focusable(ui, "behind"));
            ui.layer(Layer::Modal, |ui| {
                ui.leaf(Spec {
                    float: Some(Point { x: 200, y: 200 }),
                    ..focusable(ui, "dialog")
                });
            });
        });
        let behind = frames[1].signal_of("behind");
        assert!(!behind.clicked && !behind.hovered && !behind.focused);
        assert!(frames[2].signal_of("dialog").focused);
        assert!(frames[3].signal_of("dialog").focused);
        assert!(!frames[3].signal_of("behind").focused);
    }

    /// Whether "field" and "other" have focus after each frame, for a
    /// click on "field" and then a click at `at`.
    fn focus_after_press(at: (f64, f64), build: impl FnMut(&mut Ui)) -> Vec<Vec<bool>> {
        let steps = vec![
            (0, vec![]),
            (10, click((50.0, 10.0), 10)),
            (20, click(at, 20)),
        ];
        let frames = frames(WINDOW, steps, build);
        (frames.iter())
            .map(|frame| {
                ["field", "other"]
                    .map(|text| frame.signal_of(text).focused)
                    .to_vec()
            })
            .collect()
    }

    fn label<'a>(text: &'a str) -> Spec<'a> {
        Spec {
            text,
            width: Length::Px(100),
            height: Length::Px(20),
            ..Spec::default()
        }
    }

    #[test]
    fn a_press_on_empty_space_clears_the_focus() {
        let focus = focus_after_press((300.0, 250.0), |ui| {
            ui.leaf(focusable(ui, "field"));
            ui.leaf(focusable(ui, "other"));
        });
        assert_eq!(focus[1], [true, false]);
        assert_eq!(focus[2], [false, false]);
    }

    #[test]
    fn a_press_on_a_label_clears_the_focus() {
        let focus = focus_after_press((50.0, 50.0), |ui| {
            ui.leaf(focusable(ui, "field"));
            ui.leaf(focusable(ui, "other"));
            ui.leaf(label("label"));
        });
        assert_eq!(focus[2], [false, false]);
    }

    #[test]
    fn a_press_on_a_clickable_box_that_takes_no_focus_keeps_the_focus() {
        let focus = focus_after_press((50.0, 50.0), |ui| {
            ui.leaf(focusable(ui, "field"));
            ui.leaf(focusable(ui, "other"));
            ui.leaf(button(ui, "button"));
        });
        assert_eq!(focus[2], [true, false]);
    }

    #[test]
    fn a_press_on_a_box_that_takes_focus_moves_the_focus_to_it() {
        let focus = focus_after_press((50.0, 30.0), |ui| {
            ui.leaf(focusable(ui, "field"));
            ui.leaf(focusable(ui, "other"));
        });
        assert_eq!(focus[2], [false, true]);
    }

    #[test]
    fn a_press_on_a_popup_box_that_takes_no_click_keeps_the_focus() {
        let focus = focus_after_press((300.0, 210.0), |ui| {
            ui.leaf(focusable(ui, "field"));
            ui.leaf(focusable(ui, "other"));
            ui.layer(Layer::Popup, |ui| {
                ui.leaf(Spec {
                    float: Some(Point { x: 250, y: 200 }),
                    ..label("panel")
                });
            });
        });
        assert_eq!(focus[2], [true, false]);
    }

    #[test]
    fn the_wheel_reaches_a_scroll_box_under_a_clickable_child() {
        let wheel = crate::ui::test::wheel((50.0, 10.0), 1.0);
        let frames = frames(WINDOW, vec![(0, vec![]), (10, vec![wheel])], |ui| {
            let id = ui.id("list");
            let list = Spec {
                id,
                width: Length::Px(200),
                height: Length::Px(100),
                scroll: true,
                text: "list",
                ..Spec::default()
            };
            ui.group(list, |ui| {
                ui.leaf(button(ui, "item"));
            });
        });
        assert_eq!(frames[1].signal_of("list").scrolled, (0.0, 1.0));
        assert!(frames[1].signal_of("item").hovered);
        assert_eq!(frames[1].signal_of("item").scrolled, (0.0, 0.0));
    }

    #[test]
    fn a_pinch_reaches_no_box_that_does_not_show_an_app_drawn_pane() {
        let pinch = Event::Pinch {
            at: (50.0, 10.0),
            scale: 2.0,
        };
        let frames = frames(WINDOW, vec![(0, vec![]), (10, vec![pinch])], |ui| {
            let id = ui.id("list");
            ui.leaf(Spec {
                id,
                width: Length::Px(200),
                height: Length::Px(100),
                scroll: true,
                click: true,
                text: "list",
                ..Spec::default()
            });
        });
        assert_eq!(frames[1].signal_of("list").pinched, None);
        assert!(frames[1].signal_of("list").hovered);
    }

    #[test]
    fn the_hovered_box_sets_the_pointer_shape() {
        let steps = vec![
            (0, vec![]),
            (10, vec![move_to((50.0, 10.0))]),
            (20, vec![move_to((50.0, 200.0))]),
            (30, vec![Event::PointerLeft]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            ui.leaf(Spec {
                cursor: Some(Cursor::Text),
                ..button(ui, "field")
            });
        });
        let cursors: Vec<Option<Option<Cursor>>> =
            frames.iter().map(|frame| frame.requests.cursor).collect();
        assert_eq!(
            cursors,
            [
                None,
                Some(Some(Cursor::Text)),
                Some(Some(Cursor::Default)),
                None
            ]
        );
    }

    /// A press or release of `key` with the raw code `code`.
    fn raw(key: Key, code: u32, pressed: bool) -> Event {
        Event::Key(KeyEvent {
            code,
            pressed,
            ..super::super::test::key(key)
        })
    }

    /// The keys a raw pane took in the frames of `steps`, after frames
    /// that click it into focus, as each key and whether it went down.
    fn raw_pane_keys(steps: Vec<Vec<Event>>, mut declare: impl FnMut(&mut Ui)) -> Vec<(Key, bool)> {
        let mut surface = crate::surface::Surface::new();
        surface.set_raw_keys(true);
        let mut all = vec![(0, vec![]), (10, click((50.0, 50.0), 10))];
        let later = steps.into_iter().enumerate();
        all.extend(later.map(|(i, events)| (20 + i as u64, events)));
        let mut taken = Vec::new();
        frames(WINDOW, all, |ui| {
            declare(ui);
            let pane = ui.surface(&mut surface);
            let keys = ui.take_keys(pane.signal.id);
            taken.extend(keys.iter().map(|key| (key.key, key.pressed)));
        });
        taken
    }

    #[test]
    fn a_raw_pane_takes_every_press_and_release_tab_included() {
        let steps = vec![vec![
            raw(Key::Tab, 15, true),
            raw(Key::Tab, 15, false),
            raw(Key::Char('a'), 30, true),
            raw(Key::Char('a'), 30, false),
        ]];
        let expected = vec![
            (Key::Tab, true),
            (Key::Tab, false),
            (Key::Char('a'), true),
            (Key::Char('a'), false),
        ];
        assert_eq!(raw_pane_keys(steps, |_| {}), expected);
    }

    #[test]
    fn a_chord_bound_to_a_command_runs_and_a_raw_pane_sees_neither_its_press_nor_its_release() {
        let ctrl_o = |pressed| {
            Event::Key(KeyEvent {
                mods: Mods {
                    ctrl: true,
                    ..Mods::default()
                },
                code: 24,
                pressed,
                ..key(Key::Char('o'))
            })
        };
        let steps = vec![
            vec![ctrl_o(true)],
            vec![ctrl_o(false), raw(Key::Char('a'), 30, true)],
            vec![],
        ];
        let mut ran = false;
        let taken = raw_pane_keys(steps, |ui| {
            ran |= ui.command("open", "Open", Some("ctrl+o"))
        });
        assert!(ran);
        assert_eq!(taken, [(Key::Char('a'), true)]);
    }

    #[test]
    fn a_plain_key_bound_to_a_command_reaches_a_raw_pane_and_runs_no_command() {
        let steps = vec![vec![
            raw(Key::Char('a'), 30, true),
            raw(Key::Char('a'), 30, false),
        ]];
        let mut ran = false;
        let taken = raw_pane_keys(steps, |ui| ran |= ui.command("add", "Add", Some("a")));
        assert!(!ran);
        assert_eq!(taken, [(Key::Char('a'), true), (Key::Char('a'), false)]);
    }

    #[test]
    fn a_held_chord_bound_to_a_command_runs_it_on_each_repeat_over_a_raw_pane() {
        let ctrl_o = |pressed, repeat| {
            Event::Key(KeyEvent {
                mods: Mods {
                    ctrl: true,
                    ..Mods::default()
                },
                code: 24,
                pressed,
                repeat,
                ..key(Key::Char('o'))
            })
        };
        let steps = vec![
            vec![ctrl_o(true, false)],
            vec![ctrl_o(true, true)],
            vec![ctrl_o(true, true)],
            vec![ctrl_o(false, false)],
            vec![],
        ];
        let mut runs = 0;
        let taken = raw_pane_keys(steps, |ui| {
            runs += ui.command("open", "Open", Some("ctrl+o")) as u32
        });
        assert_eq!(runs, 3);
        assert_eq!(taken, []);
    }

    #[test]
    fn a_raw_pane_gets_no_repeats() {
        let repeat = Event::Key(KeyEvent {
            code: 30,
            repeat: true,
            ..key(Key::Char('a'))
        });
        let steps = vec![vec![
            raw(Key::Char('a'), 30, true),
            repeat,
            raw(Key::Char('a'), 30, false),
        ]];
        let expected = [(Key::Char('a'), true), (Key::Char('a'), false)];
        assert_eq!(raw_pane_keys(steps, |_| {}), expected);
    }

    #[test]
    fn held_keys_start_from_those_held_at_focus_follow_each_press_and_release_and_clear_on_leave() {
        let steps = vec![
            (0, vec![Event::Focus(true), Event::KeysHeld(vec![42])]),
            (1, vec![raw(Key::Char('a'), 30, true)]),
            (2, vec![raw(Key::Other, 42, false)]),
            (3, vec![Event::Focus(false)]),
        ];
        let mut held = Vec::new();
        frames(WINDOW, steps, |ui| held.push(ui.held_keys().to_vec()));
        held.dedup();
        assert_eq!(held, [vec![42], vec![42, 30], vec![30], vec![]]);
    }

    #[test]
    fn locks_and_key_repeat_follow_their_events() {
        let caps = Locks {
            caps: true,
            num: false,
        };
        let repeat = KeyRepeat {
            rate: 25,
            delay_ms: 600,
        };
        let steps = vec![
            (0, vec![]),
            (1, vec![Event::Locks(caps), Event::KeyRepeat(Some(repeat))]),
            (2, vec![Event::KeyRepeat(None)]),
        ];
        let mut seen = Vec::new();
        frames(WINDOW, steps, |ui| seen.push((ui.locks(), ui.key_repeat())));
        seen.dedup();
        let off = Locks::default();
        assert_eq!(seen, [(off, None), (caps, Some(repeat)), (caps, None)]);
    }
}
