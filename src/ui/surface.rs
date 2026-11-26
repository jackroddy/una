use std::sync::{Arc, Mutex};

use super::{Id, Length, Look, Node, Spec, Ui, hash};
use crate::grid::Rect;
use crate::surface::{self, Asked, Placement, Surface, SurfaceFrame, SurfaceSignal};

/// What a box knows of the app-drawn pane it shows.
pub(super) struct Shown {
    number: u64,
    asked: Arc<Mutex<Asked>>,

    /// Where the pane's surface goes, once the frame is laid out.
    pub placement: Option<Placement>,
}

/// The size of a pane's content as `Ui::surface` last reported it.
#[derive(Clone, Copy, PartialEq, Default)]
struct Reported((u32, u32));

impl Ui {
    /// A box that fills its parent and shows `surface`.
    pub fn surface(&mut self, surface: &mut Surface) -> SurfaceSignal {
        let seed = self.seeds.last().copied().unwrap_or(0);
        let id = Id(hash(seed, ("surface", surface.number())).max(1));
        let index = self.push(&Spec {
            id,
            width: Length::Fill(1),
            height: Length::Fill(1),
            look: Look {
                fill: Some(self.palette.background),
                ..Look::default()
            },
            click: true,
            focus: true,
            scroll: true,
            ..Spec::default()
        });
        self.boxes[index].surface = Some(Shown {
            number: surface.number(),
            asked: surface.asked(),
            placement: None,
        });

        let mut signal = self.signal(id);
        let content = surface::content(signal.rect, self.scale);
        let (dx, dy) = (content.x - signal.rect.x, content.y - signal.rect.y);
        signal.at = (signal.at).map(|(x, y)| (x - dx as f64, y - dy as f64));
        signal.rect = content;
        let size = (content.width.max(0) as u32, content.height.max(0) as u32);
        let resized = self.state::<Reported>(id).0 != size;
        self.set_state(id, Reported(size));
        SurfaceSignal {
            signal,
            size,
            resized,
        }
    }

    /// Whether a pane of the last build was laid out at a size other than
    /// the one `surface` reported to the app.
    pub(super) fn surface_resized(&self) -> bool {
        (self.last.boxes.iter())
            .filter(|node| node.surface.is_some())
            .any(|node| {
                let content = surface::content(node.rect, self.scale);
                let size = (content.width.max(0) as u32, content.height.max(0) as u32);
                self.kept::<Reported>(node.id)
                    .is_some_and(|reported| reported.0 != size)
            })
    }

    /// Finds where each pane of the last build goes.
    pub(super) fn place_surfaces(&mut self) {
        let scale = self.scale;
        for i in 0..self.last.boxes.len() {
            if self.last.boxes[i].surface.is_none() {
                continue;
            }
            let clip = clip_region(&self.last.boxes, i);
            let node = &mut self.last.boxes[i];
            let rect = node.rect;
            let Some(shown) = &mut node.surface else {
                continue;
            };
            let asked = surface::lock(&shown.asked);
            shown.placement = surface::placement(rect, clip, asked.size, asked.view, scale);
        }
    }

    /// Each pane of the last build, with where it goes and the buffer the
    /// app presented since the last call.
    pub(crate) fn take_surfaces(&mut self) -> Vec<SurfaceFrame> {
        (self.last.boxes.iter())
            .filter_map(|node| node.surface.as_ref())
            .map(|shown| SurfaceFrame {
                number: shown.number,
                placement: shown.placement,
                buffer: surface::lock(&shown.asked).buffer.take(),
            })
            .collect()
    }
}

/// The rectangle the clipping ancestors of box `i` cut it to.
fn clip_region(boxes: &[Node], i: usize) -> Rect {
    let mut region = Rect {
        x: i32::MIN / 2,
        y: i32::MIN / 2,
        width: i32::MAX,
        height: i32::MAX,
    };
    let mut parent = boxes[i].parent;
    while let Some(p) = parent {
        if boxes[p].clip {
            region = region.intersect(boxes[p].rect);
        }
        parent = boxes[p].parent;
    }
    region
}

#[cfg(test)]
mod tests {
    use super::super::test::{self, frames};
    use crate::grid::{Rect, Size};
    use crate::scene::Shape;
    use crate::surface::{Buffer, Format, Surface};
    use crate::ui::{Spec, Ui};

    const WINDOW: Size = Size {
        width: 200,
        height: 100,
    };

    fn holes(frame: &test::Frame) -> Vec<Rect> {
        (frame.scene.shapes.iter())
            .filter_map(|shape| match shape {
                Shape::Hole { rect } => Some(*rect),
                _ => None,
            })
            .collect()
    }

