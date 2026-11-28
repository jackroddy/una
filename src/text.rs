use std::collections::HashMap;
use std::rc::Rc;

use swash::scale::{Render, ScaleContext, Source};
use swash::{CacheKey, FontRef, GlyphId};
use unicode_width::UnicodeWidthChar;

use crate::scene::Face;

/// How many cells `text` takes.
pub fn columns(text: &str) -> usize {
    text.chars().map(char_columns).sum()
}

pub(crate) fn char_columns(character: char) -> usize {
    character.width().unwrap_or(0)
}

/// `text` cut to `max` columns, with an ellipsis where it was cut.
pub fn fit(text: &str, max: usize) -> String {
    if columns(text) <= max {
        return text.to_string();
    }
    let kept: String = within(text.chars(), max.saturating_sub(1)).collect();
    format!("{kept}…")
}

/// `text` cut to its last `max` columns, with an ellipsis where it was cut.
pub fn tail(text: &str, max: usize) -> String {
    if columns(text) <= max {
        return text.to_string();
    }
    let kept: Vec<char> = within(text.chars().rev(), max.saturating_sub(1)).collect();
    let kept: String = kept.into_iter().rev().collect();
    format!("…{kept}")
}

/// The leading `characters` that fit in `room` columns.
fn within(characters: impl Iterator<Item = char>, room: usize) -> impl Iterator<Item = char> {
    let mut used = 0;
    characters.take_while(move |&character| {
        used += char_columns(character);
        used <= room
    })
}

/// One face of the font file, in the form swash reads.
struct FaceFile {
    data: Rc<[u8]>,
    offset: u32,
    key: CacheKey,
}

impl FaceFile {
    fn new((data, index): (Rc<[u8]>, usize)) -> FaceFile {
        let font = FontRef::from_index(&data, index).unwrap();
        let (offset, key) = (font.offset, font.key);
        FaceFile { data, offset, key }
    }

    fn as_ref(&self) -> FontRef<'_> {
        FontRef {
            data: &self.data,
            offset: self.offset,
            key: self.key,
        }
    }
}

/// The regular and bold faces at one size, laid out on the regular
/// face's cells.
pub struct Font {
    regular: FaceFile,
    bold: FaceFile,
    pub px: f32,
    pub cell_width: u32,
    pub cell_height: u32,
    baseline: i32,
}

impl Font {
    /// `family` at `px` pixels, or `None` when no monospace font is installed.
    pub fn load(family: &str, px: f32) -> Option<Font> {
        let mut database = fontdb::Database::new();
        database.load_system_fonts();
        let [regular, bold] = font_files(&database, family)?;
        Some(Font::new(regular, bold, px))
    }

    fn new(regular: (Rc<[u8]>, usize), bold: (Rc<[u8]>, usize), px: f32) -> Font {
        let regular = FaceFile::new(regular);
        let font = regular.as_ref();
        let metrics = font.metrics(&[]).scale(px);
        let advance = font
            .glyph_metrics(&[])
            .scale(px)
            .advance_width(font.charmap().map('M'));
        Font {
            cell_width: advance.round().max(1.0) as u32,
            cell_height: (metrics.ascent + metrics.descent + metrics.leading)
                .round()
                .max(1.0) as u32,
            baseline: metrics.ascent.round() as i32,
            regular,
            bold: FaceFile::new(bold),
            px,
        }
    }
}

/// The bytes of the font files holding the regular and bold faces of
/// `family`, or of the first monospace font when `family` is not
/// installed, and the index of each face in its file. `None` when no
/// monospace font is installed as a file.
fn font_files(db: &fontdb::Database, family: &str) -> Option<[(Rc<[u8]>, usize); 2]> {
    let [regular, bold] = [fontdb::Weight::NORMAL, fontdb::Weight::BOLD].map(|weight| {
        let query = fontdb::Query {
            families: &[fontdb::Family::Name(family), fontdb::Family::Monospace],
            weight,
            ..Default::default()
        };
        let face = db.face(db.query(&query)?)?;
        let data = match &face.source {
            fontdb::Source::File(path) => std::fs::read(path).ok()?,
            _ => return None,
        };
        Some((Rc::from(data), face.index as usize))
    });
    Some([regular?, bold?])
}

