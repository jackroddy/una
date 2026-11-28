use super::{Id, Signal, Ui};

impl Ui {
    /// Starts a drag that carries `payload` from the box of `signal`, once
    /// the box is held and the pointer has moved half a cell from the
    /// press. Calls while a drag goes on change nothing.
    pub fn drag<T: 'static>(&mut self, signal: Signal, payload: T) {
        let (Some(from), Some(to)) = (self.route.press_at, self.route.pointer()) else {
            return;
        };
        let threshold = f64::from(self.metrics.cell.height / 2);
        if (to.0 - from.0).abs() >= threshold || (to.1 - from.1).abs() >= threshold {
            self.start_drag(signal.id, payload);
        }
    }

    /// Starts a drag from the box `source` at once, while it is held.
    pub(super) fn start_drag<T: 'static>(&mut self, source: Id, payload: T) {
        if source != Id::NONE && self.route.capture == source && self.route.drag.is_none() {
            self.route.drag = Some(Box::new(payload));
        }
    }

    /// The payload of the drag going on, if it has this type. A drag of
    /// files from another app carries a `Vec<PathBuf>`.
    pub fn dragging<T: 'static>(&self) -> Option<&T> {
        self.route.drag.as_ref()?.downcast_ref()
    }

    /// Makes the box of `signal` a drop site for payloads of this type,
    /// and takes the payload dropped on it in this build. While a drag of
    /// this type is over the box, its signal is hovered and has `at`.
    pub fn dropped<T: 'static>(&mut self, signal: Signal) -> Option<T> {
        if signal.id == Id::NONE {
            return None;
        }
        if self.dragging::<T>().is_some() {
            self.drop_takers.insert(signal.id);
        }
        let (_, payload) = (self.route.dropped)
            .take_if(|(site, payload)| *site == signal.id && payload.is::<T>())?;
        payload.downcast().ok().map(|payload| *payload)
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::super::test::{frames, move_to, press, release};
    use super::super::*;

    const WINDOW: Size = Size {
        width: 400,
        height: 300,
    };

    /// A box 100 by 20 pixels at `y`, holding `text`.
    fn row<'a>(ui: &Ui, text: &'a str, y: i32) -> Spec<'a> {
        Spec {
            id: ui.id(text),
            text,
            width: Length::Px(100),
            height: Length::Px(20),
            float: Some(Point { x: 0, y }),
            click: true,
            ..Spec::default()
        }
    }

    /// Builds a source box "a" at the top that drags the number 7, and a
    /// drop site "b" below it, and returns what each build saw: the
    /// payload dragged, whether "b" was hovered, and what it took.
    fn drag_and_drop(steps: Vec<(u64, Vec<Event>)>) -> Vec<(Option<u32>, bool, Option<u32>)> {
        let mut seen = Vec::new();
        frames(WINDOW, steps, |ui| {
            let a = ui.leaf(row(ui, "a", 0));
            ui.drag(a, 7_u32);
            let b = ui.leaf(Spec {
                click: false,
                ..row(ui, "b", 100)
            });
            let dropped = ui.dropped::<u32>(b);
            seen.push((ui.dragging::<u32>().copied(), b.hovered, dropped));
        });
        seen
    }

    #[test]
    fn a_drag_starts_once_the_pointer_moves_half_a_cell_and_drops_on_the_site_under_it() {
        let seen = drag_and_drop(vec![
            (0, vec![]),
            (1, vec![press((10.0, 10.0), 1)]),
            (2, vec![move_to((10.0, 19.0))]),
            (3, vec![move_to((10.0, 20.0))]),
            (4, vec![move_to((10.0, 110.0))]),
            (5, vec![release((10.0, 110.0), 5)]),
        ]);
        let builds: Vec<_> = seen.iter().skip(1).step_by(2).collect();
        assert_eq!(builds[0], &(None, false, None), "the press");
        assert_eq!(builds[1], &(None, false, None), "nine pixels down");
        assert_eq!(builds[2], &(Some(7), false, None), "ten pixels down");
        assert_eq!(builds[3], &(Some(7), true, None), "over the site");
        assert_eq!(builds[4], &(None, false, Some(7)), "the release");
        assert_eq!(seen[10], (None, false, None), "the build after the drop");
    }

    #[test]
    fn a_drop_outside_any_site_is_taken_by_none() {
        let seen = drag_and_drop(vec![
            (0, vec![]),
            (1, vec![press((10.0, 10.0), 1)]),
            (2, vec![move_to((200.0, 200.0))]),
            (3, vec![release((200.0, 200.0), 3)]),
            (4, vec![move_to((10.0, 110.0))]),
        ]);
        assert_eq!(seen[3].0, Some(7));
        assert!(seen.iter().all(|(_, _, dropped)| dropped.is_none()));
        assert!(seen[5..].iter().all(|(dragging, _, _)| dragging.is_none()));
    }

    #[test]
    fn a_site_for_another_type_neither_shows_hovered_nor_takes_the_drop() {
        let steps = vec![
            (0, vec![]),
            (1, vec![press((10.0, 10.0), 1)]),
            (2, vec![move_to((10.0, 110.0))]),
            (3, vec![move_to((10.0, 111.0))]),
            (4, vec![release((10.0, 111.0), 4)]),
        ];
        let mut seen = Vec::new();
        frames(WINDOW, steps, |ui| {
            let a = ui.leaf(row(ui, "a", 0));
            ui.drag(a, 7_u32);
            let b = ui.leaf(Spec {
                click: false,
                ..row(ui, "b", 100)
            });
            seen.push((b.hovered, ui.dropped::<String>(b)));
        });
        assert!(seen.iter().all(|seen| *seen == (false, None)));
    }

    #[test]
    fn a_site_on_a_tooltip_ghost_still_takes_the_drop_through_it() {
        let steps = vec![
            (0, vec![]),
            (1, vec![press((10.0, 10.0), 1)]),
            (2, vec![move_to((10.0, 110.0))]),
            (3, vec![release((10.0, 110.0), 3)]),
        ];
        let mut dropped = Vec::new();
        frames(WINDOW, steps, |ui| {
            let a = ui.leaf(row(ui, "a", 0));
            ui.drag(a, 7_u32);
            let b = ui.leaf(row(ui, "b", 100));
            if ui.dragging::<u32>().is_some() {
                ui.layer(Layer::Tooltip, |ui| {
                    ui.leaf(row(ui, "ghost", 100));
                });
            }
            dropped.extend(ui.dropped::<u32>(b));
        });
        assert_eq!(dropped, [7]);
    }

    #[test]
    fn files_dragged_from_another_app_drop_on_the_site_under_the_drop_and_not_after_it_leaves() {
        let paths = vec![PathBuf::from("/tmp/a.txt")];
        let entered = Event::DragEntered {
            paths: paths.clone(),
        };
        let steps = vec![
            (0, vec![]),
            (1, vec![entered.clone(), move_to((10.0, 110.0))]),
            (2, vec![Event::Dropped { at: (10.0, 112.0) }]),
            (3, vec![entered, move_to((10.0, 110.0))]),
            (4, vec![Event::DragLeft, Event::PointerLeft]),
        ];
        let mut seen = Vec::new();
        frames(WINDOW, steps, |ui| {
            let site = ui.leaf(Spec {
                click: false,
                ..row(ui, "files", 100)
            });
            let dragging = ui.dragging::<Vec<PathBuf>>().is_some();
            seen.push((dragging, site.hovered, ui.dropped(site)));
        });
        assert_eq!(seen[1], (true, false, None));
        assert_eq!(seen[2], (true, true, None));
        assert_eq!(seen[3], (false, false, Some(paths)));
        assert_eq!(seen[6], (true, true, None));
        assert!(seen[7..].iter().all(|seen| *seen == (false, false, None)));
    }
}
