# una

> **<u>u</u>niform <u>n</u>ative <u>a</u>pps**

## about

una is a windowing and UI kit for Wayland. It gives your app one window and
splits it into panes, the way a tiling window manager splits a screen. A
pane holds una's widgets or a Wayland subsurface that your app renders to
directly. Panes can split, move, zoom, and hold tabs.

una's widgets include:

- buttons, toggles, labels, tabs, images and a spinner
- text fields of one line or many, number boxes and colour pickers
- lists, tables and trees of any length
- a scrolling view of styled text
- menus, dropdowns, dialogs and tooltips
- a file picker
- a command palette

![the gallery example: a top bar, a pane with a text field, a dropdown and a long list, a pane drawing the Mandelbrot set, and a pane listing events](assets/gallery.png)

## dependencies

una runs on Wayland only. The compositor has to offer `wl_compositor` at
version 4 or later, `xdg_wm_base`, `wl_shm`, `wl_subcompositor` and
`wp_viewporter`. una also uses `wp_fractional_scale_v1`, `xdg-decoration`,
`wp_cursor_shape`, `text-input-v3`, `zwp_pointer_gestures_v1` and
`zwp_linux_dmabuf_v1` when the compositor offers them.

You'll also need EGL with OpenGL ES 3, libxkbcommon, and a monospace font.
The default font is JetBrainsMono Nerd Font. When a font lacks a character,
una takes it from another installed font.

una has been tested on Hyprland 0.56.2.

## installation

    cargo add una

To run the examples, clone the repository and run one by name:

    git clone https://github.com/jackroddy/una
    cd una
    cargo run --example gallery

## usage

### opening a window

`App::new` opens the window, and `App::run` calls your closure once a frame
with a `Ui`. You build the whole window again in each frame, from functions
on `Ui`. A widget returns a `Signal`, such as whether a button was clicked.
Your app keeps its own state:

```rust
fn main() {
    let app = una::App::new("hello").unwrap();
    let mut count = 0;
    app.run(|ui| {
        ui.column(|ui| {
            ui.label(&format!("clicked {count} times"));
            if ui.button("Click").clicked {
                count += 1;
            }
        });
    });
}
```

    cargo run --example hello

`examples/widgets.rs` uses the buttons, toggles, tabs, a text field, a list,
menus, a dialog and tooltips. `examples/gallery.rs` adds a number box, a
colour picker, a text box of many lines and a spinner. `examples/tree.rs`
shows a tree of 10,000 rows. `examples/table.rs` shows a table of 100,000
rows. `examples/markdown.rs` shows this README as styled text.

`examples/widgets.rs` also declares commands with `Ui::command`, which
returns true in the frame where its command runs. A command runs from its
key chord, or from the command palette that Ctrl+Shift+P opens.

`App::inhibit_shortcuts` asks the compositor to pass its own key chords to
the window. `examples/chords.rs` lists the Super chords that reach the window.

### splitting the window into panes

A `PaneTree` holds the panes and their tabs. `Ui::panes` draws the tree and
calls your closure for each pane. The closure gets a `PanePart`, which says
whether to build the pane's content or its bar. `Ui::panes` returns a `PanesSignal`, whose
`close` names the pane the user asked to close:

```rust
use una::{CellRect, ContentId, PanePart, PaneTree, Tab};

fn main() {
    let app = una::App::new("panes").unwrap();
    let mut tree = PaneTree::new(CellRect::EMPTY, "left".to_string());
    let right = tree.add_beside(0, "right".to_string());
    let pane = tree.pane_mut(right).unwrap();
    for (index, label) in ["one", "two"].into_iter().enumerate() {
        let content = ContentId(index as u64);
        pane.add_tab(
            index,
            Tab {
                content,
                label: label.to_string(),
            },
        );
    }
    app.run(|ui| {
        let signal = ui.panes(&mut tree, |ui, pane, part| match part {
            PanePart::Bar => {}
            PanePart::Content => {
                let shown = match pane.content() {
                    Some(ContentId(0)) => "this is tab one",
                    Some(_) => "this is tab two",
                    None => "this pane has no tabs",
                };
                ui.label(shown);
            }
        });
        if let Some(id) = signal.close {
            tree.remove(id);
        }
    });
}
```

Holding the pane modifier (Ctrl by default) shows a bar on each pane, with
its name, the buttons your closure adds, and buttons to zoom and close it.

### building your own boxes

Every widget is built from boxes. When you need something the widgets don't
cover, you can build boxes yourself. A `Spec` describes one box for one
frame. `Ui::leaf` adds a box, and `Ui::group` adds a box with children inside
it. This example lists the window's raw input from `Ui::events`:

```rust
use una::{Length, Spec};

const SHOWN: usize = 20;

fn main() {
    let app = una::App::new("events").unwrap();
    let mut history: Vec<String> = Vec::new();
    app.run(|ui| {
        history.extend(ui.events().iter().map(|event| format!("{event:?}")));
        let excess = history.len().saturating_sub(SHOWN);
        history.drain(..excess);
        let column = Spec {
            pad: [20, 20, 20, 20],
            ..Spec::default()
        };
        ui.group(column, |ui| {
            ui.leaf(Spec {
                text: "Type, scroll, click or drag. The latest event is last.",
                width: Length::Text,
                height: Length::Text,
                ..Spec::default()
            });
            for line in &history {
                ui.leaf(Spec {
                    text: line,
                    width: Length::Text,
                    height: Length::Text,
                    ..Spec::default()
                });
            }
        });
    });
}
```

### drawing inside a box in pixels

Some things don't fit on the cell grid, such as a gradient or a playhead
that sits between two cells. `Ui::draw` takes a box's id and a closure that
pushes `Scene` shapes inside the box's rectangle, clipped to it.
`examples/timebar.rs` draws a time bar this way, with a playhead that
follows the pointer by the pixel:

    cargo run --example timebar

### rendering to a subsurface

A `Surface` is a pane backed by a Wayland subsurface that your app renders
to directly. You fill a `Buffer` in
shared memory, on any thread, and hand it to `Surface::present`.
`Ui::surface` shows the surface in a box. It returns the pane's size in
pixels and the pointer input on it, such as clicks, drags, wheel turns and
touchpad pinches. `Surface::view`
pans and zooms the buffer you last presented.

A pane can show a buffer on the GPU instead. Hand a `Dmabuf` to
`Surface::present_dmabuf`, in one of the formats `App::dmabuf_formats`
lists.

`examples/canvas.rs` draws a checkerboard of single pixels that you can pan
and zoom. `examples/dmabuf.rs` draws the same checkerboard with OpenGL ES
into a buffer that GBM allocates. In `examples/gallery.rs`, a worker thread renders the Mandelbrot set. When
a buffer is ready, the thread calls `Waker::wake`, which runs a new frame
on the window's loop.

The rest of the API is documented in the code. `cargo doc --open` builds the
docs.

## settings

Every una app reads its settings from `una/una.toml` under
`$XDG_CONFIG_HOME`, or under `~/.config` when that's unset. una reads the
file again when it changes. An app can lay settings of its own over this
file's, and its documentation says where they live.

This file sets each key that has a default to its default. It also gives
one command a chord and sets one colour:

```toml
# the font family
font = "JetBrainsMono Nerd Font"
# the text size in pixels, at a scale of 1
size = 14
# the text size of dialogs and the command palette
large_size = 20
# the key held to show the pane bars and drag a pane: ctrl, alt, super or shift
pane_modifier = "ctrl"
# a colours file to draw in: ~/ is your home directory, and a relative path
# starts in this file's directory (with no theme, una uses its own colours)
# theme = "~/themes/dark.toml"

[keys]
pane.zoom = "ctrl+z"

# colours set over the theme's, each as "#RRGGBB"
[colors]
accent = "#5BA0DA"
```

A chord in `[keys]` replaces the default, and an empty one, as in
`pane.zoom = ""`, leaves the command with no chord. Each key under `[keys]`
is a command's id. An app's documentation lists the ids of its own commands.
una's commands are:

- `palette.open`
- `pane.focus_left`, `pane.focus_right`, `pane.focus_up` and
  `pane.focus_down`
- `pane.move_left`, `pane.move_right`, `pane.move_up` and `pane.move_down`
- `pane.zoom` and `pane.close`
- `pane.next_tab` and `pane.previous_tab`

A colours file is TOML with one colour per key, each as `"#RRGGBB"`. una reads it
again when it changes. The `[colors]` table takes the same keys, and a key
there replaces the file's colour. Where neither sets a key, una uses its own
colour. The keys are:

- `background`, `dark_background` and `lighter_background`
- `foreground` and `light_foreground`
- `accent`, `selection` and `muted`
- `red`, `yellow`, `green`, `cyan` and `magenta`

una blends a few more shades from those colours. You can set them by key
too:

- `faded_foreground`, `raised_background` and `border`
- `light_red`, `light_yellow` and `light_green`
- `mid_red`, `mid_yellow` and `mid_green`
- `dark_red`, `dark_yellow` and `dark_green`

## license

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE) or
  <http://www.apache.org/licenses/LICENSE-2.0>)
- MIT license ([LICENSE-MIT](LICENSE-MIT) or
  <http://opensource.org/licenses/MIT>)

at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted
for inclusion in the work by you, as defined in the Apache-2.0 license, shall be
dual licensed as above, without any additional terms or conditions.