/// The chrome and menu fonts, each at one size in pixels, the fonts
/// that stand in for characters they lack, and the state swash
/// rasterizes with.
pub struct Fonts {
    pub chrome: Font,
    pub menu: Font,
    context: ScaleContext,
    database: fontdb::Database,
    fallbacks: Vec<(fontdb::ID, FaceFile)>,

    /// The index in `fallbacks` of the font that draws each character
    /// the main font lacks, or `None` when no installed font draws it.
    fallback_for: HashMap<char, Option<usize>>,
}

/// One glyph's coverage mask, placed on its cell.
pub struct Glyph {
    pub width: u32,
    pub height: u32,

    /// Offset of the mask from the cell's top left corner, in pixels.
    pub left: i32,
    pub top: i32,

    /// One byte of coverage per pixel.
    pub coverage: Vec<u8>,
}

impl Fonts {
    /// `family` at `chrome_px` and `menu_px` pixels, or the first monospace
    /// font installed when `family` is not. `None` when there is none.
    pub fn load(family: &str, chrome_px: f32, menu_px: f32) -> Option<Fonts> {
        let mut database = fontdb::Database::new();
        database.load_system_fonts();
        let [regular, bold] = font_files(&database, family)?;
        let font = |px: f32| Font::new(regular.clone(), bold.clone(), px);
        Some(Fonts {
            chrome: font(chrome_px),
            menu: font(menu_px),
            context: ScaleContext::new(),
            database,
            fallbacks: Vec::new(),
            fallback_for: HashMap::new(),
        })
    }

    /// The font `face` is drawn in.
    pub(crate) fn font(&self, face: Face) -> &Font {
        match face {
            Face::Chrome | Face::ChromeBold | Face::Icon => &self.chrome,
            Face::Menu | Face::MenuBold => &self.menu,
        }
    }

    /// The mask of `character` in `face`, or `None` when it has no ink.
    pub fn glyph(&mut self, face: Face, character: char) -> Option<Glyph> {
        let (font, bold) = match face {
            Face::Chrome | Face::Icon => (&self.chrome, false),
            Face::ChromeBold => (&self.chrome, true),
            Face::Menu => (&self.menu, false),
            Face::MenuBold => (&self.menu, true),
        };
        let main = if bold { &font.bold } else { &font.regular }.as_ref();
        let id = main.charmap().map(character);
        let (font_ref, id, px) = if id != 0 {
            (main, id, font.px)
        } else {
            match self.fallback_for.get(&character) {
                Some(&found) => found,
                None => {
                    let found = find_fallback(
                        &self.database,
                        &mut self.context,
                        &mut self.fallbacks,
                        character,
                    );
                    self.fallback_for.insert(character, found);
                    found
                }
            }
            .map_or((main, 0, font.px), |index| {
                let fallback = self.fallbacks[index].1.as_ref();
                let id = fallback.charmap().map(character);
                let cells = char_columns(character).max(1) as u32;
                (fallback, id, fitting_px(fallback, id, font, cells))
            })
        };
        let context = &mut self.context;
        if face == Face::Icon {
            return icon(context, font_ref, id, font);
        }
        let image = render(context, font_ref, id, px)?;
        Some(Glyph {
            width: image.placement.width,
            height: image.placement.height,
            left: image.placement.left,
            top: font.baseline - image.placement.top,
            coverage: image.data,
        })
    }
}

fn render(
    context: &mut ScaleContext,
    font: FontRef,
    id: GlyphId,
    px: f32,
) -> Option<swash::scale::image::Image> {
    let mut scaler = context.builder(font).size(px).hint(true).build();
    Render::new(&[Source::Outline]).render(&mut scaler, id)
}

