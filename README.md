# una

> **<u>u</u>niform <u>n</u>ative <u>a</u>pps**

## about

una is a UI kit for Wayland apps that should look and feel alike. It gives
an app one window, laid out on a monospace grid, with:

- panes that split, resize, move, zoom and hold tabs
- buttons, toggles, labels, tabs, one-line text fields and lists of any length
- menus, dropdowns, dialogs and tooltips
- commands with key chords, and a command palette that lists them
- panes whose pixels the app makes itself

The app draws what goes inside each pane. Every una app shares one settings
file and takes its colours from the current Omarchy theme.

![the gallery example: a top bar, a pane with a text field, a dropdown and a long list, a pane drawing the Mandelbrot set, and a pane listing events](assets/gallery.png)

## dependencies

una runs on Wayland only. The compositor has to offer `wl_compositor`,
`xdg_wm_base`, `wl_shm`, `wl_subcompositor` and `wp_viewporter`. una also
uses `wp_fractional_scale_v1`, `xdg-decoration`, `wp_cursor_shape` and
`text-input-v3` when the compositor offers them.

You'll also need EGL with OpenGL ES 3, libxkbcommon, and a monospace font.
The default font is JetBrainsMono Nerd Font, and una falls back to any
installed monospace font when it isn't there.

una has been tested on Hyprland 0.56.2.

## installation

una isn't on crates.io yet, so add it from git:

    cargo add una --git https://github.com/jackroddy/una

To run the examples, clone the repository and run one by name:

    git clone https://github.com/jackroddy/una
    cd una
    cargo run --example gallery

## usage

### opening a window

`App::new` opens the window, and `App::run` calls your closure once a frame
with a `Ui`. You build the whole window again in each frame, from functions
on `Ui`. A widget returns a `Signal`, such as whether a button was clicked,
and your app keeps its own state:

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

`examples/widgets.rs` uses every widget, along with menus, a dialog and
tooltips. It also declares commands with `Ui::command`, which returns true in
the frame where its command runs. A command runs from its key chord, or from
the command palette that Ctrl+Shift+P opens.

### splitting the window into panes

A `PaneTree` holds the panes and their tabs. `Ui::panes` draws the tree and
calls your closure for each pane, with a `PanePart` naming the part to
build: the pane's content or its bar. It returns a `PanesSignal`, which holds
whether the panes changed shape and which pane the user asked to close:

```rust
use una::{CellRect, ContentId, PanePart, PaneTree, Tab};

fn main() {
    let app = una::App::new("panes").unwrap();
    let mut tree = PaneTree::new(CellRect::EMPTY, "notes".to_string());
    let code = tree.add_beside(0, "code".to_string());
    let log = tree.add_beside(code, "log".to_string());
    let pane = tree.pane_mut(code).unwrap();
    for (index, label) in ["main.rs", "lib.rs"].into_iter().enumerate() {
        let content = ContentId(index as u64);
        pane.add_tab(
            index,
            Tab {
                content,
                label: label.to_string(),
            },
        );
    }
    let mut changes = 0;
    let mut closed: Vec<String> = Vec::new();
    app.run(|ui| {
        let signal = ui.panes(&mut tree, |ui, pane, part| match part {
            PanePart::Bar if pane.id == log => {
                if ui.icon_button(ui.id("clear"), '\u{f01b4}').clicked {
                    changes = 0;
                    closed.clear();
                }
            }
            PanePart::Bar => {}
            PanePart::Content if pane.id == log => {
                ui.label(&format!("the panes changed shape {changes} times"));
                for name in &closed {
                    ui.label(&format!("closed {name}"));
                }
            }
            PanePart::Content => {
                let shown = match pane.content() {
                    Some(ContentId(0)) => "fn main() {}",
                    Some(_) => "pub fn lib() {}",
                    None => "Hold Ctrl for the bar. Drag a name, or drag with Ctrl held, to move a pane.",
                };
                ui.label(shown);
            }
        });
        if signal.changed {
            changes += 1;
        }
        if let Some(id) = signal.close {
            closed.extend(tree.pane(id).map(|pane| pane.name.clone()));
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

### drawing a pane's pixels yourself

A `Surface` is a pane whose pixels your app makes. You fill a `Buffer` in shared memory, on any thread, and hand it
to `Surface::present`. `Ui::surface` shows the surface in a box. It returns
the pane's size in pixels, and the clicks, drags and wheel turns on the
pane. `Surface::view` pans and zooms the buffer you last presented.

`examples/canvas.rs` draws a checkerboard of single pixels that you can pan
and zoom. In `examples/gallery.rs`, a worker thread draws the Mandelbrot set
and calls `Waker::wake` to ask the window for a new frame.

The rest of the API is documented in the code. `cargo doc --open` builds the
docs.

## settings and colours

Every una app reads its settings from `una/una.toml` under
`$XDG_CONFIG_HOME`, or under `~/.config` when that's unset. una reads the
file again when it changes.

| key | default | what it sets |
|---|---|---|
| `font` | `"JetBrainsMono Nerd Font"` | the font family |
| `size` | `14` | the text size in pixels, at a scale of 1 |
| `large_size` | `20` | the text size of dialogs and the command palette |
| `pane_modifier` | `"ctrl"` | the key held to show the pane bars and drag a pane: `ctrl`, `alt`, `super` or `shift` |
| `[keys]` | none | a command's title and the chord to run it, such as `"Zoom the pane" = "ctrl+z"` |

A chord in `[keys]` replaces the one the app gives the command.

una takes its colours from the current Omarchy theme, which it reads from
`omarchy/current/theme/colors.toml` under `$XDG_STATE_HOME`, or under
`~/.local/state` when that's unset. It follows
changes to that file too. Without one, una uses its own built-in colours.

## what isn't done yet

- An app has one window.
- There's no tree, table, multi-line text entry, styled text view or image
  widget yet.
- An app-drawn pane only takes buffers in shared memory, filled on the CPU.
  It can't take a dmabuf or draw through the GPU.
- Text from an input method goes to a text field, and an app-drawn pane
  gets none.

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
