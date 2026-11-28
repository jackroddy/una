use una::{Length, Line, Palette, Rgba, Run, Spec};

const DOCUMENT: &str = include_str!("../README.md");

fn color(palette: &Palette, color: cmr::Color) -> Rgba {
    match color {
        cmr::Color::Black => palette.dark_background,
        cmr::Color::Red => palette.red,
        cmr::Color::Green => palette.green,
        cmr::Color::Yellow => palette.yellow,
        cmr::Color::Blue => palette.accent,
        cmr::Color::Magenta => palette.magenta,
        cmr::Color::Cyan => palette.cyan,
        cmr::Color::Gray | cmr::Color::DarkGray => palette.muted,
        cmr::Color::LightRed => palette.light_red,
        cmr::Color::LightGreen => palette.light_green,
        cmr::Color::LightYellow => palette.light_yellow,
        cmr::Color::LightBlue | cmr::Color::LightMagenta | cmr::Color::LightCyan => {
            palette.light_foreground
        }
        cmr::Color::White => palette.light_foreground,
    }
}

fn run<'a>(palette: &Palette, (text, style): &'a cmr::Piece) -> Run<'a> {
    let fg = match style.fg {
        Some(fg) => color(palette, fg),
        None if style.dim => palette.muted,
        None => palette.foreground,
    };
    Run {
        text,
        color: fg,
        bold: style.bold,
        underline: style.underline,
        fill: (style.fg == Some(cmr::Color::Cyan)).then_some(palette.raised_background),
    }
}

fn main() {
    let app = una::App::new("markdown").unwrap();
    let document = cmr::parse(DOCUMENT);
    let mut page: Option<(usize, cmr::Page)> = None;
    app.run(|ui| {
        let window = Spec {
            width: Length::Fill(1),
            height: Length::Fill(1),
            pad: [8; 4],
            ..Spec::default()
        };
        ui.group(window, |ui| {
            let id = ui.id("document");
            let width = ui.text_columns(id).unwrap_or(80).max(1);
            if page.as_ref().is_none_or(|(laid_out, _)| *laid_out != width) {
                let format = cmr::Format::builder().width(width).build();
                page = Some((width, document.render_with(format)));
            }
            let rows = page.as_ref().unwrap().1.rows();
            let palette = ui.palette().clone();
            let runs: Vec<Vec<Run>> = (rows.iter())
                .map(|row| {
                    row.pieces
                        .iter()
                        .map(|piece| run(&palette, piece))
                        .collect()
                })
                .collect();
            let lines: Vec<Line> = runs.iter().map(|runs| Line { runs }).collect();
            ui.text(id, &lines, Length::Fill(1));
        });
    });
}
