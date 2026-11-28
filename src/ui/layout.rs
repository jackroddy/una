use super::{Length, Metrics, Node, children};
use crate::grid::Rect;
use crate::text::columns;

/// Sizes every box on each axis, then places it and cuts it to its
/// clipping ancestors.
pub(super) fn layout(boxes: &mut [Node], metrics: Metrics) {
    for axis in [0, 1] {
        size(boxes, axis, metrics);
    }
    place(boxes);
}

fn extent(rect: Rect, axis: usize) -> i32 {
    if axis == 0 { rect.width } else { rect.height }
}

fn extent_mut(rect: &mut Rect, axis: usize) -> &mut i32 {
    if axis == 0 {
        &mut rect.width
    } else {
        &mut rect.height
    }
}

/// The padding of `node` on both sides of `axis`.
fn pad(node: &Node, axis: usize) -> i32 {
    node.pad[axis] + node.pad[axis + 2]
}

fn size(boxes: &mut [Node], axis: usize, metrics: Metrics) {
    // an in-flow box sized by its children fills when one of its in-flow
    // children fills, so a Fill box inside a column takes the room the
    // column's parent has. a floating box stays sized by its children,
    // which keeps a scroll box's content as tall as what it holds
    let mut holds_fill = vec![false; boxes.len()];
    for i in (0..boxes.len()).rev() {
        let node = &boxes[i];
        let fills = match node.length[axis] {
            Length::Fill(_) => true,
            Length::Children => holds_fill[i],
            _ => false,
        };
        if let (true, None, Some(parent)) = (fills, node.float, node.parent) {
            holds_fill[parent] = true;
        }
    }

    // a Fill child of a floating box sized by its children is sized by
    // its own children, since its parent has nothing to share
    let mut lengths: Vec<Length> = Vec::with_capacity(boxes.len());
    for (i, node) in boxes.iter().enumerate() {
        let length = match node.length[axis] {
            Length::Children if holds_fill[i] && node.float.is_none() => Length::Fill(1),
            length => length,
        };
        let length = match (length, node.parent) {
            (Length::Fill(_), Some(parent)) if lengths[parent] == Length::Children => {
                Length::Children
            }
            (length, _) => length,
        };
        lengths.push(length);
    }

    // children are built after their parent, so going backwards sizes
    // every child before its parent
    for i in (0..boxes.len()).rev() {
        let node = &boxes[i];
        let cell = metrics.cell(node.face);
        let cell = if axis == 0 { cell.width } else { cell.height };
        let size = match lengths[i] {
            Length::Cells(count) => count as i32 * cell + pad(node, axis),
            Length::Px(px) => px + pad(node, axis),
            Length::Text if axis == 0 => columns(&node.text) as i32 * cell + pad(node, axis),
            Length::Text => cell + pad(node, axis),
            Length::Children => children_extent(boxes, i, axis) + pad(node, axis),
            Length::Fill(_) => 0,
        };
        *extent_mut(&mut boxes[i].rect, axis) = size;
    }

    // and going forwards gives every parent its size before its
    // Fill children share it
    for i in 0..boxes.len() {
        share(boxes, &lengths, i, axis);
        if boxes[i].cut && boxes[i].flow.axis() == axis {
            cut(boxes, i, axis);
        }
    }
}

/// Cuts the in-flow children of `parent` along `axis` to the room its
/// earlier children leave.
fn cut(boxes: &mut [Node], parent: usize, axis: usize) {
    let mut left = (extent(boxes[parent].rect, axis) - pad(&boxes[parent], axis)).max(0);
    let mut next = boxes[parent].first_child;
    while let Some(child) = next {
        if boxes[child].float.is_none() {
            let size = extent_mut(&mut boxes[child].rect, axis);
            *size = (*size).min(left);
            left -= *size;
        }
        next = boxes[child].next_sibling;
    }
}

/// The sum of the children of `parent` along its flow, or the largest
/// across it.
fn children_extent(boxes: &[Node], parent: usize, axis: usize) -> i32 {
    let along = boxes[parent].flow.axis() == axis;
    let mut total = 0;
    for child in children(boxes, parent) {
        if boxes[child].float.is_some() {
            continue;
        }
        let size = extent(boxes[child].rect, axis);
        total = if along { total + size } else { total.max(size) };
    }
    total
}

