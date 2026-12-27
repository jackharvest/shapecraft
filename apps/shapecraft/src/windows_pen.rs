//! Pens and fingers on Windows (Surface Pen), beside the mouse: the window system's own records, from our winit
//! (third_party/winit/PATCH.md), go through the touch model the Android app and the tablet use. The pen's tip draws, its
//! other end erases sketch curves and its side button undoes, unless Preferences ▸ Tablet says otherwise.

use egui::{Event, Key, Modifiers, Pos2};
use shapecraft_ui::ShapeCraftApp;
use shapecraft_ui::tablet::{NativeTouch, Pointer, PointerPhase, PointerTool};
use shapecraft_ui::workspace::toolbar::ToolKind;
use shapecraft_ui::workspace::{Tool, Workspace};
use winit::platform::windows::pointers::{self, Phase, Record, Tool as Kind};

/// Asks for the records; before the window opens, which is when Windows is told how fingers arrive.
pub fn listen() {
    pointers::record_touches(true);
}

pub struct Desktop {
    inner: ShapeCraftApp,
    touch: NativeTouch,
    pen: Pen,
    /// What came after a landing the view had yet to see, for the next frame.
    waiting: Vec<Record>,
    /// The tool the eraser took over from, given back once it's off the glass.
    erasing: Option<Tool>,
    lifted: bool,
}

impl Desktop {
    pub fn new(inner: ShapeCraftApp) -> Self {
        Self { inner, touch: NativeTouch::default(), pen: Pen::default(), waiting: Vec::new(), erasing: None, lifted: false }
    }
}

impl eframe::App for Desktop {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw: &mut egui::RawInput) {
        // The frame that saw the eraser lift is over.
        if std::mem::take(&mut self.lifted)
            && let Some(tool) = self.erasing.take()
            && let Some(ws) = self.inner.workspace()
            && matches!(ws.tool, Tool::Trim { .. })
        {
            ws.tool = tool;
        }
        drop_converted(&mut raw.events);
        let ppp = ctx.pixels_per_point();
        if let Some(ws) = self.inner.workspace() {
            self.pen.side_does = Side::named(&ws.settings.pen_side_button);
            self.pen.back_does = Back::named(&ws.settings.pen_back);
            self.pen.twice = ws.settings.pen_side_twice != "Nothing";
        }
        self.pen.now = raw.time.unwrap_or_else(|| ctx.input(|i| i.time));
        let mut list = Vec::new();
        let mut undos = 0;
        // Undos that waited for a second press come before what the pen does now.
        let mut waited = u32::from(self.pen.due());
        let mut twice = None;
        let mut records = std::mem::take(&mut self.waiting);
        records.extend(pointers::take());
        self.waiting = self.pen.not_yet(&mut records, ppp);
        if !self.waiting.is_empty() {
            ctx.request_repaint();
        }
        for r in records {
            let over = self.inner.workspace().map_or(Over::Panel, |ws| over(ws));
            let step = self.pen.take(r, ppp, over);
            undos += u32::from(step.undo);
            waited += u32::from(step.waited);
            twice = step.twice.or(twice);
            if let (Some(began), Some(ws)) = (step.began, self.inner.workspace()) {
                match began {
                    Stroke::Erase => {
                        let tool = std::mem::replace(&mut ws.tool, Tool::Idle);
                        ws.start_tool(ToolKind::Trim);
                        // A lift and the next touch in one frame: it's still the first tool that comes back.
                        self.erasing.get_or_insert(fresh(tool));
                        self.lifted = false;
                    }
                    // The pen draws in an empty sketch without picking a tool first.
                    Stroke::Draw if over == Over::Sketch && matches!(ws.tool, Tool::Idle) && empty_sketch(ws) => {
                        ws.start_tool(ToolKind::Line);
                    }
                    _ => {}
                }
            }
            if step.ended == Some(Stroke::Erase) {
                self.lifted = true;
                ctx.request_repaint();
            }
            list.extend(step.pointer);
        }
        self.pen.shown();
        self.touch.input_beside_mouse(raw, list, self.inner.workspace());
        let z = |shift| {
            let modifiers = Modifiers { ctrl: true, command: true, shift, ..Modifiers::NONE };
            [true, false].map(|pressed| Event::Key { key: Key::Z, physical_key: None, pressed, repeat: false, modifiers })
        };
        for _ in 0..waited {
            raw.events.splice(0..0, z(false));
        }
        for _ in 0..undos {
            raw.events.extend(z(false));
        }
        if let (Some(at), Some(ws)) = (twice, self.inner.workspace()) {
            match ws.settings.pen_side_twice.clone().as_str() {
                "Undo" => raw.events.extend(z(false)),
                "Redo" => raw.events.extend(z(true)),
                does => ws.pen_button_twice(does, at),
            }
            ctx.request_repaint();
        }
        if let Some(wait) = self.pen.waits() {
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(wait));
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.inner.logic(ctx, frame);
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        self.inner.ui(ui, frame);
        let over_view = self.inner.workspace().is_some_and(|ws| ws.viewport_hot);
        self.touch.after_frame(ui.ctx(), over_view);
    }

    fn on_exit(&mut self) {
        self.inner.on_exit();
    }
}

