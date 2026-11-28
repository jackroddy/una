# Changelog

All notable changes to `una` are recorded here.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
Versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html), with
cargo's reading of it below 1.0: the **minor** is the breaking axis, so 0.2 to
0.3 is a breaking release and 0.2.0 to 0.2.1 is not.

## [Unreleased]

### Added

- `App`, which opens one Wayland window, loads the settings, theme and fonts, and runs the app's closure on a `Ui` each frame. It draws only when asked and when the compositor is ready, and follows changes to the theme and settings files. `Waker` asks for a frame from any thread.
- `examples/hello.rs`, the smallest una app.
- `PaneTree`, a tree of panes split on a grid of cells, with tabs, zoom, resizing and dropping one pane beside another.
- `Scene`, the shapes one frame draws, in pixels: rectangles, rounded rectangles, text, images, holes and nested clips.
- `Painter`, which draws a `Scene` with OpenGL ES 3, keeping glyphs in an atlas and drawing them unscaled on whole pixels.
- The grid types `CellRect`, `Rect`, `Point` and `Size`.
- `Fonts`, which loads a monospace font and rasterizes one glyph at a time as a coverage mask. A character the font lacks is drawn from another installed font.
- `Settings`, the font, sizes, pane modifier and key chords every una app shares, read from `una/una.toml` in the user's config directory and read again when the file changes. `Fonts::load` takes the font family.
- `columns`, the number of cells a string takes, with wide characters taking two.
- `Palette`, the colours of an Omarchy theme, and `Theme`, which reads the current Omarchy theme and reads it again when the file changes.
- `Ui`, the tree of boxes an app rebuilds every frame. `leaf` and `group` add a box from a `Spec` and return its `Signal`.
- `Spec`, what a box is for one frame: its `Flow`, a `Length` on each axis, padding, text, `Align`, face, a `Look` for each state, and the input it takes.
- Layout in whole pixels. Lengths are cells, pixels, the text, the children, or a weighted share with `Fill`. Nothing shrinks, and a clipping box cuts off what runs past it.
- `Id`, a box's identity from frame to frame, made by `Ui::id` and `Ui::keyed`. The part of a label from a `##` mark on is hashed into the id and not shown.
- State kept per id with `state` and `set_state`, and dropped after a frame that does not touch it. `animate` steps a value toward a target, covering 0 to 1 in a tenth of a second.
- Hover, press and focus looks. una picks a box's look from the hit test and fades from one look to the next. Text with no colour in its look is drawn in the palette's `foreground`.
- `Event`, `KeyEvent`, `Key`, `Mods`, `Button` and `Cursor`, the input una takes, as plain data. `Chord::parse` reads a chord such as `ctrl+shift+p`.
- Hit testing against the last frame's boxes, with the pointer captured by a press, double clicks, keyboard focus, Tab order, and typed text for a box that takes it.
- `Layer`, for boxes drawn above the window's. A box on `Layer::Popup` or higher keeps the pointer from the boxes under it. A box there that takes no input passes the pointer to the nearest box it sits inside that does. While `Layer::Modal` has boxes, the layers below take no input.
- `Ui::scroll`, a box whose content scrolls, and `Ui::rows`, which builds only the rows in view.
- `Ui::frame`, which runs one frame. It builds a frame with events twice, so a click's change shows in the same frame. `Requests` holds what the app wants from the window after a frame, such as a cursor, a title or another frame.
- Keyboard and pointer input from the Wayland seat. una reads keys with the compositor's keymap and repeats them at its rate and delay. A key's `Key` comes from its symbol with no modifier applied, and its text has dead keys composed. Positions are in physical pixels. One wheel notch, or 15 logical units of touchpad travel, scrolls by 1.0. A change of modifiers is an `Event::Mods`. When the pointer leaves while a button is held, una queues a release of the button before `PointerLeft`. una now needs `wl_shm`.
- una sets the pointer's shape from the hovered box's `Cursor`, through `wp_cursor_shape` or else from the cursor theme.
- `examples/events.rs`, which lists the last events the window got. The button in `examples/hello.rs` has a pressed look.
- Widgets built from boxes, as functions on `Ui`: `row`, `column`, `space`, `label`, `button`, `icon_button`, `toggle`, `separator`, `tabs` and `list`. Enter or Space on a focused button or toggle counts as a click.
- `Style`, the measurements and looks widgets are built in. `Style::small` uses the chrome face and rows 22 pixels high at an 18-pixel cell. `Style::large` uses the menu face and rows 40 pixels high at a 25-pixel cell. Both take their colours from the palette. Widgets inside `Ui::style` use the style it is given. Widgets inside `Ui::disabled` take no input and show the disabled look.
- `Ui::list`, a list as many rows high as the app asks, which builds only the rows in view. The arrow keys, Home, End, Page Up and Page Down move the selection, Enter or a double click activates a row, and a scroll bar with a thumb to drag shows when the rows do not fit. `ListSignal` holds the row activated, and `TabsSignal` holds the tab whose close mark was clicked.
- `examples/widgets.rs`, which shows every widget. `examples/hello.rs` is now the smallest app, built from `column`, `label` and `button`.
- `Ui::panes`, which builds the panes of a `PaneTree` from boxes in the box it fills. Each pane has an outline, cyan on the focused pane. A pane with more than one tab has a strip of tabs. A click on a tab shows it. The app's closure builds each pane's content and the app's part of its bar. `PanePart` names the part. A press on a pane focuses it. A drag on a boundary resizes the panes on either side.
- The pane bar. Once the pane modifier has been held for 50 milliseconds, each pane shows a bar with its name, the app's own buttons, and zoom and close buttons. `Ui::set_pane_modifier` overrides the modifier from the settings. `PanesSignal` holds the pane whose close button was clicked and whether the tree changed shape.
- Moving a pane. A drag on a pane's name, or on the pane with the modifier held, moves it. While it moves, the pane under the pointer shows five drop zones. An edge of the area shows a strip while the pointer is on it. A box with the pane's name follows the pointer.
- `examples/panes.rs`, three panes that can be resized, moved, zoomed and closed.
- `Ui::field`, a one-line text field that edits a `String` the app owns. Typing inserts at the caret. Backspace, Delete, the arrow keys, Home and End work as in any text field, and with Ctrl the arrows, Backspace and Delete work by word. Shift with a movement key selects, and Ctrl+A selects all. Ctrl+C, Ctrl+X and Ctrl+V copy, cut and paste. A click places the caret, a double click selects a word, and a drag selects. The caret steps over a wide character in one move. Text longer than the box scrolls sideways, and the hint shows greyed while the text is empty. `FieldSignal` holds whether the text changed and whether Enter or Escape was pressed.
- The clipboard and the primary selection. una reads the text another app offers as soon as it is offered and keeps it. `Ui::clipboard` and `Ui::primary` return that text, and `Ui::set_clipboard` and `Ui::set_primary` put text on each. Selecting text in a field sets the primary selection, and a middle click on a field pastes it. `FrameInput` gains `clipboard` and `primary`, and `Requests` gains `clipboard`, `primary` and `text_input`.
- Input methods, through `zwp_text_input_v3`. While a field has focus, una enables text input and tells the compositor where the caret is. A field shows text being composed underlined at the caret.
- `examples/widgets.rs` shows a field.
- `Surface`, a pane whose pixels the app makes itself. Each one is a Wayland subsurface below the window, and the window is clear where its buffer shows. `Ui::surface` adds a box that fills its parent and shows the surface, and returns a `SurfaceSignal` with the pane's size in pixels and whether that size changed. The box takes clicks, focus and the wheel, and pointer positions are in pixels inside the pane. una now needs `wl_subcompositor` and `wp_viewporter`.
- `Buffer`, pixels in shared memory that a worker thread can make and fill. `Surface::present` shows a buffer from the next frame una commits. `Format::Rgba` is shown as is where the compositor offers that byte order, and una swaps the red and blue bytes first where it does not. The next `Buffer::new` of the same size reuses memory the compositor has released.
- `Surface::view`, which shows part of the buffer scaled to fill the pane, so an app can pan and zoom pixels it already presented. Where the buffer does not reach, the pane shows the theme's background.
- una places and sizes a pane in whole steps: lengths that are whole numbers of both pixels and logical units. A step is 5 pixels at a scale of 1.25, 3 at 1.5 and 2 at 2. Hyprland then draws each buffer pixel on one screen pixel wherever the window sits. A pane starts on the first step inside its box and ends on the last, and the box shows the theme's background in the gap, up to 4 pixels on each side at 1.25.
- `FrameInput` gains `scale`. When an app-drawn pane changes size, una builds the frame again, so the app can present a buffer of the new size in that frame.
- `examples/canvas.rs`, a checkerboard of single pixels in a pane that pans and zooms with the pointer. `canvas --verify` reads a capture written by `grim -t ppm` and lists each pixel of the checkerboard that is wrong. It also says when an edge of the frame is missing or doubled.
- Menus, built from boxes on `Layer::Popup` in the small style. `Ui::open_menu` opens a menu at a pixel position, and `Ui::menu` builds it while it is open and returns the entry that ran. One menu is open at a time. It closes on Escape, on a press outside it, when an entry runs, and when a frame does not build it. The arrow keys move the selection and Enter runs the selected entry. A menu is moved left or up to stay inside the window.
- `MenuEntry`, a menu entry. It can show an icon and a key chord, be greyed out, or be red. An entry with a confirm text shows that text after the first click and runs on the second.
- `Ui::menu_button`, a button that opens a menu below itself, and `Ui::dropdown`, a button that shows the selected option and opens a menu of the options.
- `Ui::dialog`, a question in the large style on `Layer::Modal`, over the window darkened by a black fill at 35% opacity. A click on a `Choice`, Enter on the selected one, or the choice's key returns an `Answer`. Escape returns `Answer::Dismissed`. The choices take no input for the first half second, so a key typed just before the dialog opened cannot answer it.
- `Ui::tooltip`, which shows text below a box on `Layer::Tooltip` once the pointer has rested on the box for half a second. The text goes when the pointer leaves the box.
- `Ui::command`, which declares a command as a frame is built and returns true in the frame where it runs. A command exists while frames keep declaring it. Pressing its chord, such as `ctrl+o`, runs it. A key without Ctrl, Alt or Super goes to a focused field before any chord is matched, and a key that matches no chord goes to the focused box. A debug build panics on a chord that does not parse and on a second command with the same title.
- The command palette, which `Ui::open_palette` and Ctrl+Shift+P open. It lists the commands of the last frame with their chords in key caps, and keeps those whose title holds the typed text, in any letter case. Up and Down move the selection. Enter or a click runs a command, and Escape or a press outside the palette closes it. It is drawn in the large style over the darkened window, as a dialog is.
- `Ui::set_chords`, which gives commands the chords from the `[keys]` table of the settings in place of the ones in the code. `App` passes them at start and whenever the settings file changes.
- Commands that `Ui::panes` declares for the focused pane. They focus the pane in a direction, swap it with its neighbour in a direction, zoom it, ask to close it through `PanesSignal::close`, and show its next or previous tab. They have no chords unless the settings give them some.
- `Chord` implements `Display`, which writes a chord as `Chord::parse` reads it.
- `examples/widgets.rs` declares four commands and has a button that opens the palette.
- A menu or a dialog larger than the window is cut off at the window's edge and scrolls.
- `examples/widgets.rs` shows a menu button, a right-click menu, a dropdown, a dialog and tooltips.
- `examples/gallery.rs`, one window that uses the parts of una together. A top bar with a menu, buttons and toggles sits above three panes. One pane holds a list of 100,000 rows, a field and a dropdown. In the second, a worker thread draws the Mandelbrot set. A drag pans it and the wheel zooms it. The third lists the window's events. Each action has a command in the palette. A dialog asks before the window closes.
- `Ui::load_image`, which takes an image's pixels as straight-alpha RGBA and returns an `Image`. `Ui::image` adds a box that shows an image at its own size, one image pixel per screen pixel. una uploads the pixels before it paints the frame, so an app can show an image in the frame that loads it. Clones of an `Image` share one image, and una frees it when the last clone drops. The box takes clicks, and its `Signal` holds hover, clicks and the pointer's position.
- `examples/images.rs`, a column of thumbnails in a scroll box. The example makes six patterns in code, each at three sizes.
- `Folder`, one directory's entries as `Entry` values with an `EntryKind`, listed on a worker thread that wakes the window as entries arrive. Folders come first, then names in natural order, so "file2" comes before "file10".
- `Ui::pick_file`, a file picker on `Layer::Modal` that works like a small shell. A `PickFile` names its `PickMode` (open one file, open many, save, or choose a folder), the folder it starts in, and the text the line starts with, such as a name to save as. It returns `Picked` once the user chooses or cancels. A path bar at the top shows the path from `~` or `/` to the folder in view as plain text. The name of the folder in view is in the accent colour. A rule runs under it. When the path does not fit, the folders just after the root drop out as `…`. The wheel over the path scrolls it sideways to show them. A click on the bar opens it into slots of 10 cells, one for each folder. A longer name is cut with `…`. A tooltip shows it whole. The `…` slot lists the folders that dropped out. Under each folder's slot, a list of that folder's contents slides down in 80 milliseconds. The lists reach down to half the box's height. They cover the shell and the top of the entries. The next folder on the path shows brighter in its list. Each list scrolls with the wheel and shows a scroll bar when it overflows. A click on a name in a list runs `cd` there or chooses the file. A second click on the bar closes it, and so does any command. Under the bar, the shell takes `cd`, `ls` with `-a`, `-l`, `-t` and `-S`, `touch`, and paths and globs. Its prompt is `❯` in bold cyan, or `✗` after a failed command. The line under the prompt shows an error until the next key. It shows a `[y/N]` question until the user answers it. Otherwise it shows the `ls` filters and the word being typed. The entries fill every row below it in columns. While the user types a path, the bar and the entries show the folder it points into, filtered by the part after its last `/`. `ls -l` adds each entry's size in binary units and its age, such as `(3 min)`, after its name. The user edits the line in vi mode, cycles through completions with Tab and Shift+Tab in the order the entries show, and searches the history with Up and Down. An entry or a list item under the pointer turns to the accent colour, as the Tab candidate does. A click on a folder runs `cd`, and a click on a file chooses it. The picker asks before it saves over a file or makes a new one. Ctrl+C cancels. una keeps the last folder and the history in `$XDG_STATE_HOME/una/picker`, shared by every app that uses the picker.
- `Ui::scale`, the window's scale in 120ths, so 150 is a scale of 1.25. An app that rasterizes an image at its width in physical pixels multiplies by it.
- `examples/picker.rs`, which opens a picker in each mode and shows what was chosen. `picker MODE FOLDER LINE` starts with one open, with LINE typed.
- `Ui::draw`, which runs a closure when a box is drawn, with the box's rectangle in pixels. The shapes it pushes onto the `Scene` are clipped to the box.
- `Shape::Line`, a stroke between two pixels with square ends, and `Shape::Gradient`, a rectangle shaded between the colours at its four corners.
- `examples/timebar.rs`, a time bar drawn with `Ui::draw`, with a playhead that follows the pointer by the pixel.
- `Ui::scrolled_surface`, an app-drawn pane with a scroll bar along its bottom edge and one along its right edge. The app gives each axis a `Span`: the length of its content, where the view starts and the length of the view, in any one unit. A bar shows while its content is longer than its view, and takes one cell of the pane. Dragging a bar's thumb puts the new start in `SurfaceSignal::scrolled_to`. The bars look like the list's.
- Touchpad pinches. una binds `zwp_pointer_gestures_v1` when the compositor offers it and reports each step of a pinch as `Event::Pinch`. The pinches of a frame reach the app-drawn pane under the pointer as `Signal::pinched`, a `Pinch` with the factor they scaled by, all multiplied together, and the point they centre on in the pane's pixels. `examples/canvas.rs` zooms on a pinch.

### Changed

- `Ui::scroll` shows the list's scroll bar down its right edge while its content is taller than the box. The bar takes one cell, and dragging its thumb scrolls the content.
- A pane damages its buffer in buffer coordinates, so a view that moves within a buffer larger than the pane shows the new pixels, not stale ones. una needs `wl_compositor` version 4 for it and stops at start without it.
- A chord names the plus key as `plus`, as in `ctrl+plus`, and `Chord` writes it that way. The key reaches una unshifted, so Shift with `=` on a US layout matches `shift+=` and `plus` matches only the keypad's plus.
- The menu's `Entry` is now `MenuEntry`, and `Entry` names a folder's entry.
- `App` builds a frame for a window the compositor hides. When a wake, a timer, input or a close request asks for a frame and the last frame callback has been out for 100 milliseconds, `App` runs the app's closure and acts on its requests, `close` and `wake_at` among them. It paints nothing until the callback arrives, and then builds the frame again and paints it. When an app asks for another frame at once, `App` waits for the callback to build it.

## [0.1.0] - 2026-11-26

### Added

- The crate, with no functionality yet.

[Unreleased]: https://github.com/jackroddy/una/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/jackroddy/una/releases/tag/v0.1.0