    /// A pane under a 20-pixel bar, which fills the rest of the window.
    fn pane(ui: &mut Ui, surface: &mut Surface) -> super::SurfaceSignal {
        ui.leaf(Spec {
            width: crate::ui::Length::Fill(1),
            height: crate::ui::Length::Px(20),
            ..Spec::default()
        });
        ui.surface(surface)
    }

    #[test]
    fn a_pane_reports_its_size_in_the_frame_it_is_first_laid_out() {
        let mut surface = Surface::new();
        let mut signals = Vec::new();
        let frames = frames(WINDOW, vec![(0, vec![]), (10, vec![])], |ui| {
            signals.push(pane(ui, &mut surface));
        });
        let reported: Vec<((u32, u32), bool)> = (signals.iter())
            .map(|signal| (signal.size, signal.resized))
            .collect();
        assert_eq!(
            reported,
            [((0, 0), false), ((200, 80), true), ((200, 80), false)]
        );
        assert!(!frames[0].requests.again);
    }

    #[test]
    fn a_buffer_presented_in_the_frame_shows_in_it_through_a_hole_it_covers() {
        let mut surface = Surface::new();
        let mut taken = Vec::new();
        let mut ui = Ui::new();
        for now_ms in [0, 10] {
            let input = crate::ui::FrameInput {
                window: WINDOW,
                scale: 120,
                metrics: test::metrics(),
                now_ms,
                events: Vec::new(),
                clipboard: None,
                primary: None,
            };
            let scene = ui.frame(input, |ui| {
                let signal = pane(ui, &mut surface);
                if signal.resized {
                    surface.present(Buffer::new(150, 80, Format::Rgba));
                }
            });
            let holes: Vec<Rect> = (scene.shapes.iter())
                .filter_map(|shape| match shape {
                    Shape::Hole { rect } => Some(*rect),
                    _ => None,
                })
                .collect();
            let frames = ui.take_surfaces();
            taken.push((
                holes,
                frames
                    .iter()
                    .map(|frame| frame.buffer.is_some())
                    .collect::<Vec<_>>(),
            ));
        }
        let hole = Rect {
            x: 0,
            y: 20,
            width: 150,
            height: 80,
        };
        assert_eq!(taken[0], (vec![hole], vec![true]));
        assert_eq!(taken[1], (vec![hole], vec![false]));
    }

    #[test]
    fn a_pane_with_nothing_presented_shows_the_background_and_no_hole() {
        let mut surface = Surface::new();
        let frames = frames(WINDOW, vec![(0, vec![])], |ui| {
            pane(ui, &mut surface);
        });
        assert!(holes(&frames[0]).is_empty());
    }

    #[test]
    fn at_a_fractional_scale_the_pane_and_pointer_positions_start_on_a_whole_step() {
        let mut surface = Surface::new();
        let mut ui = Ui::new();
        let mut signals = Vec::new();
        let steps = [vec![], vec![test::move_to((10.0, 22.0))]];
        for (now_ms, events) in steps.into_iter().enumerate() {
            let input = crate::ui::FrameInput {
                window: Size {
                    width: 200,
                    height: 102,
                },
                scale: 150,
                metrics: test::metrics(),
                now_ms: now_ms as u64,
                events,
                clipboard: None,
                primary: None,
            };
            ui.frame(input, |ui| {
                ui.leaf(Spec {
                    height: crate::ui::Length::Px(22),
                    ..Spec::default()
                });
                signals.push(ui.surface(&mut surface));
            });
        }
        let last = signals.last().unwrap();
        assert_eq!(
            last.signal.rect,
            Rect {
                x: 0,
                y: 25,
                width: 200,
                height: 75,
            }
        );
        assert_eq!(last.size, (200, 75));
        assert_eq!(last.signal.at, Some((10.0, -3.0)));
    }

    #[test]
    fn a_pane_takes_clicks_focus_and_the_wheel() {
        let mut surface = Surface::new();
        let mut signals = Vec::new();
        let steps = vec![
            (0, vec![]),
            (10, test::click((50.0, 50.0), 10)),
            (
                20,
                vec![crate::input::Event::Scroll {
                    at: (50.0, 50.0),
                    rows: 1.0,
                    columns: 0.0,
                }],
            ),
        ];
        frames(WINDOW, steps, |ui| signals.push(pane(ui, &mut surface)));
        assert!(signals.iter().any(|signal| signal.signal.clicked));
        assert!(signals.last().unwrap().signal.focused);
        assert!(
            signals
                .iter()
                .any(|signal| signal.signal.scrolled == (0.0, 1.0))
        );
    }
}
