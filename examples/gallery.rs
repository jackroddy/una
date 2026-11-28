//! Every part of una in one window: a top bar, three panes of widgets, a
//! figure drawn on a worker thread, and the window's events, with a command
//! for each action and a dialog before the window closes.

use std::collections::VecDeque;
use std::f64::consts::TAU;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use una::{
    Answer, Buffer, CellRect, Choice, Event, Face, Format, Length, MenuEntry, PanePart, PaneTree,
    Point, Rgba, Signal, Spec, Style, Surface, Ui, Waker,
};

const ROWS: usize = 100_000;

/// The events the event pane keeps, newest first.
const EVENTS_KEPT: usize = 100;

/// The width of the Mandelbrot set's view across the pane's shorter side,
/// at a zoom of 1.
const SPAN: f64 = 3.0;
const HOME: View = View {
    center: (-0.6, 0.0),
    zoom: 1.0,
};
const ZOOM_STEP: f64 = 1.5;
const ZOOM_RANGE: (f64, f64) = (0.5, 1e11);
const MAX_ITERATIONS: u32 = 300;

/// The colour schemes of the figure, by name, as the phase of each of red,
/// green and blue along a cosine.
const SCHEMES: [(&str, [f64; 3]); 3] = [
    ("Ember", [0.0, 0.1, 0.2]),
    ("Rainbow", [0.0, 0.33, 0.67]),
    ("Ice", [0.5, 0.45, 0.35]),
];

#[derive(Clone, Copy, PartialEq)]
enum Action {
    ResetView,
    ZoomIn,
    ZoomOut,
    NextScheme,
    ClearEvents,
    LogPointerMoves,
    LockWidgets,
    Quit,
}

/// Every command, with its default chord.
const COMMANDS: [(&str, &str, Action); 8] = [
    ("Reset the view", "ctrl+0", Action::ResetView),
    ("Zoom in", "ctrl+=", Action::ZoomIn),
    ("Zoom out", "ctrl+-", Action::ZoomOut),
    ("Next colour scheme", "alt+c", Action::NextScheme),
    ("Clear the events", "ctrl+l", Action::ClearEvents),
    ("Log pointer moves", "alt+p", Action::LogPointerMoves),
    ("Lock the widgets", "alt+l", Action::LockWidgets),
    ("Quit", "ctrl+q", Action::Quit),
];

/// The commands the menu in the top bar runs.
const MENU: [Action; 5] = [
    Action::ResetView,
    Action::ZoomIn,
    Action::ZoomOut,
    Action::NextScheme,
    Action::Quit,
];

fn main() {
    let mut app = una::App::new("una-gallery").unwrap();
    app.set_title("una gallery");
    let mut gallery = Gallery::new(app.waker());
    app.run(|ui| gallery.frame(ui));
}

struct Gallery {
    tree: PaneTree,
    widgets_pane: usize,
    figure_pane: usize,
    events_pane: usize,
    widgets: Widgets,
    figure: Figure,
    events: Events,

    /// The dialog that asks before the window closes is open.
    asking: bool,
}

impl Gallery {
    fn new(waker: Waker) -> Gallery {
        let mut tree = PaneTree::new(CellRect::EMPTY, "widgets".to_string());
        let figure_pane = tree.add_beside(0, "figure".to_string());
        let events_pane = tree.add_beside(figure_pane, "events".to_string());
        tree.focused = 0;
        Gallery {
            tree,
            widgets_pane: 0,
            figure_pane,
            events_pane,
            widgets: Widgets::default(),
            figure: Figure::new(waker),
            events: Events::default(),
            asking: false,
        }
    }

    fn frame(&mut self, ui: &mut Ui) {
        self.events.record(ui.events());
        self.figure.receive(ui);
        let mut actions = Vec::new();
        for (title, chord, action) in COMMANDS {
            if ui.command(title, Some(chord)) {
                actions.push(action);
            }
        }
        if ui.close_requested() {
            actions.push(Action::Quit);
        }
        let window = Spec {
            width: Length::Fill(1),
            height: Length::Fill(1),
            ..Spec::default()
        };
        ui.group(window, |ui| {
            self.top_bar(ui, &mut actions);
            ui.separator();
            self.panes(ui);
        });
        for action in actions {
            self.run(action);
        }
        if self.asking {
            self.ask_to_quit(ui);
        }
    }

