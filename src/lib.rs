//! una, a UI kit for Wayland apps: one window, panes on a monospace grid, and widgets.

mod app;
mod folder;
mod grid;
mod image;
mod input;
mod paint;
mod panes;
mod picker;
mod scene;
mod surface;
mod text;
mod theme;
mod ui;
#[allow(dead_code)]
mod vim;
mod wayland;

pub use app::{App, Error, Waker};
pub use folder::{Entry, EntryKind, Folder};
pub use grid::{CellRect, Point, Rect, Size, scaled};
pub use image::Image;
pub use input::{
    Button, Chord, Cursor, Event, Key, KeyEvent, KeyRepeat, Locks, Modifier, Mods, ScrollSource,
};
pub use paint::Painter;
pub use panes::{Axis, ContentId, Direction, Drop, Node, Pane, PaneTree, Side, Tab};
pub use picker::{PickFile, PickMode, Picked};
pub use scene::{Face, Filter, ImageId, Scene, Shape};
pub use surface::{Buffer, Dmabuf, DmabufError, Format, Plane, Surface, SurfaceSignal};
pub use text::{Font, Fonts, Glyph, columns, fit, tail};
pub use theme::{Palette, Rgba, SHADOW, Settings, SettingsError, SettingsLayer, Theme, mix};
pub use ui::{
    Align, Answer, Choice, Column, FieldSignal, Flow, FrameInput, Id, Layer, Length, Line,
    ListSignal, Look, Mark, MenuEntry, MenuSignal, Metrics, PanePart, PanesSignal, Pinch, Requests,
    RowsSignal, Run, SelectionOffer, Signal, Span, Spec, Style, TabsSignal, TreeRow, TreeSignal,
    Ui,
};
