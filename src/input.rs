use std::fmt;
use std::path::PathBuf;

/// Something that happened to the window, with positions in physical
/// pixels from its top left corner.
#[derive(Clone, PartialEq, Debug)]
pub enum Event {
    Key(KeyEvent),

    /// Text an input method committed.
    Text(String),

    /// Text an input method is still composing. Empty when composing ends.
    Composing(String),
    PointerMoved {
        at: (f64, f64),
    },
    PointerButton {
        button: Button,
        pressed: bool,
        at: (f64, f64),
        time_ms: u32,
    },

    /// Wheel travel in notches, with what the compositor said of it. One
    /// notch of a wheel is 1.0. A scroll that only ends a finger's travel
    /// has a `stop` and no travel.
    Scroll {
        at: (f64, f64),
        rows: f64,
        columns: f64,
        source: ScrollSource,

        /// The wheel's steps in 120ths of a notch, across and down.
        steps: (i32, i32),

        /// The travel in pixels, across and down.
        distance: (f64, f64),

        /// Whether the travel ended, across and down.
        stop: (bool, bool),

        /// Whether the content moves opposite to the finger or wheel, as
        /// with natural scrolling.
        inverted: bool,
    },

    /// A touchpad pinch, as the factor its scale changed by since the
    /// last pinch event, centred on `at`.
    Pinch {
        at: (f64, f64),
        scale: f64,
    },
    PointerLeft,

    /// The modifier keys held changed.
    Mods(Mods),

    /// The raw codes of the keys held as the window gained keyboard focus.
    KeysHeld(Vec<u32>),

    /// Caps Lock or Num Lock changed.
    Locks(Locks),

    /// The compositor's key repeat changed, or turned off for `None`.
    KeyRepeat(Option<KeyRepeat>),

    /// The window gained or lost keyboard focus.
    Focus(bool),

    /// The compositor asked the window to close.
    CloseRequested,

    /// Another app drags these paths over the window.
    DragEntered {
        paths: Vec<PathBuf>,
    },

    /// The drag from another app left the window without a drop.
    DragLeft,

    /// The drag from another app was dropped at `at`.
    Dropped {
        at: (f64, f64),
    },
}

#[derive(Clone, PartialEq, Debug)]
pub struct KeyEvent {
    pub key: Key,

    /// The raw key code, for an app that forwards keys.
    pub code: u32,

    /// What the key types, with Shift and dead keys applied.
    pub text: Option<String>,
    pub mods: Mods,
    pub pressed: bool,
    pub repeat: bool,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Key {
    /// A key that types a character, as its lower-case character with no modifier.
    Char(char),
    Enter,
    Escape,
    Tab,
    Space,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,

    /// F1 to F12.
    Function(u8),

    /// Any other key. The raw code is in `KeyEvent::code`.
    Other,
}

/// The modifier keys held. `logo` is the Super key.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Mods {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
    pub logo: bool,
}

/// The lock keys that are on.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub struct Locks {
    pub caps: bool,
    pub num: bool,
}

/// How the compositor repeats a held key.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct KeyRepeat {
    /// The repeats per second.
    pub rate: u32,

    /// The milliseconds from the press to the first repeat.
    pub delay_ms: u32,
}

/// What a scroll came from.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScrollSource {
    /// A wheel that turns in notches. una also gives this for a scroll
    /// with steps when the compositor names no source.
    Wheel,

    /// A finger on a touchpad, which ends its travel with a stop.
    Finger,

    /// A device that scrolls without notches. una also gives this for a
    /// scroll without steps when the compositor names no source.
    Continuous,

    /// A wheel tilted sideways.
    WheelTilt,
}

/// One modifier key.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Modifier {
    Ctrl,
    Shift,
    Alt,
    Logo,
}

impl Mods {
    pub fn has(&self, modifier: Modifier) -> bool {
        match modifier {
            Modifier::Ctrl => self.ctrl,
            Modifier::Shift => self.shift,
            Modifier::Alt => self.alt,
            Modifier::Logo => self.logo,
        }
    }
}

/// A key with the modifiers held for it, such as Ctrl+Shift+P.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Chord {
    pub mods: Mods,
    pub key: Key,
}

