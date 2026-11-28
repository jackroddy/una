use crate::grid::{CellRect, Point, Rect, Size, scaled};
use crate::theme::Rgba;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default, Debug)]
pub enum Face {
    #[default]
    Chrome,
    ChromeBold,
    Menu,
    MenuBold,

    /// A single chrome glyph, sized to the height every icon shares and
    /// centred in one chrome cell.
    Icon,
}

pub enum Shape {
    Rect {
        rect: Rect,
        color: Rgba,
    },
    Rounded {
        rect: Rect,
        radius: i32,
        fill: Rgba,
        border: Rgba,
        border_width: i32,
    },
    Text {
        at: Point,
        text: String,
        face: Face,
        color: Rgba,
    },
    Image {
        image: ImageId,

        /// The part of the image drawn, in the image's pixels.
        source: Rect,
        rect: Rect,
        filter: Filter,
    },

    /// A stroke `width` pixels wide through the centres of the pixels
    /// `from` and `to`, with square ends that cover both.
    Line {
        from: Point,
        to: Point,
        width: i32,
        color: Rgba,
    },

    /// A rectangle shaded between the colours at its top left, top right,
    /// bottom left and bottom right corners.
    Gradient {
        rect: Rect,
        corners: [Rgba; 4],
    },

    /// Clears to transparent, so a pane's surface shows through.
    Hole {
        rect: Rect,
    },

    /// Limits every shape up to the matching `Unclip` to `rect`.
    Clip {
        rect: Rect,
    },
    Unclip,
}

/// An image the painter holds, from `Painter::image` or `Ui::load_image`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub struct ImageId(pub(crate) u32);

/// How an image is sampled when it is drawn at a size other than its own.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Filter {
    Nearest,
    Linear,
}

pub struct Scene {
    cell_width: i32,
    cell_height: i32,
    pub shapes: Vec<Shape>,
}

impl Scene {
    pub fn new(cell: Size) -> Scene {
        Scene {
            cell_width: cell.width,
            cell_height: cell.height,
            shapes: Vec::new(),
        }
    }

    pub fn cell(&self) -> (i32, i32) {
        (self.cell_width, self.cell_height)
    }

    /// `px`, a length given at `MOCKUP_ROW` rows, scaled to the cell height.
    pub fn scaled(&self, px: i32) -> i32 {
        scaled(px, self.cell_height)
    }

    pub fn line_width(&self) -> i32 {
        (self.cell_width / 8).max(1)
    }

    pub fn rect(&mut self, x: i32, y: i32, width: i32, height: i32, color: Rgba) {
        if width > 0 && height > 0 {
            self.shapes.push(Shape::Rect {
                rect: Rect {
                    x,
                    y,
                    width,
                    height,
                },
                color,
            });
        }
    }

    pub fn rounded(
        &mut self,
        x: i32,
        y: i32,
        (width, height): (i32, i32),
        radius: i32,
        fill: Rgba,
        border: Rgba,
    ) {
        self.shapes.push(Shape::Rounded {
            rect: Rect {
                x,
                y,
                width,
                height,
            },
            radius,
            fill,
            border,
            border_width: self.line_width(),
        });
    }

    pub fn text_px(&mut self, x: i32, y: i32, text: &str, face: Face, color: Rgba) {
        if !text.is_empty() {
            self.shapes.push(Shape::Text {
                at: Point { x, y },
                text: text.to_string(),
                face,
                color,
            });
        }
    }

    pub fn fill(&mut self, rect: CellRect, color: Rgba) {
        let (x, y) = self.px(rect.column, rect.row);
        let (width, height) = self.px(rect.columns, rect.rows);
        self.rect(x, y, width, height, color);
    }

    pub fn text(&mut self, column: u32, row: u32, text: &str, color: Rgba) {
        let (x, y) = self.px(column, row);
        self.text_px(x, y, text, Face::Chrome, color);
    }

    pub fn icon(&mut self, column: u32, row: u32, icon: char, color: Rgba) {
        let (x, y) = self.px(column, row);
        self.text_px(x, y, &icon.to_string(), Face::Icon, color);
    }

    /// A box one stroke wide inside `rect`, `inset` pixels in from its
    /// left, top, right and bottom sides.
    pub fn outline(&mut self, rect: CellRect, inset: [i32; 4], color: Rgba) {
        if rect.columns < 2 || rect.rows < 2 {
            return;
        }
        let [left, top, right, bottom] = inset;
        let (x, y) = self.px(rect.column, rect.row);
        let (width, height) = self.px(rect.columns, rect.rows);
        self.box_lines(
            x + left,
            y + top,
            width - left - right,
            height - top - bottom,
            color,
        );
    }

    pub fn frame(&mut self, rect: CellRect, color: Rgba) {
        let (x, y) = self.px(rect.column, rect.row);
        let (width, height) = self.px(rect.columns, rect.rows);
        self.box_lines(x, y, width, height, color);
    }

    /// A line one stroke wide down the right edge of `rect`.
    pub fn right_edge(&mut self, rect: CellRect, color: Rgba) {
        let (x, y) = self.px(rect.column + rect.columns, rect.row);
        let (_, height) = self.px(0, rect.rows);
        let line = self.line_width();
        self.rect(x - line, y, line, height, color);
    }

    pub fn box_lines(&mut self, x: i32, y: i32, width: i32, height: i32, color: Rgba) {
        let line = self.line_width();
        self.rect(x, y, width, line, color);
        self.rect(x, y + height - line, width, line, color);
        self.rect(x, y, line, height, color);
        self.rect(x + width - line, y, line, height, color);
    }

    pub fn px(&self, column: u32, row: u32) -> (i32, i32) {
        (
            column as i32 * self.cell_width,
            row as i32 * self.cell_height,
        )
    }
}
