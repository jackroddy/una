//! una, a UI kit for Wayland apps: one window, panes on a monospace grid, and widgets.

mod app;
mod grid;
mod input;
mod paint;
// TODO: una-2c64c6 builds the pane chrome on the tab and drag
//       geometry here, which nothing calls until then
#[allow(dead_code)]
mod panes;
mod scene;
mod text;
mod theme;
mod ui;
mod wayland;

pub use app::{App, Error, Waker};
pub use grid::{CellRect, Point, Rect, Size, scaled};
pub use input::{Button, Chord, Cursor, Event, Key, KeyEvent, Modifier, Mods};
pub use paint::Painter;
pub use panes::{Axis, Boundary, ContentId, Direction, Drop, Node, Pane, PaneTree, Side, Tab};
pub use scene::{Face, Filter, ImageId, Scene, Shape};
pub use text::{Font, Fonts, Glyph, columns, fit, tail};
pub use theme::{Palette, Rgba, SHADOW, Settings, Theme, mix};
pub use ui::{
    Align, Flow, FrameInput, Id, Layer, Length, ListSignal, Look, Metrics, Requests, RowsSignal,
    Signal, Spec, Style, TabsSignal, Ui,
};
