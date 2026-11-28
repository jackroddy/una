use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::input::{Chord, Modifier};

pub type Rgba = [f32; 4];

pub const SHADOW: Rgba = [0.0, 0.0, 0.0, 0.4];

/// The colours chrome is drawn in: an Omarchy theme's keys, under its
/// names, and shades blended from them.
#[derive(Clone, PartialEq, Debug)]
pub struct Palette {
    pub accent: Rgba,
    pub selection: Rgba,
    pub muted: Rgba,
    pub background: Rgba,
    pub dark_background: Rgba,
    pub lighter_background: Rgba,
    pub foreground: Rgba,
    pub light_foreground: Rgba,
    pub red: Rgba,
    pub yellow: Rgba,
    pub green: Rgba,
    pub cyan: Rgba,
    pub magenta: Rgba,
    pub faded_foreground: Rgba,
    pub raised_background: Rgba,
    pub border: Rgba,
    pub light_red: Rgba,
    pub light_yellow: Rgba,
    pub light_green: Rgba,
    pub mid_red: Rgba,
    pub mid_yellow: Rgba,
    pub mid_green: Rgba,
    pub dark_red: Rgba,
    pub dark_yellow: Rgba,
    pub dark_green: Rgba,
}

impl Palette {
    /// The palette of an Omarchy `colors.toml`, with a fixed colour for
    /// each key the text lacks or does not parse.
    pub fn from_theme(text: &str) -> Palette {
        let table: toml::Table = text.parse().unwrap_or_default();
        let key = |name: &str, fallback: u32| {
            table
                .get(name)
                .and_then(toml::Value::as_str)
                .and_then(parse_hex)
                .unwrap_or(hex(fallback))
        };
        let background = key("background", 0x1F1A24);
        let lighter_background = key("lighter_background", 0x2B2436);
        let foreground = key("foreground", 0xE7DDC8);
        let selection = key("selection", 0x37344A);
        let muted = key("muted", 0x6D6977);
        let red = key("red", 0xC26A7A);
        let yellow = key("yellow", 0xDA915C);
        let green = key("green", 0x69A676);
        Palette {
            accent: key("accent", 0xDA745B),
            selection,
            muted,
            background,
            dark_background: key("dark_background", 0x17121A),
            lighter_background,
            foreground,
            light_foreground: key("light_foreground", 0x8B8797),
            red,
            yellow,
            green,
            cyan: key("cyan", 0x57ABAD),
            magenta: key("magenta", 0xA26DC9),
            faded_foreground: mix(foreground, background, 0.15),
            raised_background: mix(background, lighter_background, 0.15),
            border: mix(selection, muted, 1.0 / 3.0),
            light_red: mix(red, foreground, 0.45),
            light_yellow: mix(yellow, foreground, 0.45),
            light_green: mix(green, foreground, 0.45),
            mid_red: mix(background, red, 0.28),
            mid_yellow: mix(background, yellow, 0.28),
            mid_green: mix(background, green, 0.28),
            dark_red: mix(background, red, 0.15),
            dark_yellow: mix(background, yellow, 0.15),
            dark_green: mix(background, green, 0.15),
        }
    }
}

impl Default for Palette {
    fn default() -> Palette {
        Palette::from_theme("")
    }
}

/// The palette in force, and the Omarchy theme file it was read from.
pub struct Theme {
    pub palette: Palette,
    path: Option<PathBuf>,

    /// The theme file's modification time when it was last read, or
    /// `None` when there was no file.
    modified: Option<SystemTime>,
}

impl Theme {
    /// Reads the Omarchy theme, or uses the built-in colours when there is none.
    pub fn load() -> Theme {
        Theme::from_file(omarchy_colors())
    }

    fn from_file(path: Option<PathBuf>) -> Theme {
        let mut theme = Theme {
            palette: Palette::default(),
            path,
            modified: None,
        };
        theme.refresh();
        theme
    }

    /// Reads the file again if it changed. Returns true when the palette changed.
    pub fn refresh(&mut self) -> bool {
        let Some(path) = &self.path else {
            return false;
        };
        let modified = std::fs::metadata(path)
            .and_then(|file| file.modified())
            .ok();
        if modified == self.modified {
            return false;
        }
        self.modified = modified;
        let text = std::fs::read_to_string(path).unwrap_or_default();
        let palette = Palette::from_theme(&text);
        if palette == self.palette {
            return false;
        }
        self.palette = palette;
        true
    }
}