impl Chord {
    /// Parses a chord such as "ctrl+shift+p": modifier names, then one key,
    /// joined by `+` in any letter case.
    pub fn parse(text: &str) -> Option<Chord> {
        let text = text.to_lowercase();
        let mut names: Vec<&str> = text.split('+').collect();
        let key = parse_key(names.pop()?)?;
        let mut mods = Mods::default();
        for name in names {
            match name {
                "ctrl" => mods.ctrl = true,
                "shift" => mods.shift = true,
                "alt" => mods.alt = true,
                "super" => mods.logo = true,
                _ => return None,
            }
        }
        Some(Chord { mods, key })
    }
}

/// The keys written by name in a chord, other than F1 to F12.
const KEY_NAMES: [(&str, Key); 15] = [
    ("enter", Key::Enter),
    ("escape", Key::Escape),
    ("tab", Key::Tab),
    ("space", Key::Space),
    ("backspace", Key::Backspace),
    ("delete", Key::Delete),
    ("left", Key::Left),
    ("right", Key::Right),
    ("up", Key::Up),
    ("down", Key::Down),
    ("home", Key::Home),
    ("end", Key::End),
    ("pageup", Key::PageUp),
    ("pagedown", Key::PageDown),
    ("plus", Key::Char('+')),
];

fn parse_key(name: &str) -> Option<Key> {
    let mut characters = name.chars();
    if let (Some(character), None) = (characters.next(), characters.next()) {
        return Some(Key::Char(character));
    }
    if let Some(&(_, key)) = KEY_NAMES.iter().find(|(named, _)| *named == name) {
        return Some(key);
    }
    let number: u8 = name.strip_prefix('f')?.parse().ok()?;
    (1..=12).contains(&number).then_some(Key::Function(number))
}