    fn top_bar(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let entries = MENU.map(|action| {
            let (title, chord) = command(action);
            MenuEntry {
                chord: Some(chord),
                destructive: action == Action::Quit,
                ..MenuEntry::new(title)
            }
        });
        padded(ui, Length::Children, |ui| {
            ui.row(|ui| {
                if let Some(index) = ui.menu_button("Gallery", &entries).ran {
                    actions.push(MENU[index]);
                }
                ui.space(Length::Cells(1));
                let commands = ui.button("Commands…");
                ui.tooltip(commands, "ctrl+shift+p");
                if commands.clicked {
                    ui.open_palette();
                }
                for action in [Action::ResetView, Action::ClearEvents] {
                    ui.space(Length::Cells(1));
                    if tooltip_button(ui, action).clicked {
                        actions.push(action);
                    }
                }
                ui.space(Length::Fill(1));
                if self.figure.drawing() {
                    ui.spinner();
                    ui.label("Drawing");
                    ui.space(Length::Cells(2));
                }
                ui.toggle("Pointer moves", &mut self.events.pointer_moves);
                ui.space(Length::Cells(1));
                ui.toggle("Lock the widgets", &mut self.widgets.locked);
            });
        });
    }

    fn panes(&mut self, ui: &mut Ui) {
        let (widgets_pane, figure_pane, events_pane) =
            (self.widgets_pane, self.figure_pane, self.events_pane);
        let (widgets, figure, events) = (&mut self.widgets, &mut self.figure, &self.events);
        let signal = ui.panes(&mut self.tree, |ui, pane, part| {
            if part != PanePart::Content {
                return;
            }
            if pane.id == widgets_pane {
                widgets.build(ui, &mut figure.scheme);
            } else if pane.id == figure_pane {
                figure.build(ui);
            } else if pane.id == events_pane {
                events.build(ui);
            }
        });
        if let Some(id) = signal.close {
            self.tree.remove(id);
        }
    }

    fn run(&mut self, action: Action) {
        match action {
            Action::ResetView => self.figure.view = HOME,
            Action::ZoomIn => self.figure.view.zoom_by(ZOOM_STEP),
            Action::ZoomOut => self.figure.view.zoom_by(1.0 / ZOOM_STEP),
            Action::NextScheme => self.figure.scheme = (self.figure.scheme + 1) % SCHEMES.len(),
            Action::ClearEvents => self.events.lines.clear(),
            Action::LogPointerMoves => self.events.pointer_moves ^= true,
            Action::LockWidgets => self.widgets.locked ^= true,
            Action::Quit => self.asking = true,
        }
    }

    fn ask_to_quit(&mut self, ui: &mut Ui) {
        let choices = [
            Choice {
                label: "Quit",
                key: 'q',
                destructive: true,
            },
            Choice {
                label: "Cancel",
                key: 'c',
                destructive: false,
            },
        ];
        let id = ui.id("quit");
        let detail = "The view and the event log are not kept.";
        if let Some(answer) = ui.dialog(id, "Quit the gallery?", detail, &choices) {
            self.asking = false;
            if answer == Answer::Choice(0) {
                ui.close();
            }
        }
    }
}

/// The title and chord of the command that runs `action`.
fn command(action: Action) -> (&'static str, &'static str) {
    let (title, chord, _) = (COMMANDS.iter())
        .find(|(_, _, of)| *of == action)
        .expect("every action has a command");
    (title, chord)
}

/// A button titled after a command, with the command's chord as its tooltip.
fn tooltip_button(ui: &mut Ui, action: Action) -> Signal {
    let (title, chord) = command(action);
    let button = ui.button(title);
    ui.tooltip(button, chord);
    button
}

/// A box as wide as its parent, with the style's padding inside.
fn padded(ui: &mut Ui, height: Length, children: impl FnOnce(&mut Ui)) {
    let style = Style::small(ui.palette());
    let pad = style.px(ui, style.padding);
    let spec = Spec {
        width: Length::Fill(1),
        height,
        pad: [pad; 4],
        ..Spec::default()
    };
    ui.group(spec, children);
}

// ---

#[derive(Default)]
struct Widgets {
    locked: bool,
    name: String,
    width: f64,
    color: Rgba,
    notes: String,
    selected: usize,
    opened: Option<usize>,
}

impl Widgets {
    fn build(&mut self, ui: &mut Ui, scheme: &mut usize) {
        ui.disabled(self.locked, |ui| {
            padded(ui, Length::Fill(1), |ui| {
                let id = ui.id("name");
                if ui.field(id, &mut self.name, "name the rows").cancelled {
                    self.name.clear();
                }
                ui.row(|ui| {
                    ui.label("Colours");
                    ui.space(Length::Cells(1));
                    let names = SCHEMES.map(|(name, _)| name);
                    ui.dropdown(ui.id("scheme"), &names, scheme);
                });
                ui.row(|ui| {
                    ui.label("Width");
                    ui.space(Length::Cells(1));
                    ui.number(ui.id("width"), &mut self.width, 0.0..=20.0, 0.25);
                });
                ui.row(|ui| {
                    ui.label("Fill");
                    ui.space(Length::Cells(1));
                    ui.color(ui.id("fill"), &mut self.color);
                });
                ui.label("Notes");
                let notes = Spec {
                    width: Length::Fill(1),
                    height: Length::Cells(5),
                    ..Spec::default()
                };
                ui.group(notes, |ui| {
                    ui.editor(ui.id("notes"), &mut self.notes);
                });
                let opened = match self.opened {
                    Some(row) => format!("opened row {row}"),
                    None => "double click a row or press Enter on it".to_string(),
                };
                ui.label(&opened);
                self.list(ui);
            });
        });
    }

