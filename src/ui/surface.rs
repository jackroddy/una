use std::sync::{Arc, Mutex};

use super::{Flow, Id, Length, Look, Node, Span, Spec, Ui, hash};
use crate::grid::{Point, Rect, Size};
use crate::input::Cursor;
use crate::panes::Axis;
use crate::scene::Face;
use crate::surface::{self, Asked, Buffer, Placement, Surface, SurfaceFrame, SurfaceSignal};
use crate::text::{char_columns, columns};
use crate::theme::Rgba;

/// What a box knows of the app-drawn pane it shows.
pub(super) struct Shown {
    number: u64,
    asked: Arc<Mutex<Asked>>,

    /// The pointer's shape over the pane, or `None` to hide it.
    pub cursor: Option<Cursor>,

    /// Where the pane's surface goes, once the frame is laid out.
    pub placement: Option<Placement>,
}

/// The size of a pane's content as `Ui::surface` last reported it.
#[derive(Clone, Copy, PartialEq, Default)]
struct Reported((u32, u32));

impl Ui {
    /// A box that fills its parent and shows `surface`.
    pub fn surface(&mut self, surface: &mut Surface) -> SurfaceSignal {
        let id = self.surface_id(surface);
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
            cursor: surface.cursor(),
            placement: None,
        });
        self.boxes[index].raw = surface.raw_keys();

        let mut signal = self.signal(id);
        let content = surface::content(signal.rect, self.scale);
        let (dx, dy) = (content.x - signal.rect.x, content.y - signal.rect.y);
        signal.at = (signal.at).map(|(x, y)| (x - dx as f64, y - dy as f64));
        if let Some(pinch) = &mut signal.pinched {
            pinch.at = (pinch.at.0 - dx as f64, pinch.at.1 - dy as f64);
        }
        signal.rect = content;
        let size = (content.width.max(0) as u32, content.height.max(0) as u32);
        let resized = self.state::<Reported>(id).0 != size;
        self.set_state(id, Reported(size));
        SurfaceSignal {
            signal,
            size,
            resized,
            scrolled_to: (None, None),
        }
    }

    fn surface_id(&self, surface: &Surface) -> Id {
        let seed = self.seeds.last().copied().unwrap_or(0);
        Id(hash(seed, ("surface", surface.number())).max(1))
    }

    /// `surface`, with a scroll bar for `across` along its bottom edge and
    /// one for `down` along its right edge. Each bar shows while its
    /// content is longer than its view, and the box fills its parent.
    pub fn scrolled_surface(
        &mut self,
        surface: &mut Surface,
        across: Option<Span>,
        down: Option<Span>,
    ) -> SurfaceSignal {
        let id = self.surface_id(surface);
        let across_id = Id(hash(id.0, "##across").max(1));
        let down_id = Id(hash(id.0, "##down").max(1));
        let across = across.filter(Span::overflows);
        let down = down.filter(Span::overflows);
        let across_to = across.and_then(|span| self.drag_bar(across_id, Axis::Horizontal, span));
        let down_to = down.and_then(|span| self.drag_bar(down_id, Axis::Vertical, span));
        let across_room = self.rect(across_id).map_or(0, |rect| rect.width);
        let down_room = self.rect(down_id).map_or(0, |rect| rect.height);
        let fill = Spec {
            width: Length::Fill(1),
            height: Length::Fill(1),
            ..Spec::default()
        };
        let face = self.style.face;
        let mut signal = None;
        self.group(fill, |ui| {
            let row = Spec {
                flow: Flow::Row,
                ..fill
            };
            ui.group(row, |ui| {
                signal = Some(ui.surface(surface));
                if let Some(span) = down {
                    let start = down_to.unwrap_or(span.start);
                    ui.scroll_bar(down_id, Axis::Vertical, Span { start, ..span }, down_room);
                }
            });
            if let Some(span) = across {
                let row = Spec {
                    flow: Flow::Row,
                    width: Length::Fill(1),
                    ..Spec::default()
                };
                ui.group(row, |ui| {
                    let start = across_to.unwrap_or(span.start);
                    let span = Span { start, ..span };
                    ui.scroll_bar(across_id, Axis::Horizontal, span, across_room);
                    if down.is_some() {
                        ui.leaf(Spec {
                            width: Length::Cells(1),
                            height: Length::Cells(1),
                            face,
                            ..Spec::default()
                        });
                    }
                });
            }
        });
        SurfaceSignal {
            scrolled_to: (across_to, down_to),
            ..signal.unwrap()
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
        (self.last.order.iter())
            .filter_map(|&index| self.last.boxes[index].surface.as_ref())
            .map(|shown| SurfaceFrame {
                number: shown.number,
                placement: shown.placement,
                presented: surface::lock(&shown.asked).presented.take(),
                asked: shown.asked.clone(),
            })
            .collect()
    }

    /// The size of `text` in `face`, in pixels: its cells across and one
    /// cell down.
    pub fn text_size(&self, text: &str, face: Face) -> Size {
        let cell = self.metrics.cell(face);
        Size {
            width: columns(text) as i32 * cell.width,
            height: cell.height,
        }
    }

    /// Draws `text` into `buffer` in `face` and `color`, unscaled on whole
    /// pixels, with its first cell's top left corner at `at`, and returns
    /// its width in pixels. What falls off the buffer is left out.
    pub fn draw_text(
        &mut self,
        buffer: &mut Buffer,
        at: Point,
        face: Face,
        color: Rgba,
        text: &str,
    ) -> i32 {
        let width = self.text_size(text, face).width;
        let Some(fonts) = &mut self.fonts else {
            return width;
        };
        let cell_width = fonts.font(face).cell_width as i32;
        let mut pen = at.x;
        for character in text.chars() {
            if let Some(glyph) = fonts.glyph(face, character) {
                buffer.blend_glyph(pen, at.y, &glyph, color);
            }
            pen += char_columns(character) as i32 * cell_width;
        }
        width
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
    use crate::grid::{Point, Rect, Size};
    use crate::input::Cursor;
    use crate::scene::Face;
    use crate::scene::Shape;
    use crate::surface::{Buffer, Format, Surface};
    use crate::text::Fonts;
    use crate::theme::DEFAULT_FONT;
    use crate::ui::Metrics;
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

    fn cursors_over_bar_then_pane(surface: &mut Surface) -> Vec<Option<Option<Cursor>>> {
        let steps = vec![
            (0, vec![crate::Event::PointerMoved { at: (50.0, 10.0) }]),
            (10, vec![crate::Event::PointerMoved { at: (50.0, 60.0) }]),
        ];
        let frames = frames(WINDOW, steps, |ui| {
            pane(ui, surface);
        });
        frames.iter().map(|frame| frame.requests.cursor).collect()
    }

    #[test]
    fn the_pointer_over_a_pane_is_the_default_until_the_app_sets_one() {
        let mut surface = Surface::new();
        assert_eq!(
            cursors_over_bar_then_pane(&mut surface),
            [Some(Some(Cursor::Default)), Some(Some(Cursor::Default))]
        );
        surface.set_cursor(Some(Cursor::ZoomIn));
        assert_eq!(
            cursors_over_bar_then_pane(&mut surface),
            [Some(Some(Cursor::Default)), Some(Some(Cursor::ZoomIn))]
        );
    }

    #[test]
    fn a_pane_set_to_no_cursor_hides_the_pointer_only_over_it() {
        let mut surface = Surface::new();
        surface.set_cursor(None);
        assert_eq!(
            cursors_over_bar_then_pane(&mut surface),
            [Some(Some(Cursor::Default)), Some(None)]
        );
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
                refresh_millihertz: None,
                events: Vec::new(),
                clipboard: None,
                clipboard_types: Vec::new(),
                primary: None,
                primary_types: Vec::new(),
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
                    .map(|frame| frame.presented.is_some())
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
                refresh_millihertz: None,
                events,
                clipboard: None,
                clipboard_types: Vec::new(),
                primary: None,
                primary_types: Vec::new(),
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
            (20, vec![crate::ui::test::wheel((50.0, 50.0), 1.0)]),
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

    #[test]
    fn a_pane_takes_the_frames_pinches_multiplied_and_centred_in_its_own_pixels() {
        let mut surface = Surface::new();
        let mut signals = Vec::new();
        let pinch = |at, scale| crate::input::Event::Pinch { at, scale };
        let steps = vec![
            (0, vec![]),
            (10, vec![pinch((40.0, 50.0), 1.5), pinch((50.0, 60.0), 0.5)]),
            (20, vec![]),
        ];
        frames(WINDOW, steps, |ui| signals.push(pane(ui, &mut surface)));
        let pinched: Vec<_> = (signals.iter())
            .filter_map(|signal| signal.signal.pinched)
            .collect();
        let both = crate::ui::Pinch {
            scale: 0.75,
            at: (50.0, 40.0),
        };
        assert_eq!(pinched, [both]);
    }

    #[test]
    fn a_scrolled_surface_gives_a_cell_to_the_bar_of_each_axis_that_overflows() {
        let mut surface = Surface::new();
        let mut sizes = Vec::new();
        let long = crate::ui::Span {
            content: 1000.0,
            start: 0.0,
            view: 80.0,
        };
        let short = crate::ui::Span {
            content: 50.0,
            ..long
        };
        let spans = [
            (None, None),
            (Some(long), None),
            (Some(long), Some(short)),
            (Some(long), Some(long)),
        ];
        for (across, down) in spans {
            let mut size = (0, 0);
            frames(WINDOW, vec![(0, vec![])], |ui| {
                size = ui.scrolled_surface(&mut surface, across, down).size;
            });
            sizes.push(size);
        }
        assert_eq!(sizes, [(200, 100), (200, 80), (200, 80), (190, 80)]);
    }

    #[test]
    fn dragging_a_scrolled_surface_bar_hands_back_the_start_under_the_thumb() {
        let mut surface = Surface::new();
        let mut start = 0.0;
        let mut dragged = Vec::new();
        let steps = vec![
            (0, vec![]),
            (10, vec![]),
            (20, vec![test::press((195.0, 5.0), 20)]),
            (30, vec![test::move_to((195.0, 35.0))]),
            (40, vec![test::release((195.0, 35.0), 40)]),
        ];
        frames(WINDOW, steps, |ui| {
            let down = crate::ui::Span {
                content: 1000.0,
                start,
                view: 100.0,
            };
            let signal = ui.scrolled_surface(&mut surface, None, Some(down));
            if let Some(to) = signal.scrolled_to.1 {
                start = to;
                dragged.push(to);
            }
        });

        // the thumb is 20 pixels, the least it can be, so 80 pixels of
        // track stand for 900 of content and 30 pixels move it 337.5
        assert_eq!(dragged, [337.5]);
    }

    #[test]
    fn text_is_drawn_into_a_buffer_on_cells_in_its_colour_and_cut_at_the_edges() {
        let fonts = Fonts::load(DEFAULT_FONT, 14.0, 14.0).unwrap();
        let cell = Size {
            width: fonts.chrome.cell_width as i32,
            height: fonts.chrome.cell_height as i32,
        };
        let mut ui = Ui::new();
        ui.set_fonts(fonts);
        let input = crate::ui::FrameInput {
            window: WINDOW,
            scale: 120,
            metrics: Metrics {
                cell,
                large_cell: cell,
            },
            now_ms: 0,
            refresh_millihertz: None,
            events: Vec::new(),
            clipboard: None,
            clipboard_types: Vec::new(),
            primary: None,
            primary_types: Vec::new(),
        };
        let red = [1.0, 0.0, 0.0, 1.0];
        let blank = || {
            let mut buffer = Buffer::new(4 * cell.width as u32, cell.height as u32, Format::Bgra);
            buffer.pixels().fill(0);
            buffer
        };
        ui.frame(input, |ui| {
            let size = ui.text_size("日a", Face::Chrome);
            assert_eq!(
                size,
                Size {
                    width: 3 * cell.width,
                    height: cell.height
                }
            );

            let mut whole = blank();
            let at = Point { x: 0, y: 0 };
            assert_eq!(
                ui.draw_text(&mut whole, at, Face::Chrome, red, "a"),
                cell.width
            );
            let mut cut = blank();
            let at = Point {
                x: -2 * cell.width,
                y: 0,
            };
            let width = ui.draw_text(&mut cut, at, Face::Chrome, red, "日a");
            assert_eq!(width, 3 * cell.width);
            assert_eq!(whole.pixels(), cut.pixels());

            let pixels = whole.pixels().as_chunks::<4>().0;
            assert!(pixels.iter().any(|pixel| pixel[3] == 255));
            assert!((pixels.iter()).all(|&[b, g, r, a]| b == 0 && g == 0 && r == a));
        });
    }
}