/// The largest size, up to the main font's, at which `id` is no wider
/// than `cells` cells of `font`.
fn fitting_px(fallback: FontRef, id: GlyphId, font: &Font, cells: u32) -> f32 {
    let advance = fallback.glyph_metrics(&[]).scale(1.0).advance_width(id);
    if advance <= 0.0 {
        return font.px;
    }
    ((cells * font.cell_width) as f32 / advance).min(font.px)
}

/// The index in `fallbacks` of an installed font that draws `character`
/// in outline, adding the font to `fallbacks` when it is new.
fn find_fallback(
    database: &fontdb::Database,
    context: &mut ScaleContext,
    fallbacks: &mut Vec<(fontdb::ID, FaceFile)>,
    character: char,
) -> Option<usize> {
    if let Some(index) =
        (fallbacks.iter()).position(|(_, file)| draws(context, file.as_ref(), character))
    {
        return Some(index);
    }
    let mut faces: Vec<&fontdb::FaceInfo> = (database.faces())
        .filter(|face| face.weight == fontdb::Weight::NORMAL && face.style == fontdb::Style::Normal)
        .collect();
    faces.sort_by_key(|face| !face.monospaced);
    let face = faces.into_iter().find(|face| {
        database
            .with_face_data(face.id, |data, index| {
                FontRef::from_index(data, index as usize)
                    .is_some_and(|font| draws(context, font, character))
            })
            .unwrap_or(false)
    })?;
    let file = database.with_face_data(face.id, |data, index| {
        FaceFile::new((Rc::from(data), index as usize))
    })?;
    fallbacks.push((face.id, file));
    Some(fallbacks.len() - 1)
}

/// Whether `font` has an outline for `character`.
//
// a font with only a colour bitmap for it, as emoji fonts have, maps the
// character but renders nothing from Source::Outline
fn draws(context: &mut ScaleContext, font: FontRef, character: char) -> bool {
    let id = font.charmap().map(character);
    id != 0 && render(context, font, id, 16.0).is_some()
}

/// The ink height every icon is drawn at, as a fraction of the font size.
//
// the height of the close and fullscreen glyphs in the Material Design
// set; the pin glyphs are taller and are drawn at this height too
const ICON_HEIGHT: f32 = 0.68;