fn over(ws: &Workspace) -> Over {
    match (ws.viewport_hot, ws.session.active_sketch.is_some()) {
        (false, _) => Over::Panel,
        (true, true) => Over::Sketch,
        (true, false) => Over::Model,
    }
}

fn empty_sketch(ws: &Workspace) -> bool {
    ws.session.active_sketch().is_some_and(|sk| sk.entities.is_empty())
}

/// The tool ready for a new shape: what it had begun may be erased by the time it's back.
fn fresh(tool: Tool) -> Tool {
    match tool {
        Tool::Line { .. } => Tool::Line { first: None, last: None },
        Tool::Trim { .. } => Tool::Idle,
        tool => tool,
    }
}

/// Drops winit's touches and the pointer events egui made of each: the records say the same with their tool. The mouse's
/// own events stay.
fn drop_converted(events: &mut Vec<Event>) {
    let mut touch: Option<Pos2> = None;
    events.retain(|e| match e {
        Event::Touch { pos, .. } => {
            touch = Some(*pos);
            false
        }
        Event::PointerMoved(p) | Event::PointerButton { pos: p, .. } if touch == Some(*p) => false,
        Event::PointerGone if touch.is_some() => false,
        _ => {
            touch = None;
            true
        }
    });
}

/// What is under the pointer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Over {
    Panel,
    Sketch,
    Model,
}

/// What a touch does, settled as it lands: the pen's flags may change before it lifts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stroke {
    Draw,
    Erase,
    /// The side button is held, or the eraser is on something it can't erase.
    Nothing,
}

/// What the side button does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Side {
    #[default]
    Undo,
    RightClick,
    /// The tip erases while it's held.
    Erase,
    Nothing,
}

impl Side {
    fn named(name: &str) -> Self {
        match name {
            "Right-click" => Self::RightClick,
            "Erase" => Self::Erase,
            "Nothing" => Self::Nothing,
            _ => Self::Undo,
        }
    }
}

/// What the end opposite the tip does. On a panel it always clicks.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Back {
    #[default]
    Erase,
    Undo,
    Draw,
    Nothing,
}

impl Back {
    fn named(name: &str) -> Self {
        match name {
            "Undo" => Self::Undo,
            "Draw" => Self::Draw,
            "Nothing" => Self::Nothing,
            _ => Self::Erase,
        }
    }
}

/// The right button, as the touch model numbers them.
const RIGHT: u8 = 2;

/// What one record comes to.
#[derive(Debug, Default)]
struct Step {
    pointer: Option<Pointer>,
    began: Option<Stroke>,
    ended: Option<Stroke>,
    undo: bool,
    /// An undo that waited for a second press, before what this record does.
    waited: bool,
    /// The side button was pressed the second time in a row, with the pen here.
    twice: Option<Pos2>,
}