/// Gives the Fill children of `parent` their sizes on `axis`.
fn share(boxes: &mut [Node], lengths: &[Length], parent: usize, axis: usize) {
    let inner = (extent(boxes[parent].rect, axis) - pad(&boxes[parent], axis)).max(0);
    let along = boxes[parent].flow.axis() == axis;
    let mut used = 0;
    let mut weights = 0;
    let mut last_fill = None;
    for child in children(boxes, parent) {
        match (lengths[child], boxes[child].float) {
            (Length::Fill(weight), None) => {
                weights += weight as i64;
                last_fill = Some(child);
            }
            (_, None) => used += extent(boxes[child].rect, axis),
            (_, Some(_)) => {}
        }
    }
    let left = (inner - used).max(0) as i64;
    let mut given = 0;
    let fills: Vec<usize> = children(boxes, parent)
        .filter(|&child| matches!(lengths[child], Length::Fill(_)))
        .collect();
    for child in fills {
        let Length::Fill(weight) = lengths[child] else {
            unreachable!()
        };
        let size = if !along || boxes[child].float.is_some() {
            inner
        } else if Some(child) == last_fill {
            (left - given) as i32
        } else {
            let share = (left * weight as i64).checked_div(weights).unwrap_or(0);
            given += share;
            share as i32
        };
        *extent_mut(&mut boxes[child].rect, axis) = size;
    }
}

