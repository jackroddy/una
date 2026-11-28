//! A pane the app draws itself: a checkerboard of single pixels in a
//! magenta frame. Drag to pan, use the wheel to zoom, and double click to
//! reset.
//!
//! `canvas --verify capture.ppm` reads a capture written by `grim -t ppm`
//! and reports each pixel of the checkerboard that is not exact.

use una::{Buffer, Format, Length, Spec, Surface};

const MAGENTA: [u8; 3] = [255, 0, 255];
const WHITE: [u8; 3] = [255, 255, 255];
const BLACK: [u8; 3] = [0, 0, 0];

/// The padding around the pane, in pixels. At a scale of 1.25 a pane
/// starts on a multiple of 5 pixels, so it starts on pixel 20.
const PAD: i32 = 17;

/// The shortest run of magenta pixels taken as the frame's top edge.
const LEAST_EDGE: usize = 16;

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if let [_, flag, path] = &args[..]
        && flag == "--verify"
    {
        std::process::exit(verify(path));
    }

    let app = una::App::new("una-canvas").unwrap();
    let mut canvas = Surface::new();

    // the buffer pixel at the pane's top left corner, and the window
    // pixels per buffer pixel
    let mut pan = (0.0, 0.0);
    let mut zoom = 1.0;
    app.run(|ui| {
        ui.set_title("canvas: drag to pan, wheel or pinch to zoom, double click to reset");
        let spec = Spec {
            width: Length::Fill(1),
            height: Length::Fill(1),
            pad: [PAD; 4],
            ..Spec::default()
        };
        ui.group(spec, |ui| {
            let pane = ui.surface(&mut canvas);
            let signal = pane.signal;
            if signal.double_clicked {
                (pan, zoom) = ((0.0, 0.0), 1.0);
            }
            pan.0 -= signal.dragged.0 / zoom;
            pan.1 -= signal.dragged.1 / zoom;
            let wheel = (signal.at)
                .filter(|_| signal.scrolled.1 != 0.0)
                .map(|at| (1.25f64.powf(-signal.scrolled.1), at));
            let pinch = (signal.pinched).map(|pinch| (pinch.scale, pinch.at));
            if let Some((factor, (x, y))) = pinch.or(wheel) {
                let under = (pan.0 + x / zoom, pan.1 + y / zoom);
                zoom = (zoom * factor).clamp(0.25, 16.0);
                pan = (under.0 - x / zoom, under.1 - y / zoom);
            }

            // a pan of whole window pixels keeps a zoom of 1 exact
            let snap = |at: f64| (at * zoom).round() / zoom;
            let (width, height) = (pane.size.0 as f64, pane.size.1 as f64);
            canvas.view(snap(pan.0), snap(pan.1), width / zoom, height / zoom);
            if pane.resized && pane.size.0 > 0 && pane.size.1 > 0 {
                canvas.present(checkerboard(pane.size.0, pane.size.1));
            }
        });
    });
}

