//! A column of thumbnails in a scroll box. Each pattern is made in code
//! at three sizes, and each is drawn at its own size.

use una::{Image, Length, Spec, Ui};

/// The thumbnail sizes, in pixels.
const SIZES: [(u32, u32); 3] = [(64, 40), (128, 80), (192, 120)];

/// A pattern's colour at `x`, `y` in an image `width` by `height`.
type Pattern = fn(u32, u32, u32, u32) -> [u8; 4];

const PATTERNS: [(&str, Pattern); 6] = [
    ("red to blue", |x, _, width, _| {
        let t = (x * 255 / (width - 1)) as u8;
        [255 - t, 0, t, 255]
    }),
    ("black to white", |_, y, _, height| {
        let t = (y * 255 / (height - 1)) as u8;
        [t, t, t, 255]
    }),
    ("checkerboard", |x, y, _, _| {
        let value = if (x / 8 + y / 8) % 2 == 0 { 230 } else { 40 };
        [value, value, value, 255]
    }),
    ("stripes", |x, y, _, _| {
        if (x + y) / 6 % 2 == 0 {
            [240, 200, 40, 255]
        } else {
            [30, 30, 30, 255]
        }
    }),
    ("rings", |x, y, width, height| {
        let (dx, dy) = (
            x as f64 - width as f64 / 2.0,
            y as f64 - height as f64 / 2.0,
        );
        let ring = (dx * dx + dy * dy).sqrt() as u32 / 5;
        if ring.is_multiple_of(2) {
            [40, 180, 120, 255]
        } else {
            [20, 40, 90, 255]
        }
    }),
    ("fading to clear", |x, y, width, height| {
        let across = (x * 255 / (width - 1)) as u8;
        let down = (y * 255 / (height - 1)) as u8;
        [255, down, 0, 255 - across]
    }),
];

fn main() {
    let app = una::App::new("una-images").unwrap();
    let mut thumbnails: Vec<(String, Image)> = Vec::new();
    app.run(|ui| {
        ui.set_title("images");
        if thumbnails.is_empty() {
            thumbnails = load(ui);
        }
        let spec = Spec {
            id: ui.id("thumbnails"),
            width: Length::Fill(1),
            height: Length::Fill(1),
            pad: [8; 4],
            ..Spec::default()
        };
        ui.scroll(spec, |ui| {
            for (name, image) in &thumbnails {
                ui.row(|ui| {
                    ui.image(image);
                    ui.space(Length::Px(8));
                    ui.label(name);
                });
                ui.space(Length::Px(8));
            }
        });
    });
}

fn load(ui: &mut Ui) -> Vec<(String, Image)> {
    let mut thumbnails = Vec::new();
    for (name, pattern) in PATTERNS {
        for (width, height) in SIZES {
            let pixels: Vec<u8> = (0..height)
                .flat_map(|y| (0..width).flat_map(move |x| pattern(x, y, width, height)))
                .collect();
            let image = ui.load_image(width, height, &pixels);
            thumbnails.push((format!("{name}, {width} by {height}"), image));
        }
    }
    thumbnails
}
