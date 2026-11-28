use std::fmt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::input::{Chord, Modifier};

pub type Rgba = [f32; 4];

pub const SHADOW: Rgba = [0.0, 0.0, 0.0, 0.4];

/// The colours chrome is drawn in, each under the key that sets it in a
/// colours file or in the settings' `[colors]` table.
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

/// The key of each `Palette` field.
const COLOR_KEYS: [&str; 25] = [
    "accent",
    "selection",
    "muted",
    "background",
    "dark_background",
    "lighter_background",
    "foreground",
    "light_foreground",
    "red",
    "yellow",
    "green",
    "cyan",
    "magenta",
    "faded_foreground",
    "raised_background",
    "border",
    "light_red",
    "light_yellow",
    "light_green",
    "mid_red",
    "mid_yellow",
    "mid_green",
    "dark_red",
    "dark_yellow",
    "dark_green",
];

impl Palette {
    /// The palette of a colours file's text, with the built-in colour for
    /// each key the text lacks or does not parse.
    pub fn from_theme(text: &str) -> Palette {
        Palette::read(text, &[])
    }

    /// The palette of a colours file's text with `colors` laid over it.
    fn read(text: &str, colors: &[(String, Rgba)]) -> Palette {
        let table: toml::Table = text.parse().unwrap_or_default();
        let set = |name: &str| {
            let inline = colors.iter().rev().find(|(key, _)| key == name);
            inline.map(|&(_, colour)| colour).or_else(|| {
                table
                    .get(name)
                    .and_then(toml::Value::as_str)
                    .and_then(parse_hex)
            })
        };
        let key = |name: &str, fallback: u32| set(name).unwrap_or(hex(fallback));
        let blend = |name: &str, from: Rgba, to: Rgba, t: f32| {
            set(name).unwrap_or_else(|| mix(from, to, t))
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
            faded_foreground: blend("faded_foreground", foreground, background, 0.15),
            raised_background: blend("raised_background", background, lighter_background, 0.15),
            border: blend("border", selection, muted, 1.0 / 3.0),
            light_red: blend("light_red", red, foreground, 0.45),
            light_yellow: blend("light_yellow", yellow, foreground, 0.45),
            light_green: blend("light_green", green, foreground, 0.45),
            mid_red: blend("mid_red", background, red, 0.28),
            mid_yellow: blend("mid_yellow", background, yellow, 0.28),
            mid_green: blend("mid_green", background, green, 0.28),
            dark_red: blend("dark_red", background, red, 0.15),
            dark_yellow: blend("dark_yellow", background, yellow, 0.15),
            dark_green: blend("dark_green", background, green, 0.15),
        }
    }
}

impl Default for Palette {
    fn default() -> Palette {
        Palette::from_theme("")
    }
}

/// The palette in force, built from the settings' colours file and their
/// `[colors]` table.
pub struct Theme {
    pub palette: Palette,
    path: Option<PathBuf>,
    colors: Vec<(String, Rgba)>,

    /// The colours file's modification time when it was last read, or
    /// `None` when there was no file.
    modified: Option<SystemTime>,
}

impl Theme {
    /// The palette `settings` give, or the built-in colours when they set none.
    pub fn load(settings: &Settings) -> Theme {
        let mut theme = Theme {
            palette: Palette::default(),
            path: None,
            colors: Vec::new(),
            modified: None,
        };
        theme.refresh(settings);
        theme
    }

    /// Builds the palette again if `settings` name another colours file or
    /// set other `[colors]`, or if the file changed. Returns true when the
    /// palette changed.
    pub fn refresh(&mut self, settings: &Settings) -> bool {
        let modified = settings.theme.as_ref().and_then(|path| {
            std::fs::metadata(path)
                .and_then(|file| file.modified())
                .ok()
        });
        if settings.theme == self.path
            && settings.colors == self.colors
            && modified == self.modified
        {
            return false;
        }
        self.path = settings.theme.clone();
        self.colors = settings.colors.clone();
        self.modified = modified;
        let text = (self.path.as_ref())
            .and_then(|path| std::fs::read_to_string(path).ok())
            .unwrap_or_default();
        let palette = Palette::read(&text, &self.colors);
        if palette == self.palette {
            return false;
        }
        self.palette = palette;
        true
    }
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

/// The font, sizes, keys and colours every una app shares: the defaults,
/// then `una/una.toml` in the user's config directory, then the app's layer.
#[derive(Clone, PartialEq, Debug)]
pub struct Settings {
    pub font: String,