    /// The list of rows, as many rows high as fit below the other widgets.
    fn list(&mut self, ui: &mut Ui) {
        let area = ui.id("rows area");
        let style = Style::small(ui.palette());
        let row_height = style.px(ui, style.row).max(1);
        let rows = ui.rect(area).map_or(1, |rect| rect.height / row_height);
        let spec = Spec {
            id: area,
            width: Length::Fill(1),
            height: Length::Fill(1),
            ..Spec::default()
        };
        let name = if self.name.is_empty() {
            "row"
        } else {
            &self.name
        };
        let selected = &mut self.selected;
        let mut activated = None;
        ui.group(spec, |ui| {
            let id = ui.id("rows");
            let rows = rows.clamp(1, u16::MAX as i32) as u16;
            let signal = ui.list(id, ROWS, rows, selected, |ui, index| {
                ui.label(&format!("{name} {index}"));
            });
            activated = signal.activated;
        });
        if activated.is_some() {
            self.opened = activated;
        }
    }
}

// ---

#[derive(Default)]
struct Events {
    /// The events, newest first.
    lines: VecDeque<String>,
    pointer_moves: bool,
}

impl Events {
    fn record(&mut self, events: &[Event]) {
        for event in events {
            if matches!(event, Event::PointerMoved { .. }) && !self.pointer_moves {
                continue;
            }
            self.lines.push_front(format!("{event:?}"));
        }
        self.lines.truncate(EVENTS_KEPT);
    }

    fn build(&self, ui: &mut Ui) {
        padded(ui, Length::Fill(1), |ui| {
            if self.lines.is_empty() {
                ui.label("Type, click or scroll. The newest event is first.");
            }
            for line in &self.lines {
                ui.label(line);
            }
        });
    }
}

// ---

/// Where the figure is looked at.
#[derive(Clone, Copy, PartialEq, Debug)]
struct View {
    /// The point of the complex plane at the middle of the pane.
    center: (f64, f64),
    zoom: f64,
}

impl View {
    /// The width of one pixel in the complex plane, in a pane of `size`.
    fn step(&self, size: (u32, u32)) -> f64 {
        SPAN / (size.0.min(size.1).max(1) as f64 * self.zoom)
    }

    /// The point of the complex plane at the pane's top left corner.
    fn corner(&self, size: (u32, u32)) -> (f64, f64) {
        let step = self.step(size);
        (
            self.center.0 - size.0 as f64 / 2.0 * step,
            self.center.1 - size.1 as f64 / 2.0 * step,
        )
    }

    fn zoom_by(&mut self, factor: f64) {
        self.zoom = (self.zoom * factor).clamp(ZOOM_RANGE.0, ZOOM_RANGE.1);
    }

    /// Zooms by `factor`, keeping the point under pixel `at` where it is.
    fn zoom_at(&mut self, factor: f64, at: (f64, f64), size: (u32, u32)) {
        let (step, corner) = (self.step(size), self.corner(size));
        let under = (corner.0 + at.0 * step, corner.1 + at.1 * step);
        self.zoom_by(factor);
        let step = self.step(size);
        self.center = (
            under.0 + (size.0 as f64 / 2.0 - at.0) * step,
            under.1 + (size.1 as f64 / 2.0 - at.1) * step,
        );
    }
}

/// One figure for the worker to draw.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Job {
    size: (u32, u32),
    view: View,
    scheme: usize,
}

/// The Mandelbrot set, drawn on a worker thread and shown in its pane.
struct Figure {
    surface: Surface,
    view: View,
    scheme: usize,
    jobs: Sender<Job>,
    drawn: Receiver<(Job, Buffer)>,

    /// The last job sent to the worker.
    asked: Option<Job>,

    /// The job of the buffer the surface shows.
    shown: Option<Job>,
}

impl Figure {
    fn new(waker: Waker) -> Figure {
        let (jobs, inbox) = mpsc::channel::<Job>();
        let (outbox, drawn) = mpsc::channel();
        thread::spawn(move || {
            while let Ok(job) = inbox.recv() {
                let job = inbox.try_iter().last().unwrap_or(job);
                if outbox.send((job, draw(job))).is_err() {
                    return;
                }
                waker.wake();
            }
        });
        Figure {
            surface: Surface::new(),
            view: HOME,
            scheme: 0,
            jobs,
            drawn,
            asked: None,
            shown: None,
        }
    }