/// The path of the current Omarchy theme's `colors.toml`.
fn omarchy_colors() -> Option<PathBuf> {
    Some(xdg_home("XDG_STATE_HOME", ".local/state")?.join("omarchy/current/theme/colors.toml"))
}

/// The directory `variable` names, or `fallback` under the home directory
/// when it is unset or not absolute.
pub(crate) fn xdg_home(variable: &str, fallback: &str) -> Option<PathBuf> {
    match std::env::var_os(variable).map(PathBuf::from) {
        Some(path) if path.is_absolute() => Some(path),
        _ => Some(PathBuf::from(std::env::var_os("HOME")?).join(fallback)),
    }
}

pub(crate) const DEFAULT_FONT: &str = "JetBrainsMono Nerd Font";

/// The font, sizes and keys every una app shares, from `una/una.toml`
/// in the user's config directory.
#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    pub font: String,

    /// The main face's size in pixels at a scale of 1.
    pub size: f32,

    /// The size of the face the large overlays use, in pixels at a scale of 1.
    pub large_size: f32,

    /// The key held to show a pane's bar and to drag a pane.
    pub pane_modifier: Modifier,

    /// A command's id and the chord the user gave it.
    pub keys: Vec<(String, Chord)>,
    path: Option<PathBuf>,

    /// The file's modification time when it was last read, or `None`
    /// when there was no file.
    modified: Option<SystemTime>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            font: DEFAULT_FONT.to_string(),
            size: 14.0,
            large_size: 20.0,
            pane_modifier: Modifier::Ctrl,
            keys: Vec::new(),
            path: None,
            modified: None,
        }
    }
}

impl Settings {
    /// Reads the settings file, or uses the defaults when there is none.
    pub fn load() -> Settings {
        Settings::from_file(
            xdg_home("XDG_CONFIG_HOME", ".config").map(|config| config.join("una/una.toml")),
        )
    }

    fn from_file(path: Option<PathBuf>) -> Settings {
        let mut settings = Settings {
            path,
            ..Settings::default()
        };
        settings.refresh();
        settings
    }

    /// Reads the file again if it changed. Returns true when a setting changed.
    pub fn refresh(&mut self) -> bool {
        let Some(path) = self.path.clone() else {
            return false;
        };
        let modified = std::fs::metadata(&path)
            .and_then(|file| file.modified())
            .ok();
        if modified == self.modified {
            return false;
        }
        self.modified = modified;
        let text = std::fs::read_to_string(&path).unwrap_or_default();
        let mut settings = match Settings::parse(&text, &path) {
            Ok(settings) => settings,
            Err(error) => {
                eprintln!("una: {}: {error}", path.display());
                return false;
            }
        };
        settings.path = self.path.clone();
        settings.modified = self.modified;
        let changed = settings != *self;
        *self = settings;
        changed
    }

    /// The settings `text` gives, with the default for each key it lacks.
    /// A key with a value of the wrong kind is reported on standard error
    /// and keeps its default.
    fn parse(text: &str, path: &Path) -> Result<Settings, toml::de::Error> {
        let table: toml::Table = text.parse()?;
        let mut settings = Settings::default();
        let wrong =
            |key: &str| eprintln!("una: {}: {key} has a value una cannot use", path.display());
        for (key, value) in &table {
            match key.as_str() {
                "font" => match value.as_str() {
                    Some(font) => settings.font = font.to_string(),
                    None => wrong(key),
                },
                "size" => match number(value) {
                    Some(size) => settings.size = size,
                    None => wrong(key),
                },
                "large_size" => match number(value) {
                    Some(size) => settings.large_size = size,
                    None => wrong(key),
                },
                "pane_modifier" => match value.as_str().and_then(parse_modifier) {
                    Some(modifier) => settings.pane_modifier = modifier,
                    None => wrong(key),
                },
                "keys" => match value.as_table() {
                    Some(keys) => parse_keys(keys, "", path, &mut settings.keys),
                    None => wrong(key),
                },
                _ => eprintln!("una: {}: {key} is not a setting", path.display()),
            }
        }
        Ok(settings)
    }
}

