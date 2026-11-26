# Changelog

All notable changes to `una` are recorded here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html), with
cargo's reading of it below 1.0: the **minor** is the breaking axis, so 0.2 to
0.3 is a breaking release and 0.2.0 to 0.2.1 is not.

## [Unreleased]

### Added

- `App`, which opens one Wayland window and runs its frames, drawing only when asked and when the compositor is ready. `Waker` asks for a frame from any thread.
- `PaneTree`, a tree of panes split on a grid of cells, with tabs, zoom, resizing and dropping one pane beside another.
- `Scene`, the shapes one frame draws, in pixels: rectangles, rounded rectangles, text, images, holes and nested clips.
- `Painter`, which draws a `Scene` with OpenGL ES 3, keeping glyphs in an atlas and drawing them unscaled on whole pixels.
- The grid types `CellRect`, `Rect`, `Point` and `Size`.
- `Fonts`, which loads a monospace font and rasterizes one glyph at a time as a coverage mask. A character the font lacks is drawn from another installed font.
- `columns`, the number of cells a string takes, with wide characters taking two.
- `Palette`, the colours of an Omarchy theme, and `Theme`, which reads the current Omarchy theme and reads it again when the file changes.

## [0.1.0] - 2026-11-26

### Added

- The crate, with no functionality yet.

[Unreleased]: https://github.com/jackroddy/una/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/jackroddy/una/releases/tag/v0.1.0