/// Single pixels of white and black, white where x + y is even, inside a
/// frame of magenta one pixel wide.
fn checkerboard(width: u32, height: u32) -> Buffer {
    let mut buffer = Buffer::new(width, height, Format::Rgba);
    let stride = buffer.stride();
    let pixels = buffer.pixels();
    for y in 0..height {
        for x in 0..width {
            let rgb = expected(x, y, width, height);
            let at = y as usize * stride + x as usize * 4;
            pixels[at..at + 4].copy_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    buffer
}

fn expected(x: u32, y: u32, width: u32, height: u32) -> [u8; 3] {
    if x == 0 || y == 0 || x == width - 1 || y == height - 1 {
        MAGENTA
    } else if (x + y).is_multiple_of(2) {
        WHITE
    } else {
        BLACK
    }
}

/// Finds the frame in a capture and checks every pixel inside it. Returns
/// the exit code: 0 when every pixel is exact.
fn verify(path: &str) -> i32 {
    let bytes = std::fs::read(path).unwrap_or_else(|error| panic!("cannot read {path}: {error}"));
    let Some(capture) = Capture::parse(&bytes) else {
        eprintln!("{path} is not a binary PPM with 8-bit channels");
        return 2;
    };
    let Some((left, top, width, height)) = capture.frame() else {
        eprintln!("no magenta frame in {path}");
        return 1;
    };
    println!("frame at ({left}, {top}), {width} by {height} pixels");

    // a frame whose top or left edge is cut off is found from its bottom
    // edge, or from the top edge's second pixel, and is one row high
    if width < 3 || height < 3 {
        println!("the frame is not whole: its top or left edge is missing");
        return 1;
    }
    let column = |x: usize| (0..height).all(|y| capture.pixel(left + x, top + y) == MAGENTA);
    let row = |y: usize| (0..width).all(|x| capture.pixel(left + x, top + y) == MAGENTA);
    let edges = [
        (!column(width - 1), "right edge is missing"),
        (column(width - 2), "right edge is doubled"),
        (!row(height - 1), "bottom edge is missing"),
        (row(height - 2), "bottom edge is doubled"),
    ];
    for (_, problem) in edges.iter().filter(|(found, _)| *found) {
        println!("the frame's {problem}");
    }
    let mut wrong = Vec::new();
    for y in 0..height {
        for x in 0..width {
            let found = capture.pixel(left + x, top + y);
            if found != expected(x as u32, y as u32, width as u32, height as u32) {
                wrong.push((left + x, top + y, found));
            }
        }
    }
    for (x, y, found) in wrong.iter().take(10) {
        println!("pixel ({x}, {y}) is {found:?}");
    }
    if wrong.is_empty() && edges.iter().all(|(found, _)| !found) {
        println!("every pixel of the checkerboard is exact");
        0
    } else {
        println!("{} pixels are not exact", wrong.len());
        1
    }
}

/// An image read from a binary PPM.
struct Capture<'a> {
    width: usize,
    height: usize,
    rgb: &'a [u8],
}

impl Capture<'_> {
    /// Reads the header `P6 <width> <height> 255` and one whitespace byte,
    /// then the pixels.
    fn parse(bytes: &[u8]) -> Option<Capture<'_>> {
        let mut fields = Vec::new();
        let mut at = 0;
        while fields.len() < 4 {
            while bytes.get(at)?.is_ascii_whitespace() {
                at += 1;
            }
            if bytes[at] == b'#' {
                while *bytes.get(at)? != b'\n' {
                    at += 1;
                }
                continue;
            }
            let start = at;
            while !bytes.get(at)?.is_ascii_whitespace() {
                at += 1;
            }
            fields.push(std::str::from_utf8(&bytes[start..at]).ok()?);
        }
        let [magic, width, height, max] = fields[..] else {
            return None;
        };
        let (width, height): (usize, usize) = (width.parse().ok()?, height.parse().ok()?);
        if magic != "P6" || max != "255" {
            return None;
        }
        let rgb = bytes.get(at + 1..at + 1 + width * height * 3)?;
        Some(Capture { width, height, rgb })
    }

    fn pixel(&self, x: usize, y: usize) -> [u8; 3] {
        let at = (y * self.width + x) * 3;
        [self.rgb[at], self.rgb[at + 1], self.rgb[at + 2]]
    }

    /// The left, top, width and height of the magenta frame: the first
    /// long run of magenta along a row is its top edge, and the magenta
    /// below that run's first pixel is its left edge.
    fn frame(&self) -> Option<(usize, usize, usize, usize)> {
        for top in 0..self.height {
            let mut x = 0;
            while x < self.width {
                let start = x;
                while x < self.width && self.pixel(x, top) == MAGENTA {
                    x += 1;
                }
                if x - start >= LEAST_EDGE {
                    let height = (top..self.height)
                        .take_while(|&y| self.pixel(start, y) == MAGENTA)
                        .count();
                    return Some((start, top, x - start, height));
                }
                x += 1;
            }
        }
        None
    }
}
