use super::{Align, Metrics, Node, Tree};
use crate::grid::Rect;
use crate::scene::{Filter, Scene, Shape};
use crate::text::{columns, fit};
use crate::theme::Rgba;

const CLEAR: Rgba = [0.0; 4];

/// The shapes of every layer, lowest first, each in build order. Each
/// box's `Ui::draw` callback runs here and is spent.
pub(super) fn draw(tree: &mut Tree, metrics: Metrics) -> Scene {
    let mut scene = Scene::new(metrics.cell);
    for &root in tree.roots.iter().flatten() {
        draw_box(&mut tree.boxes, root, metrics, &mut scene);
    }
    scene
}

fn draw_box(boxes: &mut [Node], i: usize, metrics: Metrics, scene: &mut Scene) {
    let node = &boxes[i];
    let (rect, clip) = (node.rect, node.clip);
    if clip {
        scene.shapes.push(Shape::Clip { rect });
    }
    let look = node.look;
    if node.radius != 0 && (look.fill.is_some() || look.border.is_some()) {
        scene.rounded(
            rect.x,
            rect.y,
            (rect.width, rect.height),
            node.radius,
            look.fill.unwrap_or(CLEAR),
            look.border.unwrap_or(CLEAR),
        );
    } else {
        if let Some(fill) = look.fill {
            scene.rect(rect.x, rect.y, rect.width, rect.height, fill);
        }
        if let Some(border) = look.border {
            scene.box_lines(rect.x, rect.y, rect.width, rect.height, border);
        }
    }
    if let Some(placement) = node.surface.as_ref().and_then(|shown| shown.placement) {
        scene.shapes.push(Shape::Hole {
            rect: placement.hole,
        });
    }
    if let Some((image, size)) = node.image {
        scene.shapes.push(Shape::Image {
            image,
            source: Rect {
                x: 0,
                y: 0,
                width: size.width,
                height: size.height,
            },
            rect,
            filter: Filter::Nearest,
        });
    }
    draw_text(node, metrics, scene);
    if let Some(draw) = boxes[i].draw.take() {
        scene.shapes.push(Shape::Clip { rect });
        draw(scene, rect);
        scene.shapes.push(Shape::Unclip);
    }
    let mut child = boxes[i].first_child;
    while let Some(next) = child {
        draw_box(boxes, next, metrics, scene);
        child = boxes[next].next_sibling;
    }
    if clip {
        scene.shapes.push(Shape::Unclip);
    }
}

fn draw_text(node: &Node, metrics: Metrics, scene: &mut Scene) {
    let cell_width = metrics.cell(node.face).width.max(1);
    let [left, top, right, _] = node.pad;
    let inner = node.rect.width - left - right;
    let room = (inner / cell_width).max(0) as usize;
    if node.text.is_empty() || room == 0 {
        return;
    }
    let text = fit(&node.text, room);
    let spare = inner - columns(&text) as i32 * cell_width;
    let offset = match node.align {
        Align::Start => 0,
        Align::Center => spare / 2,
        Align::End => spare,
    };
    let (x, y) = (node.rect.x + left + offset, node.rect.y + top);
    let color = node.look.text.unwrap_or(CLEAR);
    scene.text_px(x, y, &text, node.face, color);
}