/// The pens and fingers in reach of the screen.
#[derive(Default)]
struct Pen {
    /// Where each was last, and what it's doing if it touches.
    seen: Vec<(u64, PointerTool, Pos2, Option<Stroke>)>,
    side: bool,
    /// The side button is down, whatever it does.
    button: bool,
    /// Two quick presses of it do something of their own.
    twice: bool,
    /// The time of this frame, of the last press a second one may follow, and whether that one's undo still waits.
    now: f64,
    pressed: Option<f64>,
    undo_waits: bool,
    /// The side button is down as a right-click.
    right: bool,
    side_does: Side,
    back_does: Back,
    /// Where the pen was in the last frame: the view knows what is under it there.
    aimed: Option<Pos2>,
}

impl Pen {
    /// How far from where it was last seen (points) the pen may land and still be over the same thing.
    const NEAR: f32 = 8.0;
    /// How soon a second press of the side button makes two, in seconds.
    const TWICE: f64 = 0.35;

    /// How long the waiting undo still waits.
    fn waits(&self) -> Option<f64> {
        let since = self.pressed.filter(|_| self.undo_waits)?;
        Some((since + Self::TWICE - self.now).max(0.0))
    }

    /// No second press came in time: the first one's undo goes ahead.
    fn due(&mut self) -> bool {
        self.waits().is_some_and(|w| w <= 0.0) && std::mem::take(&mut self.undo_waits)
    }

    /// A pen that lands where the view hasn't seen it hovers there for a frame first, so what it lands on is known: takes
    /// the landing and what follows it out of `records`, for the next frame.
    fn not_yet(&self, records: &mut Vec<Record>, ppp: f32) -> Vec<Record> {
        let new = |r: &Record| {
            let at = egui::pos2(r.x / ppp, r.y / ppp);
            r.phase == Phase::Down && r.tool != Kind::Finger && self.aimed.is_none_or(|a| a.distance(at) > Self::NEAR)
        };
        let Some(i) = records.iter().position(new) else { return Vec::new() };
        let later = records.split_off(i);
        records.extend(later.first().map(|r| Record { phase: Phase::Hover, ..*r }));
        later
    }

    /// The frame has these positions.
    fn shown(&mut self) {
        self.aimed = self.seen.iter().rfind(|s| s.1 == PointerTool::Pen).map(|s| s.2);
    }