    /// The main face's size in pixels at a scale of 1.
    pub size: f32,

    /// The size of the face the large overlays use, in pixels at a scale of 1.
    pub large_size: f32,

    /// The key held to show a pane's bar and to drag a pane.
    pub pane_modifier: Modifier,

    /// A command's id and the chord the user gave it. `None` unbinds the
    /// command.
    pub keys: Vec<(String, Option<Chord>)>,

    /// The colours file `theme` names, with `~/` taken as the home
    /// directory and a relative path taken from the settings file's directory.
    pub theme: Option<PathBuf>,

    /// A `Palette` key and the colour the `[colors]` table gives it.
    pub colors: Vec<(String, Rgba)>,
    path: Option<PathBuf>,

    /// The file's modification time when it was last read, or `None`
    /// when there was no file.
    modified: Option<SystemTime>,

    /// What una's file sets, as it was last read without an error.
    una: SettingsLayer,

    /// What the app lays over una's file.
    app: SettingsLayer,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            font: DEFAULT_FONT.to_string(),
            size: 14.0,
            large_size: 20.0,
            pane_modifier: Modifier::Ctrl,
            keys: Vec::new(),
            theme: None,
            colors: Vec::new(),
            path: None,
            modified: None,
            una: SettingsLayer::default(),
            app: SettingsLayer::default(),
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

    /// Reads the file again if it changed, and lays the app's layer over
    /// it. Returns true when a setting changed.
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
        match SettingsLayer::parse(&text, &path) {
            Ok(layer) => self.una = layer,
            Err(error) => {
                eprintln!("una: {}: {error}", path.display());
                return false;
            }
        }
        self.rebuild()
    }

    /// Lays `layer` over these settings. `keys` and `colors` merge per key.
    pub fn merge(&mut self, layer: &SettingsLayer) {
        if let Some(font) = &layer.font {
            self.font = font.clone();
        }
        if let Some(size) = layer.size {
            self.size = size;
        }
        if let Some(size) = layer.large_size {
            self.large_size = size;
        }
        if let Some(modifier) = layer.pane_modifier {
            self.pane_modifier = modifier;
        }
        if let Some(theme) = &layer.theme {
            self.theme = Some(theme.clone());
        }
        merge_by_key(&mut self.keys, &layer.keys);
        merge_by_key(&mut self.colors, &layer.colors);
    }

    /// Replaces the app's layer, and lays it over una's file. Returns true
    /// when a setting changed.
    pub(crate) fn set_app_layer(&mut self, layer: SettingsLayer) -> bool {
        self.app = layer;
        self.rebuild()
    }

    /// Builds the settings again from the defaults, una's layer and the
    /// app's layer. Returns true when a setting changed.
    fn rebuild(&mut self) -> bool {
        let mut settings = Settings {
            path: self.path.clone(),
            modified: self.modified,
            una: self.una.clone(),
            app: self.app.clone(),
            ..Settings::default()
        };
        settings.merge(&self.una);
        settings.merge(&self.app);
        let changed = settings != *self;
        *self = settings;
        changed
    }
}

/// Replaces the entry in `into` of each key in `from`, and adds the keys
/// `into` lacks, keeping the order `from` gives them.
fn merge_by_key<T: Clone>(into: &mut Vec<(String, T)>, from: &[(String, T)]) {
    for (key, value) in from {
        into.retain(|(old, _)| old != key);
        into.push((key.clone(), value.clone()));
    }
}

/// What one settings file sets. A key the file leaves out is `None`.
#[derive(Clone, PartialEq, Default, Debug)]
pub struct SettingsLayer {
    pub font: Option<String>,
    pub size: Option<f32>,
    pub large_size: Option<f32>,
    pub pane_modifier: Option<Modifier>,

    /// A command's id and its chord. `None` unbinds the command.
    pub keys: Vec<(String, Option<Chord>)>,

    /// The colours file `theme` names, with `~/` taken as the home
    /// directory and a relative path taken from the file's directory.
    pub theme: Option<PathBuf>,

    /// A `Palette` key and the colour the `[colors]` table gives it.
    pub colors: Vec<(String, Rgba)>,
}

