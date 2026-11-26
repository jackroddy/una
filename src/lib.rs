//! una, a UI kit for Wayland apps: one window, panes on a monospace grid, and widgets.

mod app;
// TODO: una-e3fb01's picker box uses these, and makes `Folder` public
#[allow(dead_code)]
mod folder;
mod grid;
mod image;
mod input;
mod paint;
mod panes;
// TODO: una-e3fb01's picker box uses these
#[allow(dead_code, unused_imports)]
mod picker;
mod scene;
mod surface;
mod text;
mod theme;
mod ui;
mod wayland;

pub use app::{App, Error, Waker};
pub use grid::{CellRect, Point, Rect, Size, scaled};
pub use image::Image;
pub use input::{Button, Chord, Cursor, Event, Key, KeyEvent, Modifier, Mods};
pub use paint::Painter;
pub use panes::{Axis, Boundary, ContentId, Direction, Drop, Node, Pane, PaneTree, Side, Tab};
pub use scene::{Face, Filter, ImageId, Scene, Shape};
pub use surface::{Buffer, Format, Surface, SurfaceSignal};
pub use text::{Font, Fonts, Glyph, columns, fit, tail};
pub use theme::{Palette, Rgba, SHADOW, Settings, Theme, mix};
pub use ui::{
    Align, Answer, Choice, Entry, FieldSignal, Flow, FrameInput, Id, Layer, Length, ListSignal,
    Look, Metrics, PanePart, PanesSignal, Requests, RowsSignal, Signal, Spec, Style, TabsSignal,
    Ui,
};