/// A positive number, written with or without a fraction.
fn number(value: &toml::Value) -> Option<f32> {
    let number = match value {
        toml::Value::Integer(number) => *number as f32,
        toml::Value::Float(number) => *number as f32,
        _ => return None,
    };
    (number > 0.0).then_some(number)
}

fn parse_modifier(name: &str) -> Option<Modifier> {
    match name.to_lowercase().as_str() {
        "ctrl" => Some(Modifier::Ctrl),
        "alt" => Some(Modifier::Alt),
        "super" => Some(Modifier::Logo),
        "shift" => Some(Modifier::Shift),
        _ => None,
    }
}

/// Adds each command id in `keys` with its chord to `parsed`, leaving out
/// and reporting those that do not parse. A table nested in `keys` adds
/// its own name and a dot before the ids in it.
fn parse_keys(keys: &toml::Table, prefix: &str, path: &Path, parsed: &mut Vec<(String, Chord)>) {
    for (name, value) in keys {
        let id = format!("{prefix}{name}");
        if let Some(table) = value.as_table() {
            parse_keys(table, &format!("{id}."), path, parsed);
            continue;
        }
        match value.as_str().and_then(Chord::parse) {
            Some(chord) => parsed.push((id, chord)),
            None => eprintln!(
                "una: {}: the chord for {id:?} is not a chord",
                path.display()
            ),
        }
    }
}

/// The colour `t` of the way from `from` to `to`, for `t` from 0 to 1.
pub fn mix(from: Rgba, to: Rgba, t: f32) -> Rgba {
    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t)
}

fn hex(rgb: u32) -> Rgba {
    [
        ((rgb >> 16) & 0xff) as f32 / 255.0,
        ((rgb >> 8) & 0xff) as f32 / 255.0,
        (rgb & 0xff) as f32 / 255.0,
        1.0,
    ]
}