impl SettingsLayer {
    /// The settings `text` gives, read from the file at `path`. A key with
    /// a value of the wrong kind is reported on standard error and left out.
    ///
    /// # Errors
    ///
    /// When `text` is not TOML.
    pub fn parse(text: &str, path: &Path) -> Result<SettingsLayer, SettingsError> {
        let table: toml::Table = text.parse().map_err(SettingsError)?;
        let mut layer = SettingsLayer::default();
        let wrong =
            |key: &str| eprintln!("una: {}: {key} has a value una cannot use", path.display());
        for (key, value) in &table {
            match key.as_str() {
                "font" => match value.as_str() {
                    Some(font) => layer.font = Some(font.to_string()),
                    None => wrong(key),
                },
                "size" => match number(value) {
                    Some(size) => layer.size = Some(size),
                    None => wrong(key),
                },
                "large_size" => match number(value) {
                    Some(size) => layer.large_size = Some(size),
                    None => wrong(key),
                },
                "pane_modifier" => match value.as_str().and_then(parse_modifier) {
                    Some(modifier) => layer.pane_modifier = Some(modifier),
                    None => wrong(key),
                },
                "keys" => match value.as_table() {
                    Some(keys) => parse_keys(keys, "", path, &mut layer.keys),
                    None => wrong(key),
                },
                "theme" => match value.as_str().and_then(|theme| theme_path(theme, path)) {
                    Some(theme) => layer.theme = Some(theme),
                    None => wrong(key),
                },
                "colors" => match value.as_table() {
                    Some(colors) => parse_colors(colors, path, &mut layer.colors),
                    None => wrong(key),
                },
                _ => eprintln!("una: {}: {key} is not a setting", path.display()),
            }
        }
        Ok(layer)
    }
}

/// Why a settings file's text could not be read: it is not TOML.
#[derive(Debug)]
pub struct SettingsError(toml::de::Error);

impl fmt::Display for SettingsError {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        self.0.fmt(f)
    }
}

impl std::error::Error for SettingsError {}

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
/// and reporting those that do not parse. An empty string unbinds the id.
/// A table nested in `keys` adds its own name and a dot before the ids in it.
fn parse_keys(
    keys: &toml::Table,
    prefix: &str,
    path: &Path,
    parsed: &mut Vec<(String, Option<Chord>)>,
) {
    for (name, value) in keys {
        let id = format!("{prefix}{name}");
        if let Some(table) = value.as_table() {
            parse_keys(table, &format!("{id}."), path, parsed);
            continue;
        }
        let chord = value.as_str().and_then(|text| match text {
            "" => Some(None),
            text => Chord::parse(text).map(Some),
        });
        match chord {
            Some(chord) => parsed.push((id, chord)),
            None => eprintln!(
                "una: {}: the chord for {id:?} is not a chord",
                path.display()
            ),
        }
    }
}

/// The path `theme` names, from the directory of the settings file at
/// `settings`.
fn theme_path(theme: &str, settings: &Path) -> Option<PathBuf> {
    if theme.is_empty() {
        return None;
    }
    if let Some(rest) = theme.strip_prefix("~/") {
        return Some(PathBuf::from(std::env::var_os("HOME")?).join(rest));
    }
    Some(settings.parent().unwrap_or(Path::new("")).join(theme))
}