/// Places every box after its parent, one after another along the
/// parent's flow, and finds what part of it is visible.
fn place(boxes: &mut [Node]) {
    // the rectangle each box's children are cut to
    let mut regions = vec![Rect::default(); boxes.len()];
    for i in 0..boxes.len() {
        if boxes[i].parent.is_none() {
            boxes[i].rect.x = 0;
            boxes[i].rect.y = 0;
            boxes[i].visible = boxes[i].rect;
            regions[i] = boxes[i].rect;
        }
        let rect = boxes[i].rect;
        let [left, top, _, _] = boxes[i].pad;
        let along = boxes[i].flow.axis();
        let mut cursor = [rect.x + left, rect.y + top];
        let mut next = boxes[i].first_child;
        while let Some(child) = next {
            let node = &mut boxes[child];
            match node.float {
                Some(offset) => {
                    node.rect.x = rect.x + offset.x;
                    node.rect.y = rect.y + offset.y;
                }
                None => {
                    node.rect.x = cursor[0];
                    node.rect.y = cursor[1];
                    cursor[along] += extent(node.rect, along);
                }
            }
            node.visible = node.rect.intersect(regions[i]);
            regions[child] = if node.clip { node.visible } else { regions[i] };
            next = node.next_sibling;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test::frame;
    use super::super::*;
    use crate::scene::Shape;

    const WINDOW: Size = Size {
        width: 1000,
        height: 800,
    };

    fn text(text: &str) -> Spec<'_> {
        Spec {
            text,
            width: Length::Text,
            height: Length::Text,
            ..Spec::default()
        }
    }

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn a_fill_between_two_labels_pushes_the_second_to_the_far_edge() {
        let frame = frame(WINDOW, |ui| {
            let row = Spec {
                flow: Flow::Row,
                width: Length::Fill(1),
                ..Spec::default()
            };
            ui.group(row, |ui| {
                ui.leaf(text("left"));
                ui.leaf(Spec {
                    width: Length::Fill(1),
                    ..Spec::default()
                });
                ui.leaf(text("right"));
            });
        });
        assert_eq!(frame.rect_of("right").x, 950);
        assert_eq!(frame.rect_of("left"), rect(0, 0, 40, 20));
    }

    #[test]
    fn cells_px_and_text_lengths_add_the_padding_on_their_axis() {
        let frame = frame(WINDOW, |ui| {
            ui.group(Spec::default(), |ui| {
                ui.group(
                    Spec {
                        flow: Flow::Row,
                        ..Spec::default()
                    },
                    |ui| {
                        ui.leaf(Spec {
                            width: Length::Cells(3),
                            height: Length::Cells(2),
                            pad: [1, 2, 3, 4],
                            ..text("cells")
                        });
                        ui.leaf(Spec {
                            width: Length::Px(7),
                            height: Length::Px(9),
                            pad: [1, 2, 3, 4],
                            ..text("px")
                        });
                        ui.leaf(Spec {
                            pad: [1, 2, 3, 4],
                            ..text("text")
                        });
                    },
                );
            });
        });
        assert_eq!(frame.rect_of("cells"), rect(0, 0, 34, 46));
        assert_eq!(frame.rect_of("px"), rect(34, 0, 11, 15));
        assert_eq!(frame.rect_of("text"), rect(45, 0, 44, 26));
    }

    #[test]
    fn a_column_sized_by_its_children_sums_their_heights_and_takes_the_widest() {
        let frame = frame(WINDOW, |ui| {
            ui.group(
                Spec {
                    text: "outer",
                    pad: [5, 5, 5, 5],
                    ..Spec::default()
                },
                |ui| {
                    ui.group(
                        Spec {
                            text: "middle",
                            pad: [1, 0, 1, 0],
                            ..Spec::default()
                        },
                        |ui| {
                            ui.leaf(text("a"));
                            ui.leaf(text("wide"));
                        },
                    );
                    ui.leaf(text("bb"));
                },
            );
        });
        assert_eq!(frame.rect_of("middle"), rect(5, 5, 42, 40));
        assert_eq!(frame.rect_of("a"), rect(6, 5, 10, 20));
        assert_eq!(frame.rect_of("wide"), rect(6, 25, 40, 20));
        assert_eq!(frame.rect_of("bb"), rect(5, 45, 20, 20));
        assert_eq!(frame.rect_of("outer"), rect(0, 0, 52, 70));
    }

    #[test]
    fn a_row_sized_by_its_children_sums_their_widths_and_takes_the_tallest() {
        let frame = frame(WINDOW, |ui| {
            ui.group(
                Spec {
                    text: "outer",
                    flow: Flow::Row,
                    ..Spec::default()
                },
                |ui| {
                    ui.group(
                        Spec {
                            text: "middle",
                            flow: Flow::Row,
                            ..Spec::default()
                        },
                        |ui| {
                            ui.leaf(text("a"));
                            ui.leaf(Spec {
                                height: Length::Cells(3),
                                ..text("tall")
                            });
                        },
                    );
                    ui.leaf(text("bb"));
                },
            );
        });
        assert_eq!(frame.rect_of("a"), rect(0, 0, 10, 20));
        assert_eq!(frame.rect_of("tall"), rect(10, 0, 40, 60));
        assert_eq!(frame.rect_of("middle"), rect(0, 0, 50, 60));
        assert_eq!(frame.rect_of("bb"), rect(50, 0, 20, 20));
        assert_eq!(frame.rect_of("outer"), rect(0, 0, 70, 60));
    }

    #[test]
    fn fill_children_share_what_is_left_by_weight_and_the_last_takes_the_remainder() {
        let frame = frame(WINDOW, |ui| {
            // Px adds the padding, so the column is 110 high
            // and its fills share 110 - 10 - 20 = 80
            let column = Spec {
                width: Length::Px(300),
                height: Length::Px(100),
                pad: [0, 10, 0, 0],
                ..Spec::default()
            };
            ui.group(column, |ui| {
                ui.leaf(text("fixed"));
                ui.leaf(Spec {
                    text: "one",
                    width: Length::Fill(1),
                    height: Length::Fill(1),
                    ..Spec::default()
                });
                ui.leaf(Spec {
                    text: "two",
                    width: Length::Fill(1),
                    height: Length::Fill(2),
                    ..Spec::default()
                });
            });
            let row = Spec {
                flow: Flow::Row,
                width: Length::Px(100),
                height: Length::Px(20),
                ..Spec::default()
            };
            ui.group(row, |ui| {
                for label in ["x", "y", "z"] {
                    ui.leaf(Spec {
                        text: label,
                        width: Length::Fill(1),
                        height: Length::Fill(1),
                        ..Spec::default()
                    });
                }
            });
        });
        assert_eq!(frame.rect_of("one"), rect(0, 30, 300, 26));
        assert_eq!(frame.rect_of("two"), rect(0, 56, 300, 54));
        assert_eq!(frame.rect_of("x"), rect(0, 110, 33, 20));
        assert_eq!(frame.rect_of("y"), rect(33, 110, 33, 20));
        assert_eq!(frame.rect_of("z"), rect(66, 110, 34, 20));
    }

    #[test]
    fn a_box_sized_by_its_children_fills_its_parent_when_a_child_fills() {
        let frame = frame(WINDOW, |ui| {
            ui.column(|ui| {
                ui.leaf(text("top"));
                ui.leaf(Spec {
                    text: "fill",
                    width: Length::Fill(1),
                    height: Length::Fill(1),
                    ..Spec::default()
                });
            });
            ui.leaf(text("below"));
        });
        assert_eq!(frame.rect_of("fill"), rect(0, 20, 1000, 760));
        assert_eq!(frame.rect_of("below"), rect(0, 780, 50, 20));
    }

    #[test]
    fn a_fill_child_of_a_floating_box_sized_by_its_children_is_sized_by_its_own() {
        let frame = frame(WINDOW, |ui| {
            let floating = Spec {
                float: Some(Point { x: 0, y: 0 }),
                ..Spec::default()
            };
            ui.group(floating, |ui| {
                ui.group(
                    Spec {
                        text: "fill",
                        flow: Flow::Row,
                        width: Length::Fill(1),
                        height: Length::Fill(1),
                        ..Spec::default()
                    },
                    |ui| {
                        ui.leaf(text("abc"));
                        ui.leaf(text("de"));
                    },
                );
            });
        });
        assert_eq!(frame.rect_of("fill"), rect(0, 0, 50, 20));
    }

    #[test]
    fn nested_fills_take_their_parents_inner_size_on_three_levels() {
        let frame = frame(WINDOW, |ui| {
            let outer = Spec {
                text: "outer",
                flow: Flow::Row,
                width: Length::Fill(1),
                height: Length::Fill(1),
                pad: [10, 10, 10, 10],
                ..Spec::default()
            };
            ui.group(outer, |ui| {
                ui.leaf(Spec {
                    width: Length::Px(100),
                    ..text("side")
                });
                let middle = Spec {
                    text: "middle",
                    width: Length::Fill(1),
                    height: Length::Fill(1),
                    ..Spec::default()
                };
                ui.group(middle, |ui| {
                    ui.leaf(text("top"));
                    ui.leaf(Spec {
                        text: "inner",
                        width: Length::Fill(1),
                        height: Length::Fill(1),
                        ..Spec::default()
                    });
                });
            });
        });
        assert_eq!(frame.rect_of("outer"), rect(0, 0, 1000, 800));
        assert_eq!(frame.rect_of("middle"), rect(110, 10, 880, 780));
        assert_eq!(frame.rect_of("inner"), rect(110, 30, 880, 760));
    }

    #[test]
    fn overfull_children_do_not_shrink_and_run_past_their_parent() {
        let frame = frame(WINDOW, |ui| {
            let row = Spec {
                text: "row",
                flow: Flow::Row,
                width: Length::Px(50),
                height: Length::Px(20),
                ..Spec::default()
            };
            ui.group(row, |ui| {
                ui.group(Spec::default(), |ui| {
                    ui.leaf(text("abcd"));
                    ui.leaf(text("efgh"));
                });
                ui.leaf(text("ijkl"));
                ui.leaf(Spec {
                    text: "fill",
                    width: Length::Fill(1),
                    ..Spec::default()
                });
            });
        });
        assert_eq!(frame.rect_of("efgh"), rect(0, 20, 40, 20));
        assert_eq!(frame.rect_of("ijkl"), rect(40, 0, 40, 20));
        assert_eq!(frame.rect_of("fill").width, 0);
    }

    #[test]
    fn a_clipping_parent_wraps_its_subtree_in_a_clip_and_its_children_keep_their_size() {
        let frame = frame(WINDOW, |ui| {
            let clip = Spec {
                width: Length::Px(50),
                height: Length::Px(20),
                clip: true,
                ..Spec::default()
            };
            ui.group(clip, |ui| {
                ui.group(Spec::default(), |ui| {
                    ui.leaf(text("abcdefgh"));
                });
            });
        });
        assert_eq!(frame.rect_of("abcdefgh"), rect(0, 0, 80, 20));
        let shapes = &frame.scene.shapes;
        assert!(matches!(shapes[2], Shape::Clip { rect: clip } if clip == rect(0, 0, 50, 20)));
        assert!(matches!(&shapes[3], Shape::Text { text, .. } if text == "abcdefgh"));
        assert!(matches!(shapes[4], Shape::Unclip));
    }

    #[test]
    fn a_float_takes_no_room_and_sits_at_its_offset_from_the_parent() {
        let frame = frame(WINDOW, |ui| {
            ui.leaf(text("first"));
            let group = Spec {
                text: "group",
                pad: [4, 4, 4, 4],
                ..Spec::default()
            };
            ui.group(group, |ui| {
                ui.leaf(Spec {
                    float: Some(Point { x: 100, y: 7 }),
                    ..text("float")
                });
                ui.leaf(text("after"));
            });
        });
        assert_eq!(frame.rect_of("float"), rect(100, 27, 50, 20));
        assert_eq!(frame.rect_of("after"), rect(4, 24, 50, 20));
        assert_eq!(frame.rect_of("group"), rect(0, 20, 58, 28));
    }
}