fn parse_hex(text: &str) -> Option<Rgba> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(digits, 16).ok().map(hex)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_theme_key_replaces_its_fixed_colour_and_the_shades_blended_from_it() {
        let palette = Palette::from_theme("mode = \"dark\"\n# a comment\nred = \"#FF0000\"\n");
        let fixed = Palette::from_theme("");
        assert_eq!(palette.red, [1.0, 0.0, 0.0, 1.0]);
        assert_eq!(palette.light_red, mix(palette.red, fixed.foreground, 0.45));
        assert_eq!(palette.dark_red, mix(fixed.background, palette.red, 0.15));
        assert_eq!(palette.green, fixed.green);
    }

    #[test]
    fn a_key_that_is_not_a_six_digit_hex_colour_keeps_its_fixed_colour() {
        let palette = Palette::from_theme("red = \"FF0000\"\ngreen = \"#F00\"\ncyan = 3\n");
        let fixed = Palette::from_theme("");
        assert_eq!(palette.red, fixed.red);
        assert_eq!(palette.green, fixed.green);
        assert_eq!(palette.cyan, fixed.cyan);
    }

    #[test]
    fn text_that_is_not_toml_gives_the_fixed_palette() {
        assert_eq!(Palette::from_theme("red = "), Palette::from_theme(""));
    }

    fn scratch_file(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("una-theme-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(name)
    }

    fn write(path: &PathBuf, text: &str, seconds: u64) {
        std::fs::write(path, text).unwrap();
        let file = std::fs::File::options().write(true).open(path).unwrap();
        let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(seconds);
        file.set_modified(time).unwrap();
    }

    #[test]
    fn a_theme_with_no_file_has_the_built_in_palette_and_never_changes() {
        let mut theme = Theme::from_file(Some(scratch_file("missing.toml")));
        assert_eq!(theme.palette, Palette::default());
        assert!(!theme.refresh());
        let mut theme = Theme::from_file(None);
        assert!(!theme.refresh());
    }

    #[test]
    fn a_theme_reads_its_file_at_start() {
        let path = scratch_file("start.toml");
        write(&path, "red = \"#FF0000\"\n", 1_000);
        let theme = Theme::from_file(Some(path));
        assert_eq!(theme.palette.red, [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn refresh_reads_a_changed_file_and_reports_only_a_changed_palette() {
        let path = scratch_file("changed.toml");
        write(&path, "red = \"#FF0000\"\n", 1_000);
        let mut theme = Theme::from_file(Some(path.clone()));
        assert!(!theme.refresh());
        write(&path, "red = \"#00FF00\"\n", 2_000);
        assert!(theme.refresh());
        assert_eq!(theme.palette.red, [0.0, 1.0, 0.0, 1.0]);
        write(&path, "red = \"#00FF00\"\n# touched\n", 3_000);
        assert!(!theme.refresh());
        std::fs::remove_file(&path).unwrap();
        assert!(theme.refresh());
        assert_eq!(theme.palette, Palette::default());
    }

    fn parsed(text: &str) -> Settings {
        Settings::parse(text, Path::new("una.toml")).unwrap()
    }

    #[test]
    fn settings_with_no_file_are_the_defaults() {
        let settings = Settings::from_file(Some(scratch_file("no-settings.toml")));
        assert_eq!(settings.font, "JetBrainsMono Nerd Font");
        assert_eq!((settings.size, settings.large_size), (14.0, 20.0));
        assert_eq!(settings.pane_modifier, Modifier::Ctrl);
        assert!(settings.keys.is_empty());
        assert_eq!(parsed(""), Settings::default());
    }

    #[test]
    fn each_setting_is_read_from_its_key() {
        let settings = parsed(
            "font = \"Iosevka\"\nsize = 13.5\nlarge_size = 18\npane_modifier = \"Super\"\n\n[keys]\npalette.open = \"ctrl+shift+p\"\n",
        );
        assert_eq!(settings.font, "Iosevka");
        assert_eq!((settings.size, settings.large_size), (13.5, 18.0));
        assert_eq!(settings.pane_modifier, Modifier::Logo);
        let palette = Chord::parse("ctrl+shift+p").unwrap();
        assert_eq!(settings.keys, [("palette.open".to_string(), palette)]);
    }

    #[test]
    fn a_value_una_cannot_use_keeps_its_default_and_a_bad_chord_is_left_out() {
        let settings = parsed(
            "size = \"big\"\nlarge_size = -3\npane_modifier = \"hyper\"\n\n[keys]\nGood = \"alt+g\"\nBad = \"ctrl+nope\"\n",
        );
        assert_eq!((settings.size, settings.large_size), (14.0, 20.0));
        assert_eq!(settings.pane_modifier, Modifier::Ctrl);
        assert_eq!(settings.keys.len(), 1);
        assert_eq!(settings.keys[0].0, "Good");
    }

    #[test]
    fn a_dotted_key_and_a_nested_table_under_keys_both_give_a_dotted_id() {
        let zoom = Chord::parse("ctrl+z").unwrap();
        let close = Chord::parse("ctrl+w").unwrap();
        let settings = parsed("[keys]\npane.zoom = \"ctrl+z\"\n");
        assert_eq!(settings.keys, [("pane.zoom".to_string(), zoom)]);
        let settings = parsed("[keys.pane]\nzoom = \"ctrl+z\"\n");
        assert_eq!(settings.keys, [("pane.zoom".to_string(), zoom)]);
        let settings = parsed("[keys]\n\"pane.zoom\" = \"ctrl+z\"\na.b.close = \"ctrl+w\"\n");
        let ids = [
            ("a.b.close".to_string(), close),
            ("pane.zoom".to_string(), zoom),
        ];
        assert_eq!(settings.keys, ids);
    }

    #[test]
    fn a_file_that_does_not_parse_leaves_the_last_good_settings_in_place() {
        let path = scratch_file("settings.toml");
        write(&path, "size = 16\n", 1_000);
        let mut settings = Settings::from_file(Some(path.clone()));
        assert_eq!(settings.size, 16.0);
        write(&path, "size = \n", 2_000);
        assert!(!settings.refresh());
        assert_eq!(settings.size, 16.0);
        write(&path, "size = 18\n", 3_000);
        assert!(settings.refresh());
        assert_eq!(settings.size, 18.0);
        write(&path, "size = 18\n# touched\n", 4_000);
        assert!(!settings.refresh());
    }
}