/// Adds each `Palette` key in `colors` with its colour to `parsed`,
/// leaving out and reporting the keys and colours una cannot use.
fn parse_colors(colors: &toml::Table, path: &Path, parsed: &mut Vec<(String, Rgba)>) {
    for (name, value) in colors {
        if !COLOR_KEYS.contains(&name.as_str()) {
            eprintln!("una: {}: {name} is not a colour", path.display());
            continue;
        }
        match value.as_str().and_then(parse_hex) {
            Some(colour) => parsed.push((name.clone(), colour)),
            None => eprintln!(
                "una: {}: the colour for {name} is not a #RRGGBB colour",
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

    fn naming(theme: Option<PathBuf>, colors: &[(&str, u32)]) -> Settings {
        Settings {
            theme,
            colors: (colors.iter())
                .map(|&(name, rgb)| (name.to_string(), hex(rgb)))
                .collect(),
            ..Settings::default()
        }
    }

    #[test]
    fn a_theme_with_no_file_has_the_built_in_palette_and_never_changes() {
        let settings = naming(Some(scratch_file("missing.toml")), &[]);
        let mut theme = Theme::load(&settings);
        assert_eq!(theme.palette, Palette::default());
        assert!(!theme.refresh(&settings));
        let settings = Settings::default();
        let mut theme = Theme::load(&settings);
        assert_eq!(theme.palette, Palette::default());
        assert!(!theme.refresh(&settings));
    }

    #[test]
    fn a_theme_reads_its_file_at_start() {
        let path = scratch_file("start.toml");
        write(&path, "red = \"#FF0000\"\n", 1_000);
        let theme = Theme::load(&naming(Some(path), &[]));
        assert_eq!(theme.palette.red, [1.0, 0.0, 0.0, 1.0]);
    }

    #[test]
    fn refresh_reads_a_changed_file_and_reports_only_a_changed_palette() {
        let path = scratch_file("changed.toml");
        write(&path, "red = \"#FF0000\"\n", 1_000);
        let settings = naming(Some(path.clone()), &[]);
        let mut theme = Theme::load(&settings);
        assert!(!theme.refresh(&settings));
        write(&path, "red = \"#00FF00\"\n", 2_000);
        assert!(theme.refresh(&settings));
        assert_eq!(theme.palette.red, [0.0, 1.0, 0.0, 1.0]);
        write(&path, "red = \"#00FF00\"\n# touched\n", 3_000);
        assert!(!theme.refresh(&settings));
        std::fs::remove_file(&path).unwrap();
        assert!(theme.refresh(&settings));
        assert_eq!(theme.palette, Palette::default());
    }

    #[test]
    fn refresh_follows_the_settings_to_another_file_and_back_to_none() {
        let first = scratch_file("first.toml");
        let second = scratch_file("second.toml");
        write(&first, "red = \"#FF0000\"\n", 1_000);
        write(&second, "red = \"#0000FF\"\n", 1_000);
        let mut theme = Theme::load(&naming(Some(first), &[]));
        assert!(theme.refresh(&naming(Some(second), &[])));
        assert_eq!(theme.palette.red, [0.0, 0.0, 1.0, 1.0]);
        assert!(theme.refresh(&Settings::default()));
        assert_eq!(theme.palette, Palette::default());
    }

    #[test]
    fn colors_from_the_settings_lie_over_the_file_and_the_shades_blended_from_them() {
        let path = scratch_file("under.toml");
        write(&path, "red = \"#FF0000\"\ngreen = \"#00FF00\"\n", 1_000);
        let mut theme = Theme::load(&naming(Some(path.clone()), &[("red", 0x0000FF)]));
        assert_eq!(theme.palette.red, [0.0, 0.0, 1.0, 1.0]);
        assert_eq!(theme.palette.green, [0.0, 1.0, 0.0, 1.0]);
        let blended = mix(theme.palette.background, theme.palette.red, 0.15);
        assert_eq!(theme.palette.dark_red, blended);
        let settings = naming(Some(path), &[("red", 0x0000FF), ("dark_red", 0x123456)]);
        assert!(theme.refresh(&settings));
        assert_eq!(theme.palette.dark_red, hex(0x123456));
        assert!(theme.refresh(&naming(None, &[("dark_red", 0x123456)])));
        assert_eq!(theme.palette.red, Palette::default().red);
        assert_eq!(theme.palette.dark_red, hex(0x123456));
    }

    #[test]
    fn a_colours_file_sets_a_blended_shade_by_its_key() {
        let palette = Palette::from_theme("border = \"#102030\"\n");
        assert_eq!(palette.border, hex(0x102030));
    }

    fn layer(text: &str) -> SettingsLayer {
        SettingsLayer::parse(text, Path::new("una.toml")).unwrap()
    }

    fn parsed(text: &str) -> Settings {
        let mut settings = Settings::default();
        settings.merge(&layer(text));
        settings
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
        let palette = Chord::parse("ctrl+shift+p");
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
        let zoom = Chord::parse("ctrl+z");
        let close = Chord::parse("ctrl+w");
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
    fn theme_takes_home_from_a_tilde_and_a_relative_path_from_the_settings_directory() {
        let at = |theme: &str| theme_path(theme, Path::new("/config/una/una.toml"));
        let home = PathBuf::from(std::env::var_os("HOME").unwrap());
        assert_eq!(
            at("~/themes/dark.toml"),
            Some(home.join("themes/dark.toml"))
        );
        assert_eq!(
            at("dark.toml"),
            Some(PathBuf::from("/config/una/dark.toml"))
        );
        assert_eq!(
            at("/themes/dark.toml"),
            Some(PathBuf::from("/themes/dark.toml"))
        );
        assert_eq!(at(""), None);
    }

    #[test]
    fn colors_keeps_each_palette_key_with_a_hex_colour_and_leaves_out_the_rest() {
        let settings = parsed(
            "theme = \"/themes/dark.toml\"\n\n[colors]\naccent = \"#FF8800\"\nborder = \"#102030\"\nred = \"red\"\nsparkle = \"#FFFFFF\"\n",
        );
        assert_eq!(settings.theme, Some(PathBuf::from("/themes/dark.toml")));
        let colors = [
            ("accent".to_string(), hex(0xFF8800)),
            ("border".to_string(), hex(0x102030)),
        ];
        assert_eq!(settings.colors, colors);
    }

    #[test]
    fn every_color_key_sets_the_palette_field_of_its_name() {
        let colour = hex(0x123456);
        let fields = format!("{:?}", Palette::default());
        assert_eq!(fields.matches(": [").count(), COLOR_KEYS.len());
        for key in COLOR_KEYS {
            let palette = Palette::read("", &[(key.to_string(), colour)]);
            let fields = format!("{palette:?}");
            assert!(fields.contains(&format!(" {key}: {colour:?}")), "{key}");
        }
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

    #[test]
    fn a_layer_holds_only_the_keys_its_text_sets() {
        let layer = layer("size = 16\n\n[colors]\nred = \"#FF0000\"\n");
        let expected = SettingsLayer {
            size: Some(16.0),
            colors: vec![("red".to_string(), hex(0xFF0000))],
            ..SettingsLayer::default()
        };
        assert_eq!(layer, expected);
    }

    #[test]
    fn an_empty_chord_unbinds_its_command() {
        let layer = layer("[keys.pane]\nzoom = \"\"\nclose = \"ctrl+w\"\n");
        let keys = [
            ("pane.close".to_string(), Chord::parse("ctrl+w")),
            ("pane.zoom".to_string(), None),
        ];
        assert_eq!(layer.keys, keys);
    }

    #[test]
    fn a_relative_theme_in_a_layer_starts_in_the_directory_of_its_file() {
        let layer =
            SettingsLayer::parse("theme = \"dark.toml\"\n", Path::new("/apps/kata/kata.toml"));
        assert_eq!(
            layer.unwrap().theme,
            Some(PathBuf::from("/apps/kata/dark.toml"))
        );
    }

    #[test]
    fn text_that_is_not_toml_is_an_error() {
        assert!(SettingsLayer::parse("size = ", Path::new("una.toml")).is_err());
    }

    #[test]
    fn merge_replaces_what_the_layer_sets_and_merges_keys_and_colors_per_key() {
        let mut settings = parsed(
            "size = 16\nfont = \"Iosevka\"\n\n[keys]\npane.zoom = \"ctrl+z\"\npane.close = \"ctrl+w\"\n\n[colors]\nred = \"#FF0000\"\ngreen = \"#00FF00\"\n",
        );
        settings.merge(&layer(
            "size = 12\n\n[keys]\npane.zoom = \"\"\n\n[colors]\nred = \"#0000FF\"\n",
        ));
        assert_eq!(settings.size, 12.0);
        assert_eq!(settings.font, "Iosevka");
        let keys = [
            ("pane.close".to_string(), Chord::parse("ctrl+w")),
            ("pane.zoom".to_string(), None),
        ];
        assert_eq!(settings.keys, keys);
        let colors = [
            ("green".to_string(), hex(0x00FF00)),
            ("red".to_string(), hex(0x0000FF)),
        ];
        assert_eq!(settings.colors, colors);
    }

    #[test]
    fn the_app_layer_lies_over_una_s_file_after_every_reload() {
        let path = scratch_file("layered.toml");
        write(
            &path,
            "size = 16\n\n[keys]\npane.zoom = \"ctrl+z\"\n",
            1_000,
        );
        let mut settings = Settings::from_file(Some(path.clone()));
        let app = layer("size = 12\n\n[keys]\npane.close = \"ctrl+w\"\n");
        assert!(settings.set_app_layer(app.clone()));
        assert!(!settings.set_app_layer(app));
        assert_eq!(settings.size, 12.0);
        write(
            &path,
            "size = 18\nlarge_size = 30\n\n[keys]\npane.zoom = \"ctrl+m\"\n",
            2_000,
        );
        assert!(settings.refresh());
        assert_eq!((settings.size, settings.large_size), (12.0, 30.0));
        let keys = [
            ("pane.zoom".to_string(), Chord::parse("ctrl+m")),
            ("pane.close".to_string(), Chord::parse("ctrl+w")),
        ];
        assert_eq!(settings.keys, keys);
        assert!(settings.set_app_layer(SettingsLayer::default()));
        assert_eq!(settings.size, 18.0);
    }
}