/// Writes the chord as `Chord::parse` reads it, such as "ctrl+shift+p".
impl fmt::Display for Chord {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let mods = [
            (self.mods.ctrl, "ctrl"),
            (self.mods.shift, "shift"),
            (self.mods.alt, "alt"),
            (self.mods.logo, "super"),
        ];
        for (_, name) in mods.iter().filter(|(held, _)| *held) {
            write!(f, "{name}+")?;
        }
        match self.key {
            Key::Char('+') => f.write_str("plus"),
            Key::Char(character) => write!(f, "{character}"),
            Key::Function(number) => write!(f, "f{number}"),
            key => {
                let named = KEY_NAMES.iter().find(|(_, named)| *named == key);
                f.write_str(named.map_or("other", |(name, _)| name))
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Button {
    Left,
    Right,
    Middle,
    Other(u32),
}

/// The shape of the pointer, one for each name of the cursor-shape
/// protocol.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Cursor {
    Default,
    ContextMenu,
    Help,
    Pointer,
    Progress,
    Wait,
    Cell,
    Crosshair,
    Text,
    VerticalText,
    Alias,
    Copy,
    Move,
    NoDrop,
    NotAllowed,
    Grab,
    Grabbing,
    EastResize,
    NorthResize,
    NorthEastResize,
    NorthWestResize,
    SouthResize,
    SouthEastResize,
    SouthWestResize,
    WestResize,
    EastWestResize,
    NorthSouthResize,
    NorthEastSouthWestResize,
    NorthWestSouthEastResize,
    ColumnResize,
    RowResize,
    AllScroll,
    ZoomIn,
    ZoomOut,
}

impl Cursor {
    /// The shape the cursor-shape protocol names `name`, as "zoom-in".
    pub fn from_name(name: &str) -> Option<Cursor> {
        let named = CURSOR_NAMES.iter().find(|(named, _)| *named == name);
        named.map(|&(_, cursor)| cursor)
    }
}

pub(crate) const CURSOR_NAMES: [(&str, Cursor); 34] = [
    ("default", Cursor::Default),
    ("context-menu", Cursor::ContextMenu),
    ("help", Cursor::Help),
    ("pointer", Cursor::Pointer),
    ("progress", Cursor::Progress),
    ("wait", Cursor::Wait),
    ("cell", Cursor::Cell),
    ("crosshair", Cursor::Crosshair),
    ("text", Cursor::Text),
    ("vertical-text", Cursor::VerticalText),
    ("alias", Cursor::Alias),
    ("copy", Cursor::Copy),
    ("move", Cursor::Move),
    ("no-drop", Cursor::NoDrop),
    ("not-allowed", Cursor::NotAllowed),
    ("grab", Cursor::Grab),
    ("grabbing", Cursor::Grabbing),
    ("e-resize", Cursor::EastResize),
    ("n-resize", Cursor::NorthResize),
    ("ne-resize", Cursor::NorthEastResize),
    ("nw-resize", Cursor::NorthWestResize),
    ("s-resize", Cursor::SouthResize),
    ("se-resize", Cursor::SouthEastResize),
    ("sw-resize", Cursor::SouthWestResize),
    ("w-resize", Cursor::WestResize),
    ("ew-resize", Cursor::EastWestResize),
    ("ns-resize", Cursor::NorthSouthResize),
    ("nesw-resize", Cursor::NorthEastSouthWestResize),
    ("nwse-resize", Cursor::NorthWestSouthEastResize),
    ("col-resize", Cursor::ColumnResize),
    ("row-resize", Cursor::RowResize),
    ("all-scroll", Cursor::AllScroll),
    ("zoom-in", Cursor::ZoomIn),
    ("zoom-out", Cursor::ZoomOut),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cursor_name_round_trips_through_from_name() {
        for (name, cursor) in CURSOR_NAMES {
            assert_eq!(Cursor::from_name(name), Some(cursor));
        }
    }

    #[test]
    fn a_name_the_protocol_lacks_is_no_cursor() {
        assert_eq!(Cursor::from_name("zoom"), None);
        assert_eq!(Cursor::from_name("Default"), None);
    }

    fn chord(ctrl: bool, shift: bool, alt: bool, logo: bool, key: Key) -> Chord {
        Chord {
            mods: Mods {
                ctrl,
                shift,
                alt,
                logo,
            },
            key,
        }
    }

    #[test]
    fn a_chord_is_modifier_names_then_a_key_joined_by_plus() {
        assert_eq!(
            Chord::parse("ctrl+shift+p"),
            Some(chord(true, true, false, false, Key::Char('p')))
        );
        assert_eq!(
            Chord::parse("alt+super+f4"),
            Some(chord(false, false, true, true, Key::Function(4)))
        );
        assert_eq!(
            Chord::parse("x"),
            Some(chord(false, false, false, false, Key::Char('x')))
        );
    }

    #[test]
    fn a_chord_is_read_in_any_letter_case() {
        assert_eq!(Chord::parse("Ctrl+Shift+P"), Chord::parse("ctrl+shift+p"));
        assert_eq!(
            Chord::parse("CTRL+PageDown"),
            Some(chord(true, false, false, false, Key::PageDown))
        );
    }

    #[test]
    fn every_named_key_parses() {
        let named = [
            ("enter", Key::Enter),
            ("escape", Key::Escape),
            ("tab", Key::Tab),
            ("space", Key::Space),
            ("backspace", Key::Backspace),
            ("delete", Key::Delete),
            ("left", Key::Left),
            ("right", Key::Right),
            ("up", Key::Up),
            ("down", Key::Down),
            ("home", Key::Home),
            ("end", Key::End),
            ("pageup", Key::PageUp),
            ("pagedown", Key::PageDown),
            ("plus", Key::Char('+')),
            ("f1", Key::Function(1)),
            ("f12", Key::Function(12)),
        ];
        for (name, key) in named {
            assert_eq!(
                Chord::parse(name).map(|chord| chord.key),
                Some(key),
                "{name}"
            );
        }
    }

    #[test]
    fn a_chord_with_an_unknown_name_or_no_key_does_not_parse() {
        assert_eq!(Chord::parse(""), None);
        assert_eq!(Chord::parse("ctrl+"), None);
        assert_eq!(Chord::parse("hyper+p"), None);
        assert_eq!(Chord::parse("ctrl+return"), None);
        assert_eq!(Chord::parse("f13"), None);
        assert_eq!(Chord::parse("f0"), None);
        assert_eq!(Chord::parse("p+ctrl"), None);
    }

    #[test]
    fn a_chord_is_written_as_it_is_parsed() {
        for text in [
            "ctrl+shift+p",
            "alt+super+f4",
            "x",
            "ctrl+pagedown",
            "shift+space",
            "ctrl+plus",
            "ctrl+shift+plus",
        ] {
            assert_eq!(Chord::parse(text).unwrap().to_string(), text);
        }
    }

    #[test]
    fn mods_has_reads_the_named_modifier() {
        let mods = Mods {
            shift: true,
            logo: true,
            ..Mods::default()
        };
        assert!(mods.has(Modifier::Shift));
        assert!(mods.has(Modifier::Logo));
        assert!(!mods.has(Modifier::Ctrl));
        assert!(!mods.has(Modifier::Alt));
    }
}
