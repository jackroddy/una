/// The row height, in pixels, that chrome sizes given to `scaled` are
/// given at.
const MOCKUP_ROW: i32 = 18;

/// `px`, a length given at `MOCKUP_ROW` rows, scaled to `cell_height`.
pub fn scaled(px: i32, cell_height: i32) -> i32 {
    (px * cell_height + MOCKUP_ROW / 2) / MOCKUP_ROW
}

/// A position in pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

/// A width and height in pixels.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Size {
    pub width: i32,
    pub height: i32,
}

/// A rectangle of whole cells on the grid.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct CellRect {
    pub column: u32,
    pub row: u32,
    pub columns: u32,
    pub rows: u32,
}

impl CellRect {
    pub const EMPTY: CellRect = CellRect {
        column: 0,
        row: 0,
        columns: 0,
        rows: 0,
    };

    pub fn contains(&self, column: u32, row: u32) -> bool {
        column >= self.column
            && column < self.column + self.columns
            && row >= self.row
            && row < self.row + self.rows
    }

    /// The centre, in half cells, so it is always whole.
    pub fn center(&self) -> (i64, i64) {
        (
            (self.column * 2 + self.columns) as i64,
            (self.row * 2 + self.rows) as i64,
        )
    }

    /// The cells one in from every side, or `EMPTY` when that leaves none.
    pub fn inner(&self) -> CellRect {
        if self.columns < 3 || self.rows < 3 {
            return CellRect::EMPTY;
        }
        CellRect {
            column: self.column + 1,
            row: self.row + 1,
            columns: self.columns - 2,
            rows: self.rows - 2,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.columns == 0 || self.rows == 0
    }
}

/// A rectangle in pixels.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl Rect {
    pub fn right(&self) -> i32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> i32 {
        self.y + self.height
    }

    pub fn contains(&self, x: f64, y: f64) -> bool {
        x >= self.x as f64
            && x < self.right() as f64
            && y >= self.y as f64
            && y < self.bottom() as f64
    }

    /// The part both rectangles cover, or an empty rectangle.
    pub fn intersect(&self, other: Rect) -> Rect {
        let x = self.x.max(other.x);
        let y = self.y.max(other.y);
        let right = self.right().min(other.right());
        let bottom = self.bottom().min(other.bottom());
        if right <= x || bottom <= y {
            return Rect::default();
        }
        Rect {
            x,
            y,
            width: right - x,
            height: bottom - y,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.width <= 0 || self.height <= 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    #[test]
    fn two_overlapping_rects_intersect_in_the_part_both_cover() {
        let a = rect(0, 0, 10, 10);
        let b = rect(5, 6, 10, 10);
        assert_eq!(a.intersect(b), rect(5, 6, 5, 4));
        assert_eq!(b.intersect(a), rect(5, 6, 5, 4));
    }

    #[test]
    fn rects_that_only_touch_intersect_in_an_empty_rect() {
        let a = rect(0, 0, 10, 10);
        assert!(a.intersect(rect(10, 0, 5, 5)).is_empty());
        assert!(a.intersect(rect(20, 20, 5, 5)).is_empty());
    }

    #[test]
    fn a_rect_contains_its_top_left_edge_but_not_its_bottom_right() {
        let a = rect(2, 3, 4, 5);
        assert!(a.contains(2.0, 3.0));
        assert!(a.contains(5.9, 7.9));
        assert!(!a.contains(6.0, 3.0));
        assert!(!a.contains(2.0, 8.0));
    }
}