    /// Presents the newest buffer the worker drew, with the scheme and
    /// the zoom written in its corner.
    fn receive(&mut self, ui: &mut Ui) {
        if let Some((job, mut buffer)) = self.drawn.try_iter().last() {
            let caption = format!("{} ×{:.3}", SCHEMES[job.scheme].0, job.view.zoom);
            let margin = ui.text_size(&caption, Face::Chrome).height / 2;
            let at = Point {
                x: margin,
                y: margin,
            };
            let color = ui.palette().foreground;
            ui.draw_text(&mut buffer, at, Face::Chrome, color, &caption);
            self.surface.present(buffer);
            self.shown = Some(job);
        }
    }

    /// Whether the worker has a job whose buffer is not shown yet.
    fn drawing(&self) -> bool {
        self.asked.is_some() && self.asked != self.shown
    }

    fn build(&mut self, ui: &mut Ui) {
        let pane = ui.surface(&mut self.surface);
        let (signal, size) = (pane.signal, pane.size);
        if signal.double_clicked {
            self.view = HOME;
        }
        let step = self.view.step(size);
        self.view.center.0 -= signal.dragged.0 * step;
        self.view.center.1 -= signal.dragged.1 * step;
        if let Some(at) = signal.at
            && signal.scrolled.1 != 0.0
        {
            self.view
                .zoom_at(1.25f64.powf(-signal.scrolled.1), at, size);
        }

        let job = Job {
            size,
            view: self.view,
            scheme: self.scheme,
        };
        if size.0 > 0 && size.1 > 0 && self.asked != Some(job) {
            self.asked = Some(job);
            let _ = self.jobs.send(job);
        }
        if let Some(shown) = self.shown {
            let [x, y, width, height] = view_of(shown, job);
            self.surface.view(x, y, width, height);
        }
    }
}

/// The part of the buffer drawn for `shown` that `now` looks at, in
/// buffer pixels, so a pan or zoom moves the old figure until the new one
/// is drawn.
fn view_of(shown: Job, now: Job) -> [f64; 4] {
    let (shown_step, shown_corner) = (shown.view.step(shown.size), shown.view.corner(shown.size));
    let (step, corner) = (now.view.step(now.size), now.view.corner(now.size));
    [
        (corner.0 - shown_corner.0) / shown_step,
        (corner.1 - shown_corner.1) / shown_step,
        now.size.0 as f64 * step / shown_step,
        now.size.1 as f64 * step / shown_step,
    ]
}

fn draw(job: Job) -> Buffer {
    let (width, height) = job.size;
    let mut buffer = Buffer::new(width, height, Format::Rgba);
    let stride = buffer.stride();
    let pixels = buffer.pixels();
    let (step, corner) = (job.view.step(job.size), job.view.corner(job.size));
    let phase = SCHEMES[job.scheme].1;
    for y in 0..height as usize {
        let imaginary = corner.1 + (y as f64 + 0.5) * step;
        for x in 0..width as usize {
            let real = corner.0 + (x as f64 + 0.5) * step;
            let at = y * stride + x * 4;
            pixels[at..at + 4].copy_from_slice(&shade(escape(real, imaginary), phase));
        }
    }
    buffer
}

/// The smoothed count of iterations of z² + c before |z| passes 16, or
/// `None` when c looks to be inside the set.
fn escape(real: f64, imaginary: f64) -> Option<f64> {
    let (mut x, mut y) = (0.0f64, 0.0f64);
    for n in 0..MAX_ITERATIONS {
        let (xx, yy) = (x * x, y * y);
        if xx + yy > 256.0 {
            // n + 1 - log2(ln |z|), which runs on without steps between
            // one count and the next
            return Some(n as f64 + 1.0 - (0.5 * (xx + yy).ln()).log2());
        }
        y = 2.0 * x * y + imaginary;
        x = xx - yy + real;
    }
    None
}

/// The pixel for a count from `escape`: black inside the set, and outside
/// it each channel is 0.5 + 0.5 cos(2π (count / 25 + phase)).
fn shade(escape: Option<f64>, phase: [f64; 3]) -> [u8; 4] {
    let Some(count) = escape else {
        return [0, 0, 0, 255];
    };
    let channel = |phase: f64| ((0.5 + 0.5 * (TAU * (count / 25.0 + phase)).cos()) * 255.0) as u8;
    [channel(phase[0]), channel(phase[1]), channel(phase[2]), 255]
}
