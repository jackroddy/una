# una

una, uniform native apps, is a windowing and UI kit for Wayland, built for
Jack's graphical apps. It gives an app one window and splits it into panes
on a monospace grid, the way a tiling window manager splits a screen. A pane
holds una's widgets or a Wayland subsurface that the app renders to
directly. decade, acre-gui, falx-gui, kata and a future foam-gui are the
apps it is built for, and polish on una should reach all of them.

Design rationale that the code does not state lives in foam's memories,
and pending work lives in foam's issues. `foam prime` prints both at
session start. Design, plans and decisions go to foam, never to this file.

## rules

**Wayland only.** una runs on Wayland and nowhere else. It uses Wayland
directly, with no layer for other platforms. It assumes no particular
compositor.

**No X11.** una never supports X11.

**One Wayland module.** Only the `wayland` module names a Wayland type,
and no public type of una carries one. Another platform would be another
module. Nobody writes a platform abstraction before a second platform is
being built.

**Apps fit una.** una is designed the best way we can find, and each app
is then reshaped to fit it. How little an app would have to change is
never a reason for a design choice.

**Text.** una rasterizes text at its physical pixel size and draws each
texture at that size, on whole pixels. Text is never scaled. Anything drawn
scaled, such as a drag ghost, leaves its text out.

**No key hints.** No panel, screen or widget in una or its apps shows which
key to press.

**Enter submits.** In every text box una offers, and in any text box an app
builds on una, Enter submits what was typed. It sets `submitted` and never
inserts a newline. In a box that holds many lines, such as `Ui::editor`,
Shift+Enter inserts a newline, and no other key does. In a box of one line,
such as `Ui::field`, Shift+Enter does nothing. Someone who takes the box for
one of many lines and presses Shift+Enter for a newline must not submit it
by mistake. Pasted text keeps its newlines in a box of many lines. This is
about typing text only. Enter on a list, a menu, a dialog or a button still
picks or runs it. A box that passes every key on, as a terminal does, hands
Enter to its program unchanged.

**No imposed file filters.** A file picker never opens filtered, and una
gives an app no way to make it. Only what the user types filters it. An
extension is only letters in a name.

**No screenshots, for now.** Until Jack says una is stable, nobody takes
screenshots for the README or the docs. The screenshot already in the
README stays as it is.

## branches

All working changes go on `dev`. Do not open a feature branch unless Jack
asks for one.

`main` carries releases and nothing else. It moves only when `dev` is
merged into it to cut a release, and is left alone the rest of the time.

## conventions

**Formatting.** Stock rustfmt, with no configuration. Do not add a
`rustfmt.toml`.

**Comments.** Follow the `rust-comments` skill, and load it before writing
or editing a comment. The default is no comment.

**Tests.** Unit tests stay inline in the file they cover. Test names are
full sentences describing the property, not `test_foo`.

**Releases.** Jack says when a release is, never Claude. Until he does, the
version in `Cargo.toml` stays where it is. The changelog follows Keep a
Changelog. It accumulates entries under `## [Unreleased]`, with no date,
under the headings `### Added`, `### Changed`, `### Deprecated`, `###
Removed`, `### Fixed` and `### Security`, in that order. A bug fix goes
under `### Fixed`, never under `### Changed`. An entry that holds a design
change and a fix is split in two. An entry describes a change against the
last release. A change to something added since that release rewrites its
entry under `### Added`, and gets no entry of its own. The version heading,
the date, the `Cargo.toml` bump and the compare link at the foot of the
changelog are part of the release commit. The release commit goes on `dev`,
which is then merged into `main`. Release tags are annotated and named
`v<version>`. Jack publishes.

**Versions.** Under cargo's rule that 0.x's minor is the breaking axis, a
change that breaks una's public API moves the minor. Anything else moves
the patch.

## running

**Windows during development.** Claude never opens a window on Jack's
monitors. When Jack has to look at something or press keys, Claude builds
it, asks him to run it, and waits for his report. For its own checks,
Claude runs an example in decade's scratch pane, through decade's
`scratch_open`, `screenshot` and `scratch_input` tools. Only when it cannot
use the scratch pane does Claude run the example with
`scripts/devscreen run EXAMPLE ARGS...`. That script builds the example and
creates the headless Hyprland output `headless-dev` if it is missing. It
then starts the example with the window class `una-dev`. Jack's Hyprland
config has a rule that puts windows of that class on `headless-dev`, off
the real monitors and without focus. `scripts/devscreen shot FILE` captures
that output. `scripts/devscreen off` removes it, and Claude first stops
every example it started there. A plain `cargo run --example` opens on
Jack's screen, so Claude never uses it. Claude never asks Jack for a
screenshot. When Claude needs to know how something looks, Claude asks him
to describe it.

## checks

```console
$ cargo fmt --check
$ cargo clippy --all-targets --all-features
$ cargo test --all-features
```