    /// One of winit's records, in points.
    fn take(&mut self, r: Record, ppp: f32, over: Over) -> Step {
        let mut step = Step::default();
        let before = self.seen.iter().position(|s| s.0 == r.id).map(|i| self.seen.swap_remove(i));
        let held = before.and_then(|b| b.3);
        // Gone (the record says neither what nor where): a stroke it was making is cancelled.
        if r.phase == Phase::HoverExit {
            let Some((id, tool, pos, _)) = before else { return step };
            self.side &= tool != PointerTool::Pen;
            self.button &= tool != PointerTool::Pen;
            step.ended = held;
            let right = tool == PointerTool::Pen && std::mem::take(&mut self.right);
            let phase = if held.is_some() || right { PointerPhase::Cancel } else { PointerPhase::Leave };
            let button = if right { RIGHT } else { 0 };
            step.pointer = (right || held != Some(Stroke::Nothing)).then_some(Pointer { tool, id: id as i64, phase, pos, button });
            return step;
        }
        let tool = if r.tool == Kind::Finger { PointerTool::Finger } else { PointerTool::Pen };
        let pos = egui::pos2(r.x / ppp, r.y / ppp);
        let was_right = self.right;
        if tool == PointerTool::Pen {
            let button = r.buttons & pointers::STYLUS_PRIMARY != 0;
            let side = button && self.side_does != Side::Nothing;
            // Pressed, above the glass or on it, but not squeezed by accident in the middle of a stroke.
            let mut pressed = button && !self.button && matches!(held, None | Some(Stroke::Nothing));
            if pressed && self.twice {
                let second = self.pressed.take().is_some_and(|t| self.now - t <= Self::TWICE);
                if second {
                    // Both presses are this one thing: the first one's undo never happens.
                    self.undo_waits = false;
                    step.twice = Some(pos);
                    pressed = false;
                } else {
                    // One whose time is up in this very frame.
                    step.waited = std::mem::take(&mut self.undo_waits);
                    self.pressed = Some(self.now);
                    self.undo_waits = self.side_does == Side::Undo;
                }
            }
            step.undo = pressed && self.side_does == Side::Undo && !self.undo_waits;
            self.right = side && self.side_does == Side::RightClick && (self.right || pressed);
            self.side = side;
            self.button = button;
        }
        let mut now = held;
        let phase = match r.phase {
            Phase::Down => {
                let erase = if over == Over::Sketch { Stroke::Erase } else { Stroke::Nothing };
                let side = tool == PointerTool::Pen && self.side;
                let stroke = match (r.tool, self.back_does) {
                    _ if side && self.side_does != Side::Erase => Stroke::Nothing,
                    _ if over == Over::Panel => Stroke::Draw,
                    _ if side => erase,
                    (Kind::Eraser, Back::Erase) => erase,
                    (Kind::Eraser, Back::Undo) => {
                        step.undo = true;
                        Stroke::Nothing
                    }
                    (Kind::Eraser, Back::Nothing) => Stroke::Nothing,
                    _ => Stroke::Draw,
                };
                // A new stroke isn't what the waiting undo is for.
                if stroke != Stroke::Nothing {
                    step.waited |= std::mem::take(&mut self.undo_waits);
                    self.pressed = None;
                }
                step.began = Some(stroke);
                now = Some(stroke);
                PointerPhase::Down
            }
            Phase::Move if held.is_some() => PointerPhase::Move,
            Phase::Up | Phase::Cancel if held.is_some() => {
                step.ended = held;
                now = None;
                if r.phase == Phase::Up { PointerPhase::Up } else { PointerPhase::Cancel }
            }
            // A lift that never came.
            Phase::Hover if held.is_some() => {
                step.ended = held;
                now = None;
                PointerPhase::Cancel
            }
            _ => PointerPhase::Hover,
        };
        self.seen.push((r.id, tool, pos, now));
        // The side button as a right-click: down, dragged and up, whether the tip touches or not.
        let right = match (was_right, self.right) {
            _ if tool != PointerTool::Pen => None,
            (false, true) => Some(PointerPhase::Down),
            (true, true) => Some(PointerPhase::Move),
            (true, false) => Some(PointerPhase::Up),
            (false, false) => None,
        };
        if let Some(phase) = right {
            step.pointer = Some(Pointer { tool, id: r.id as i64, phase, pos, button: RIGHT });
        } else if now.or(step.ended) != Some(Stroke::Nothing) {
            step.pointer = Some(Pointer { tool, id: r.id as i64, phase, pos, button: 0 });
        }
        step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDE: u32 = pointers::STYLUS_PRIMARY;

    fn record(tool: Kind, phase: Phase, buttons: u32) -> Record {
        Record { tool, id: 7, phase, x: 20.0, y: 40.0, pressure: 0.0, buttons, button: 0, scroll: (0.0, 0.0) }
    }

    /// The pointer phases these records come to, and how many undos.
    fn run(over: Over, records: &[(Kind, Phase, u32)]) -> (Vec<PointerPhase>, usize) {
        let mut pen = Pen::default();
        let steps: Vec<Step> = records.iter().map(|(t, p, b)| pen.take(record(*t, *p, *b), 2.0, over)).collect();
        (steps.iter().filter_map(|s| s.pointer.map(|p| p.phase)).collect(), steps.iter().filter(|s| s.undo).count())
    }

    #[test]
    fn the_tip_hovers_draws_and_leaves() {
        use PointerPhase as P;
        let pen = Kind::Stylus;
        let gone = (Kind::Unknown, Phase::HoverExit, 0);
        let all = [(pen, Phase::Hover, 0), (pen, Phase::Down, 0), (pen, Phase::Move, 0), (pen, Phase::Up, 0), gone];
        assert_eq!(run(Over::Sketch, &all), (vec![P::Hover, P::Down, P::Move, P::Up, P::Leave], 0));
        // In points, not pixels.
        let at = Pen::default().take(record(pen, Phase::Down, 0), 2.0, Over::Sketch).pointer.map(|p| p.pos);
        assert_eq!(at, Some(egui::pos2(10.0, 20.0)));
        // Taken away in the middle of a stroke, or its lift never told: the stroke is cancelled, once.
        assert_eq!(run(Over::Sketch, &[(pen, Phase::Down, 0), gone]).0, [P::Down, P::Cancel]);
        let no_lift = [(pen, Phase::Down, 0), (pen, Phase::Hover, 0), (pen, Phase::Hover, 0)];
        assert_eq!(run(Over::Sketch, &no_lift).0, [P::Down, P::Cancel, P::Hover]);
    }

    #[test]
    fn the_side_button_undoes_once_and_never_draws() {
        use PointerPhase as P;
        let pen = Kind::Stylus;
        // Clicked above the glass.
        let click = [(pen, Phase::Hover, 0), (pen, Phase::Hover, SIDE), (pen, Phase::Hover, SIDE), (pen, Phase::Hover, 0)];
        assert_eq!(run(Over::Sketch, &click).1, 1);
        // Held while tapping: still one, and no stroke, though it's let go before the lift.
        let tap = [(pen, Phase::Hover, SIDE), (pen, Phase::Down, SIDE), (pen, Phase::Move, 0), (pen, Phase::Up, 0), (pen, Phase::Hover, 0)];
        assert_eq!(run(Over::Sketch, &tap), (vec![P::Hover, P::Hover], 1));
        assert_eq!(run(Over::Sketch, &[(pen, Phase::Down, SIDE), (pen, Phase::Up, SIDE)]), (vec![], 1));
        // Squeezed while drawing: the stroke goes on.
        let squeeze = [(pen, Phase::Down, 0), (pen, Phase::Move, SIDE), (pen, Phase::Up, 0)];
        assert_eq!(run(Over::Sketch, &squeeze), (vec![P::Down, P::Move, P::Up], 0));
        // Twice is two.
        assert_eq!(run(Over::Model, &[(pen, Phase::Hover, SIDE), (pen, Phase::Hover, 0), (pen, Phase::Hover, SIDE)]).1, 2);
    }

    #[test]
    fn the_other_end_erases_in_a_sketch_and_never_draws_elsewhere() {
        let end = Kind::Eraser;
        let mut pen = Pen::default();
        assert_eq!(pen.take(record(end, Phase::Down, 0), 2.0, Over::Sketch).began, Some(Stroke::Erase));
        // Windows may already call it the tip as it lifts.
        assert_eq!(pen.take(record(Kind::Stylus, Phase::Up, 0), 2.0, Over::Sketch).ended, Some(Stroke::Erase));
        assert_eq!(run(Over::Model, &[(end, Phase::Down, 0), (end, Phase::Move, 0), (end, Phase::Up, 0)]).0, []);
        let tap = [(end, Phase::Down, 0), (end, Phase::Up, 0)];
        assert_eq!(run(Over::Panel, &tap).0, [PointerPhase::Down, PointerPhase::Up], "a button still clicks");
    }

    #[test]
    fn the_side_button_does_what_preferences_say() {
        use PointerPhase as P;
        let pen = Kind::Stylus;
        let with = |side: &str, records: &[(Kind, Phase, u32)]| {
            let mut pen = Pen { side_does: Side::named(side), ..Pen::default() };
            records.iter().map(|(t, p, b)| pen.take(record(*t, *p, *b), 2.0, Over::Sketch)).collect::<Vec<_>>()
        };
        let says = |steps: &[Step]| steps.iter().filter_map(|s| s.pointer.map(|p| (p.phase, p.button))).collect::<Vec<_>>();
        // A right-click above the glass, or with a tap while it's held; with the pen taken away it doesn't stay down.
        let click = [(pen, Phase::Hover, 0), (pen, Phase::Hover, SIDE), (pen, Phase::Hover, SIDE), (pen, Phase::Hover, 0)];
        let steps = with("Right-click", &click);
        assert_eq!(says(&steps), [(P::Hover, 0), (P::Down, 2), (P::Move, 2), (P::Up, 2)]);
        assert!(steps.iter().all(|s| !s.undo));
        let tap = [(pen, Phase::Down, SIDE), (pen, Phase::Move, SIDE), (pen, Phase::Up, SIDE), (pen, Phase::Hover, 0)];
        assert_eq!(says(&with("Right-click", &tap)), [(P::Down, 2), (P::Move, 2), (P::Move, 2), (P::Up, 2)]);
        let away = [(pen, Phase::Hover, SIDE), (Kind::Unknown, Phase::HoverExit, 0)];
        assert_eq!(says(&with("Right-click", &away)), [(P::Down, 2), (P::Cancel, 2)]);
        // Erases while it's held.
        let steps = with("Erase", &tap);
        assert_eq!(steps[0].began, Some(Stroke::Erase));
        assert_eq!(says(&steps), [(P::Down, 0), (P::Move, 0), (P::Up, 0), (P::Hover, 0)]);
        // Nothing: as if it weren't there.
        let steps = with("Nothing", &tap);
        assert_eq!(steps[0].began, Some(Stroke::Draw));
        assert!(steps.iter().all(|s| !s.undo));
        assert_eq!(Side::named("anything else"), Side::Undo);
    }

    /// Two quick presses are one thing of their own, and a single one still undoes, once it's clear it is single.
    #[test]
    fn the_side_button_pressed_twice() {
        let press = |pen: &mut Pen, now: f64| {
            pen.now = now;
            let step = pen.take(record(Kind::Stylus, Phase::Hover, SIDE), 2.0, Over::Sketch);
            pen.take(record(Kind::Stylus, Phase::Hover, 0), 2.0, Over::Sketch);
            step
        };
        let new = |side: &str| Pen { side_does: Side::named(side), twice: true, ..Pen::default() };
        let mut pen = new("Undo");
        let one = press(&mut pen, 1.0);
        assert!(!one.undo && !one.waited && one.twice.is_none() && !pen.due() && pen.waits().is_some());
        let two = press(&mut pen, 1.2);
        assert_eq!((two.undo, two.waited, two.twice), (false, false, Some(egui::pos2(10.0, 20.0))));
        pen.now = 5.0;
        assert!(!pen.due(), "no undo was left behind");
        // Alone, it undoes once, a moment later.
        press(&mut pen, 6.0);
        pen.now = 6.2;
        assert!(!pen.due());
        pen.now = 6.4;
        assert!(pen.due() && !pen.due() && pen.waits().is_none());
        // Three make two and one; two slow ones are two single ones.
        assert_eq!([7.0, 7.1, 7.2].map(|t| press(&mut pen, t).twice.is_some()), [false, true, false]);
        pen.now = 8.0;
        assert!(pen.due());
        let slow = [9.0, 9.5].map(|t| press(&mut pen, t));
        assert!(slow.iter().all(|s| s.twice.is_none()) && slow[1].waited && !slow[1].undo);
        // A stroke begun meanwhile comes after the undo, and ends the wait.
        press(&mut pen, 20.0);
        let down = pen.take(record(Kind::Stylus, Phase::Down, 0), 2.0, Over::Sketch);
        assert!(down.waited && down.began == Some(Stroke::Draw) && pen.waits().is_none());
        pen.take(record(Kind::Stylus, Phase::Up, 0), 2.0, Over::Sketch);
        // The second press is no right-click, and with nothing on a single press two still count.
        let mut pen = new("Right-click");
        assert_eq!(press(&mut pen, 1.0).pointer.map(|p| p.button), Some(RIGHT));
        let two = press(&mut pen, 1.2);
        assert_eq!((two.twice.is_some(), two.pointer.map(|p| p.button)), (true, Some(0)));
        let mut pen = new("Nothing");
        press(&mut pen, 1.0);
        assert!(press(&mut pen, 1.2).twice.is_some());
        // Not mapped: the undo doesn't wait.
        let mut pen = Pen::default();
        assert!(press(&mut pen, 1.0).undo && press(&mut pen, 1.1).undo);
    }

    #[test]
    fn the_other_end_does_what_preferences_say() {
        let with = |back: &str, over| {
            let mut pen = Pen { back_does: Back::named(back), ..Pen::default() };
            let step = pen.take(record(Kind::Eraser, Phase::Down, 0), 2.0, over);
            (step.began, step.undo)
        };
        assert_eq!(with("Undo", Over::Sketch), (Some(Stroke::Nothing), true));
        assert_eq!(with("Undo", Over::Model), (Some(Stroke::Nothing), true));
        assert_eq!(with("Draw", Over::Sketch), (Some(Stroke::Draw), false));
        assert_eq!(with("Nothing", Over::Sketch), (Some(Stroke::Nothing), false));
        assert_eq!(with("anything else", Over::Sketch), (Some(Stroke::Erase), false));
        for back in ["Erase", "Undo", "Draw", "Nothing"] {
            assert_eq!(with(back, Over::Panel), (Some(Stroke::Draw), false), "a button still clicks");
        }
    }

    #[test]
    fn a_pen_that_lands_unseen_hovers_a_frame_first() {
        let mut pen = Pen::default();
        let stroke = [(Kind::Eraser, Phase::Down), (Kind::Eraser, Phase::Move), (Kind::Eraser, Phase::Up)];
        let mut now: Vec<Record> = stroke.iter().map(|(t, p)| record(*t, *p, 0)).collect();
        let phases = |list: &[Record]| list.iter().map(|r| r.phase).collect::<Vec<_>>();
        let mut later = pen.not_yet(&mut now, 2.0);
        assert_eq!((phases(&now), phases(&later)), (vec![Phase::Hover], vec![Phase::Down, Phase::Move, Phase::Up]));
        for r in now {
            pen.take(r, 2.0, Over::Panel);
        }
        pen.shown();
        // The next frame it goes through, and so does the next touch beside it.
        assert!(pen.not_yet(&mut later, 2.0).is_empty());
        assert_eq!(later.len(), 3);
        assert!(pen.not_yet(&mut vec![Record { x: 24.0, ..record(Kind::Stylus, Phase::Down, 0) }], 2.0).is_empty());
        // Not one across the screen; a finger never waits.
        assert_eq!(pen.not_yet(&mut vec![Record { x: 900.0, ..record(Kind::Stylus, Phase::Down, 0) }], 2.0).len(), 1);
        assert!(Pen::default().not_yet(&mut vec![record(Kind::Finger, Phase::Down, 0)], 2.0).is_empty());
    }

    #[test]
    fn a_finger_is_a_finger() {
        let step = Pen::default().take(record(Kind::Finger, Phase::Down, 0), 1.0, Over::Sketch);
        assert_eq!(step.pointer.map(|p| p.tool), Some(PointerTool::Finger));
    }

    #[test]
    fn only_the_mouses_own_events_stay() {
        let (pen, mouse) = (egui::pos2(10.0, 20.0), egui::pos2(300.0, 5.0));
        let touch = |phase| Event::Touch { device_id: egui::TouchDeviceId(1), id: egui::TouchId(7), phase, pos: pen, force: None };
        let button = |pos, pressed| Event::PointerButton { pos, button: egui::PointerButton::Primary, pressed, modifiers: Modifiers::NONE };
        let mut events = vec![
            touch(egui::TouchPhase::Start),
            Event::PointerMoved(pen),
            button(pen, true),
            Event::PointerMoved(mouse),
            button(mouse, true),
            touch(egui::TouchPhase::End),
            button(pen, false),
            Event::PointerGone,
            Event::PointerGone,
        ];
        drop_converted(&mut events);
        assert_eq!(events, [Event::PointerMoved(mouse), button(mouse, true)]);
    }
}