/// The glyph `id` rasterized so its ink is no taller than
/// `ICON_HEIGHT` and centred in a cell.
fn icon(context: &mut ScaleContext, font_ref: FontRef, id: GlyphId, font: &Font) -> Option<Glyph> {
    let mut image = render(context, font_ref, id, font.px)?;
    let most = font.px * ICON_HEIGHT;
    if image.placement.height as f32 > most + 0.5 {
        let px = font.px * most / image.placement.height as f32;
        if let Some(smaller) = render(context, font_ref, id, px) {
            image = smaller;
        }
    }
    let (width, height) = (image.placement.width, image.placement.height);
    Some(Glyph {
        width,
        height,
        left: (font.cell_width as i32 - width as i32) / 2,
        top: (font.cell_height as i32 - height as i32) / 2,
        coverage: image.data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::DEFAULT_FONT;

    #[test]
    fn long_names_are_cut_with_an_ellipsis() {
        assert_eq!(fit("website-redesign", 8), "website…");
        assert_eq!(fit("nail", 8), "nail");
    }

    #[test]
    fn long_paths_keep_their_end_after_an_ellipsis() {
        assert_eq!(tail("~/projects/decade/", 10), "…s/decade/");
        assert_eq!(tail("~/", 10), "~/");
    }

    #[test]
    fn wide_characters_take_two_columns_and_combining_marks_none() {
        assert_eq!(columns("日本"), 4);
        assert_eq!(columns("e\u{301}"), 1);
        assert_eq!(columns("una"), 3);
    }

    #[test]
    fn text_is_cut_by_columns_and_a_wide_character_that_would_straddle_the_cut_goes() {
        assert_eq!(fit("日本語", 4), "日…");
        assert_eq!(fit("日本語", 6), "日本語");
        assert_eq!(tail("日本語", 4), "…語");
        assert_eq!(fit("cafe\u{301}s!", 5), "cafe\u{301}…");
    }

    #[test]
    fn a_main_font_glyph_lies_inside_its_cell_give_or_take_a_pixel() {
        let mut fonts = Fonts::load(DEFAULT_FONT, 14.0, 20.0).unwrap();
        for face in [Face::Chrome, Face::ChromeBold, Face::Menu] {
            let font = if face == Face::Menu {
                &fonts.menu
            } else {
                &fonts.chrome
            };
            let (cell_width, cell_height) = (font.cell_width as i32, font.cell_height as i32);
            for character in '!'..='~' {
                let glyph = fonts.glyph(face, character).unwrap();
                assert_eq!(glyph.coverage.len(), (glyph.width * glyph.height) as usize);
                assert!(glyph.left >= -1, "{character:?}");
                assert!(
                    glyph.left + glyph.width as i32 <= cell_width + 1,
                    "{character:?}"
                );
                assert!(glyph.top >= -1, "{character:?}");
                assert!(
                    glyph.top + glyph.height as i32 <= cell_height + 1,
                    "{character:?}"
                );
            }
        }
    }

    #[test]
    fn a_character_the_main_font_lacks_comes_from_another_font_and_fits_its_cells() {
        let mut fonts = Fonts::load(DEFAULT_FONT, 14.0, 14.0).unwrap();
        assert_eq!(fonts.chrome.regular.as_ref().charmap().map('日'), 0);
        let glyph = fonts.glyph(Face::Chrome, '日').unwrap();
        assert!(glyph.coverage.iter().any(|&value| value > 0));
        assert!(glyph.left >= -1);
        assert!(glyph.left + glyph.width as i32 <= 2 * fonts.chrome.cell_width as i32 + 1);
        assert_eq!(fonts.fallbacks.len(), 1);
        fonts.glyph(Face::ChromeBold, '本').unwrap();
        assert_eq!(fonts.fallbacks.len(), 1);
    }

    #[test]
    fn a_character_no_font_draws_is_the_main_fonts_missing_glyph_box() {
        let mut fonts = Fonts::load(DEFAULT_FONT, 14.0, 14.0).unwrap();
        let glyph = fonts.glyph(Face::Chrome, '\u{10fffd}').unwrap();
        assert!(glyph.coverage.iter().any(|&value| value > 0));
        assert_eq!(fonts.fallback_for.get(&'\u{10fffd}'), Some(&None));
    }

    #[test]
    fn a_space_has_no_ink() {
        let mut fonts = Fonts::load(DEFAULT_FONT, 14.0, 14.0).unwrap();
        let ink = fonts
            .glyph(Face::Chrome, ' ')
            .map_or(0, |glyph| glyph.coverage.len());
        assert_eq!(ink, 0);
    }

    #[test]
    fn a_bold_glyph_has_more_ink_than_a_regular_one() {
        let mut fonts = Fonts::load(DEFAULT_FONT, 14.0, 14.0).unwrap();
        let ink = |glyph: Glyph| {
            glyph
                .coverage
                .iter()
                .map(|&value| value as u32)
                .sum::<u32>()
        };
        let regular = ink(fonts.glyph(Face::Chrome, 'd').unwrap());
        let bold = ink(fonts.glyph(Face::ChromeBold, 'd').unwrap());
        assert!(bold > regular);
    }

    #[test]
    fn every_icon_is_drawn_no_taller_than_the_shared_icon_height_and_inside_its_cell() {
        let mut fonts = Fonts::load(DEFAULT_FONT, 28.0, 28.0).unwrap();
        let most = (28.0 * ICON_HEIGHT).round() as u32 + 1;
        for icon in [
            '\u{f0403}',
            '\u{f0931}',
            '\u{f0293}',
            '\u{f0156}',
            '\u{f0093}',
            '\u{f0096}',
            '\u{f0140}',
            '\u{f0142}',
        ] {
            let glyph = fonts.glyph(Face::Icon, icon).unwrap();
            assert!(glyph.height > 0 && glyph.height <= most);
            assert!(glyph.top >= 0);
        }
    }
}
