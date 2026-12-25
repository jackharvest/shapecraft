//! The pen off the glass: what it was drawing is over, and nothing is taken from where it hovers.

use egui::{PointerButton, Response, Ui};
use shapecraft_doc::SketchPlane;
use shapecraft_render::{Overlay, Rgba};

use super::snap::slot_ends;
use crate::workspace::Workspace;
use crate::workspace::tools::Tool;

/// How far off a point the pen may come down and still mean it (points): a hand doesn't find one spot twice, and the
/// point may have snapped a little way from where the pen placed it.
pub(super) const SAME_POINT: f32 = 24.0;

impl Workspace {
    /// After the view's clicks and drags: once the pen that pressed on the view is up again, however that came about (a
    /// tap, a stroke of nearly no length, one the system cut short), nothing of it is left waiting. The tool stays armed.
    pub(super) fn drop_unfinished_stroke(&mut self, ui: &Ui, view: &Response) {
        let down = ui.input(|i| i.pointer.primary_down());
        let on_view = down && view.is_pointer_button_down_on() || view.clicked() || view.drag_stopped_by(PointerButton::Primary);
        if self.pen_input && on_view && !self.pen_nav_press {
            self.pen_on_view = true;
        }
        if down || !std::mem::take(&mut self.pen_on_view) {
            return;
        }
        // A stroke still running here never saw its end.
        if !self.drop_pen_stroke() {
            self.sketch_drag = None;
            self.pen_stroke.clear();
        }
        self.drop_begun_shape();
    }

    /// The pen is what draws, also while fingers move the view in between.
    pub(in crate::workspace) fn by_pen(&self) -> bool {
        self.pen_input || self.pen_aimed && self.finger_moves_only()
    }

    /// The pen is off the glass and no value is being typed: a shape begun shows as it was left, and nothing is taken
    /// from where the pen hovers.
    pub(in crate::workspace) fn pen_lifted(&self) -> bool {
        self.by_pen() && !self.pen_on_view && self.numeric.is_none()
    }

    /// The shape being drawn as far as its points are placed, going to no pointer.
    pub(super) fn draw_placed(&self, plane: SketchPlane, color: Rgba, out: &mut Vec<Overlay>) {
        let placed = self.tool.placed();
        let through = match &self.tool {
            Tool::Spline { control: true, .. } => shapecraft_doc::bspline_points(&placed, 16),
            Tool::Spline { .. } => shapecraft_doc::spline_points(&placed, &[], true, 16),
            Tool::Slot { middle, a: Some(a), b: Some(b), .. } => <[_; 2]>::from(slot_ends(*middle, *a, *b)).to_vec(),
            _ => placed.clone(),
        };
        for w in through.windows(2) {
            out.push(Overlay::Line { a: plane.to_world(w[0]), b: plane.to_world(w[1]), color, width: 1.5 });
        }
        for p in placed {
            out.push(Overlay::Point { p: plane.to_world(p), color: Rgba::hex(0x2e68ff), size: 5.5 });
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(super) mod tests {
    use egui::{Pos2, pos2, vec2};
    use shapecraft_doc::{Pick, SketchEntity};
    use shapecraft_render::{Overlay, Rgba};

    use super::super::in_app::{button, drag, frame, sketch_with, tap};
    use crate::tablet::{NativeTouch, Pointer, PointerPhase, PointerTool};
    use crate::workspace::tools::PointShape;
    use crate::workspace::{Tool, Workspace};

    pub const LINE: Tool = Tool::Line { first: None, last: None };
    pub const CURVE: Tool = Tool::Spline { points: Vec::new(), control: false };
    /// The one tool that takes taps as well as a stroke.
    pub const THREE: Tool = Tool::ByPoints { shape: PointShape::Circle3, pts: Vec::new() };
    pub const A: Pos2 = pos2(600.0, 400.0);
    pub const B: Pos2 = pos2(800.0, 460.0);
    pub const C: Pos2 = pos2(700.0, 300.0);
    const PREVIEW: Rgba = Rgba::hex(0xe8a23a);

    /// A pen and fingers on this computer's screen, through the router the real ones go through.
    pub struct Glass {
        pub ctx: egui::Context,
        pub ws: Workspace,
        touch: NativeTouch,
    }

    impl Glass {
        /// An empty sketch with `tool` in hand. (A test makes many: they share one context, whose fonts take a while.)
        pub fn new(tool: Tool) -> Self {
            thread_local!(static CTX: egui::Context = egui::Context::default());
            let ctx = CTX.with(Clone::clone);
            ctx.memory_mut(|m| *m = egui::Memory::default());
            let kernel = std::sync::Arc::new(shapecraft_kernel_occt::OcctKernel::new());
            let mut ws = Workspace::new(shapecraft_engine::Session::new(kernel, "Pen"), crate::settings::Settings::default());
            ws.session.execute("sketch", &serde_json::json!({"plane": "xy"})).unwrap();
            ws.settings.animate_camera = false;
            // (What the last one held is let go.)
            for events in [vec![button(Pos2::ZERO, false), egui::Event::PointerGone], Vec::new(), Vec::new()] {
                frame(&ctx, &mut ws, events);
            }
            ws.tool = tool;
            Self { ctx, ws, touch: NativeTouch::default() }
        }

        pub fn frame(&mut self, tool: PointerTool, does: &[(PointerPhase, Pos2)]) {
            let id = if tool == PointerTool::Pen { 1 } else { 2 };
            self.goes(does.iter().map(|(phase, pos)| Pointer { tool, id, phase: *phase, pos: *pos, button: 0 }).collect(), Vec::new());
        }

        fn goes(&mut self, all: Vec<Pointer>, events: Vec<egui::Event>) {
            let screen_rect = Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0)));
            let mut raw = egui::RawInput { screen_rect, events, ..Default::default() };
            self.touch.input(&mut raw, Some(all), Some(&mut self.ws));
            let ws = &mut self.ws;
            self.ctx.run_ui(raw, |ui| ws.ui(ui, None)).textures_delta.clear();
            self.touch.after_frame(&self.ctx, self.ws.viewport_hot);
        }

        /// A key of the keyboard, whatever the pen is doing.
        pub fn press(&mut self, key: egui::Key) {
            for pressed in [true, false] {
                self.goes(
                    Vec::new(),
                    vec![egui::Event::Key { key, physical_key: None, pressed, repeat: false, modifiers: Default::default() }],
                );
            }
        }

        /// A click of the mouse.
        pub fn click(&mut self, at: Pos2) {
            tap(&self.ctx, &mut self.ws, at);
        }

        pub fn pen(&mut self, phase: PointerPhase, at: Pos2) {
            self.frame(PointerTool::Pen, &[(phase, at)]);
        }

        pub fn down(&mut self, at: Pos2) {
            self.pen(PointerPhase::Hover, at);
            self.pen(PointerPhase::Down, at);
        }

        /// A place every 6 points, and four of them a frame, as a real pen sends them.
        pub fn slide(&mut self, from: Pos2, to: Pos2) {
            let n = (from.distance(to) / 6.0).ceil().max(4.0);
            let does: Vec<_> = (1..=n as usize).map(|k| (PointerPhase::Move, from + (to - from) * (k as f32 / n))).collect();
            for some in does.chunks(4) {
                self.frame(PointerTool::Pen, some);
            }
        }

        /// Lifts the pen, which then hovers somewhere else.
        pub fn lift(&mut self, at: Pos2) {
            self.pen(PointerPhase::Up, at);
            self.hover();
        }

        pub fn hover(&mut self) {
            for k in 0..4 {
                self.pen(PointerPhase::Hover, pos2(700.0 + 20.0 * k as f32, 600.0));
            }
        }

        pub fn tap(&mut self, at: Pos2) {
            self.down(at);
            self.lift(at);
        }

        /// The pen pulled along these places, still down.
        pub fn pull(&mut self, along: &[Pos2]) {
            self.down(along[0]);
            for w in along.windows(2) {
                self.slide(w[0], w[1]);
            }
        }

        pub fn stroke(&mut self, along: &[Pos2]) {
            self.pull(along);
            self.lift(along[along.len() - 1]);
        }

        pub fn act(&mut self, id: &'static str) {
            self.ws.act(crate::workspace::toolbar::Action::Command(id), "");
            self.hover();
        }

        pub fn made(&self) -> Vec<SketchEntity> {
            self.ws.session.active_sketch().unwrap().entities.clone()
        }

        /// The tool is in hand and nothing is begun with it.
        pub fn ready(&self, armed: &Tool, how: &str) {
            assert_eq!(format!("{:?}", self.ws.tool), format!("{armed:?}"), "{how}");
            assert!(self.ws.sketch_drag.is_none() && self.ws.pen_stroke.begun.is_none(), "{armed:?}, {how}");
            assert!(self.ws.numeric.is_none() && self.ws.line_len.is_none(), "{armed:?}, {how}");
        }

        /// Nothing was made either.
        pub fn cancelled(&self, armed: &Tool, how: &str) {
            self.ready(armed, how);
            assert!(self.made().is_empty(), "{armed:?}, {how}: {:?}", self.made());
        }
    }

    /// Every drawing tool.
    pub fn tools() -> Vec<Tool> {
        let by = |shape| Tool::ByPoints { shape, pts: Vec::new() };
        let slot = |middle| Tool::Slot { middle, a: None, b: None, length: None, radius: None };
        vec![
            LINE,
            Tool::Rectangle { first: None },
            Tool::Rect3 { a: None, b: None },
            Tool::Circle { center: None },
            by(PointShape::Circle2),
            THREE,
            by(PointShape::EllipseBox),
            Tool::Polygon { center: None },
            Tool::Ellipse { center: None, major: None },
            slot(false),
            slot(true),
            Tool::Arc { a: None, b: None },
            CURVE,
            Tool::Spline { points: Vec::new(), control: true },
        ]
    }

    fn takes_taps(tool: &Tool) -> bool {
        matches!(tool, Tool::ByPoints { shape: PointShape::Circle3, .. })
    }

    /// The lines of the shape being drawn.
    fn rubber(ws: &Workspace) -> Vec<String> {
        let mine = |o: &Overlay| matches!(o, Overlay::Line { color, .. } if *color == PREVIEW);
        ws.overlays().iter().filter(|o| mine(o)).map(|o| format!("{o:?}")).collect()
    }

    /// What marks the place `at`: dots, and the rings of a point it snaps to.
    fn marks(ws: &Workspace, at: Pos2) -> (usize, usize) {
        let near = |p: glam::DVec3| ws.to_screen(p).is_some_and(|q| q.distance(at) < 12.0);
        ws.overlays().iter().fold((0, 0), |(dots, rings), o| match *o {
            Overlay::Point { p, .. } if near(p) => (dots + 1, rings),
            Overlay::Dot { p, .. } if near(p) => (dots, rings + 1),
            _ => (dots, rings),
        })
    }

    #[test]
    fn a_shape_only_begun_is_dropped_when_the_pen_lifts() {
        for tool in tools() {
            let mut g = Glass::new(tool.clone());
            let steps = g.ws.session.undo_depth();
            if !takes_taps(&tool) {
                g.tap(A);
                g.cancelled(&tool, "a tap");
                g.tap(B);
                g.cancelled(&tool, "a second tap elsewhere");
                // Down and up within one frame.
                g.frame(PointerTool::Pen, &[(PointerPhase::Down, A), (PointerPhase::Up, A)]);
                g.hover();
                g.cancelled(&tool, "a very quick tap");
                g.stroke(&[A, A + vec2(9.0, 5.0)]);
                g.cancelled(&tool, "a tap that slipped");
                g.down(A);
                g.pen(PointerPhase::Cancel, A);
                g.hover();
                g.cancelled(&tool, "a tap cut short");
            }
            // Out and back to where it began: no size.
            g.pull(&[A, B]);
            assert!(g.ws.tool.without_pending().is_some(), "{tool:?} shows while the pen is down");
            g.slide(B, A + vec2(2.0, 1.0));
            g.lift(A + vec2(2.0, 1.0));
            g.cancelled(&tool, "back to its start");
            // The system takes the pen away half way.
            g.pull(&[A, B]);
            g.pen(PointerPhase::Cancel, B);
            g.hover();
            g.cancelled(&tool, "cut short");
            assert_eq!(g.ws.session.undo_depth(), steps, "{tool:?}: nothing to undo");
        }
    }

    #[test]
    fn one_stroke_is_a_whole_shape_and_leaves_nothing_begun() {
        for tool in tools() {
            let mut g = Glass::new(tool.clone());
            let steps = g.ws.session.undo_depth();
            g.stroke(&[A, B]);
            g.ready(&tool, "a stroke");
            let made = g.made();
            // A straight stroke says no more than a line does.
            let plane = g.ws.sketch_plane().unwrap();
            let long = plane.to_local(g.ws.sketch_cursor_raw(A).unwrap()).distance(plane.to_local(g.ws.sketch_cursor_raw(B).unwrap()));
            let about = |x: f64, y: f64| (x - y).abs() < 0.1 * long;
            let right = match (&tool, &made[..]) {
                (
                    Tool::Line { .. } | Tool::Arc { .. } | Tool::Slot { middle: false, .. } | Tool::Rect3 { .. },
                    [SketchEntity::Line { a, b }],
                ) => about(a.distance(*b), long),
                (Tool::Slot { middle: true, .. }, [SketchEntity::Line { a, b }]) => about(a.distance(*b), 2.0 * long),
                (Tool::ByPoints { shape: PointShape::EllipseBox, .. }, [SketchEntity::Ellipse { .. }]) => true,
                (Tool::ByPoints { .. }, [SketchEntity::Circle { radius, .. }]) => about(*radius, long / 2.0),
                (Tool::Circle { .. }, [SketchEntity::Circle { radius, .. }]) => about(*radius, long),
                (Tool::Ellipse { .. }, [SketchEntity::Ellipse { rx, ry, .. }]) => about(*rx, long) && about(*ry, long / 2.0),
                (Tool::Spline { control: false, .. }, [SketchEntity::Spline { points, closed: false, .. }]) => points.len() == 2,
                (Tool::Spline { control: true, .. }, [SketchEntity::ControlSpline { poles }]) => poles.len() == 2,
                (Tool::Rectangle { .. } | Tool::Polygon { .. }, [_, ..]) => true,
                _ => false,
            };
            assert!(right, "{tool:?}: {made:?}");
            assert_eq!(g.ws.session.undo_depth(), steps + 1, "{tool:?}: one step");
            if !takes_taps(&tool) {
                g.tap(A + vec2(0.0, 120.0));
                g.ready(&tool, "a tap after it");
                assert_eq!(g.made().len(), made.len(), "{tool:?}: a tap adds nothing");
            }
            g.act("undo");
            g.cancelled(&tool, "one undo");
        }
        // Two strokes, the second from the first one's end: two lines that meet.
        let mut g = Glass::new(LINE);
        g.stroke(&[A, B]);
        g.stroke(&[B, B + vec2(40.0, 160.0)]);
        let [SketchEntity::Line { b, .. }, SketchEntity::Line { a, .. }] = g.made()[..] else { panic!("{:?}", g.made()) };
        assert!(a.distance(b) < 1e-9, "{a} {b}");
    }

    #[test]
    fn a_whole_stroke_in_one_slow_frame_still_draws() {
        for tool in tools() {
            let mut g = Glass::new(tool.clone());
            g.pen(PointerPhase::Hover, A);
            let mut does = vec![(PointerPhase::Down, A)];
            does.extend((1..=20).map(|k| (PointerPhase::Move, A + (B - A) * (k as f32 / 20.0))));
            does.extend([(PointerPhase::Up, B), (PointerPhase::Hover, B + vec2(90.0, 60.0))]);
            g.frame(PointerTool::Pen, &does);
            g.hover();
            g.ready(&tool, "a quick stroke");
            let quick = format!("{:.3?}", g.made());
            let mut g = Glass::new(tool.clone());
            g.stroke(&[A, B]);
            assert_eq!(quick, format!("{:.3?}", g.made()), "{tool:?}: the same as a slow one");
        }
    }

    #[test]
    fn a_slip_is_still_a_tap() {
        for slip in [vec2(9.0, 3.0), vec2(-12.0, 8.0), vec2(4.0, -14.0)] {
            for tool in tools().into_iter().filter(|t| !takes_taps(t)) {
                let mut g = Glass::new(LINE);
                g.stroke(&[A, B]);
                g.ws.tool = tool.clone();
                let made = g.made();
                g.stroke(&[A, A + slip]);
                g.ready(&tool, "a slip");
                assert_eq!(format!("{:?}", g.made()), format!("{made:?}"), "{tool:?} slipped by {slip:?}");
                // It picks what is where the pen came down.
                assert!(matches!(g.ws.session.selection[..], [Pick::SketchPoint { entity: 0, .. }]), "{:?}", g.ws.session.selection);
            }
            let mut g = Glass::new(THREE);
            for (k, at) in [A, B].into_iter().enumerate() {
                g.stroke(&[at, at + slip]);
                assert_eq!(g.ws.tool.placed().len(), k + 1, "slipped by {slip:?}: {:?}", g.ws.tool);
            }
            g.stroke(&[C, C + slip]);
            g.ready(&THREE, "three taps");
            assert!(matches!(g.made()[..], [SketchEntity::Circle { .. }]), "{:?}", g.made());
        }
    }

    #[test]
    fn nothing_follows_the_lifted_pen() {
        for tool in tools() {
            let mut g = Glass::new(tool.clone());
            g.stroke(&[A, B]);
            for p in [pos2(400.0, 200.0), pos2(900.0, 650.0)] {
                g.pen(PointerPhase::Hover, p);
                assert!(rubber(&g.ws).is_empty(), "{tool:?}: {:?}", rubber(&g.ws));
                assert_eq!(marks(&g.ws, p), (0, 0), "{tool:?}: nothing under the pen");
            }
            // On the glass it does.
            let (from, to) = (pos2(560.0, 560.0), pos2(700.0, 600.0));
            g.pull(&[from, to]);
            let drawn = rubber(&g.ws);
            assert!(!drawn.is_empty(), "{tool:?}: it shows as it is drawn");
            assert_ne!(marks(&g.ws, to), (0, 0), "{tool:?}: and where it is");
            g.pen(PointerPhase::Move, to + vec2(40.0, 20.0));
            assert_ne!(rubber(&g.ws), drawn, "{tool:?}");
        }
        // Over a point it could go on from, that one lights up; over the curve between its points nothing does.
        let mut g = Glass::new(CURVE);
        g.stroke(&[A, B]);
        g.pen(PointerPhase::Hover, B);
        assert!(marks(&g.ws, B).1 > 0, "the curve's end");
        g.pen(PointerPhase::Hover, A + (B - A) * 0.4);
        assert!(rubber(&g.ws).is_empty() && marks(&g.ws, A + (B - A) * 0.4) == (0, 0), "{:?}", rubber(&g.ws));
        // What was tapped of a circle through three points stays in view.
        let mut g = Glass::new(THREE);
        for (k, at) in [A, B].into_iter().enumerate() {
            g.tap(at);
            assert_eq!(g.ws.tool.placed().len(), k + 1);
            let left = rubber(&g.ws);
            assert_eq!(left.is_empty(), k == 0, "{left:?}");
            for p in [pos2(400.0, 200.0), pos2(900.0, 650.0)] {
                g.pen(PointerPhase::Hover, p);
                assert_eq!(rubber(&g.ws), left, "with {} placed", k + 1);
            }
        }
        g.tap(C);
        assert!(rubber(&g.ws).is_empty() && matches!(g.made()[..], [SketchEntity::Circle { .. }]), "{:?}", g.made());
    }

    #[test]
    fn fingers_moving_the_view_bring_nothing_back() {
        for (tool, taps) in [(THREE, 2), (THREE, 0), (CURVE, 0), (LINE, 0)] {
            let mut g = Glass::new(tool.clone());
            if taps == 0 {
                g.stroke(&[A, B]);
            }
            for at in [A, B].into_iter().take(taps) {
                g.tap(at);
            }
            let (left, placed, eye) = (rubber(&g.ws), g.ws.tool.placed(), g.ws.camera.eye());
            assert_eq!((left.is_empty(), placed.len()), (taps == 0, taps), "{tool:?}");
            // (A finger that comes sooner after the pen is taken for the palm.)
            std::thread::sleep(std::time::Duration::from_millis(400));
            let from = pos2(900.0, 620.0);
            g.frame(PointerTool::Finger, &[(PointerPhase::Down, from)]);
            for k in 1..=8 {
                g.frame(PointerTool::Finger, &[(PointerPhase::Move, from - vec2(12.0, 6.0) * k as f32)]);
                assert!(g.ws.finger_nav && !g.ws.pen_input, "{tool:?}: a finger");
                assert_eq!(rubber(&g.ws), left, "{tool:?}");
            }
            g.frame(PointerTool::Finger, &[(PointerPhase::Up, from - vec2(96.0, 48.0))]);
            assert_ne!(g.ws.camera.eye(), eye, "the finger turned the view");
            assert_eq!((rubber(&g.ws), g.ws.tool.placed()), (left, placed), "{tool:?}");
        }
        // A mouse's line still shows, held where it was aimed, while a finger moves the view.
        let mut g = Glass::new(LINE);
        crate::tablet::mark_pen_seen();
        g.click(A);
        frame(&g.ctx, &mut g.ws, vec![egui::Event::PointerMoved(B)]);
        frame(&g.ctx, &mut g.ws, Vec::new());
        assert_eq!(rubber(&g.ws).len(), 1);
        let from = pos2(900.0, 620.0);
        g.frame(PointerTool::Finger, &[(PointerPhase::Down, from)]);
        g.frame(PointerTool::Finger, &[(PointerPhase::Move, from - vec2(40.0, 20.0))]);
        assert!(g.ws.finger_nav && rubber(&g.ws).len() == 1, "{:?}", rubber(&g.ws));
    }

    /// A curve or a slot the mouse began: Return takes the point under the mouse, and none from where a pen hovers.
    #[test]
    fn return_takes_no_point_from_a_lifted_pen() {
        for (control, pen) in [(false, false), (false, true), (true, false), (true, true)] {
            let mut g = Glass::new(Tool::Spline { points: Vec::new(), control });
            for at in [A, C] {
                g.click(at);
            }
            if pen {
                g.pen(PointerPhase::Hover, B);
                g.pen(PointerPhase::Hover, B);
            } else {
                frame(&g.ctx, &mut g.ws, vec![egui::Event::PointerMoved(B)]);
            }
            g.ws.commit_tool();
            let points = match &g.made()[..] {
                [SketchEntity::Spline { points: p, .. }] | [SketchEntity::ControlSpline { poles: p }] => p.len(),
                other => panic!("{other:?}"),
            };
            assert_eq!(points, if pen { 2 } else { 3 }, "control {control}");
        }
        let mut g = Glass::new(Tool::Slot { middle: false, a: None, b: None, length: None, radius: None });
        for at in [A, B] {
            g.click(at);
        }
        g.pen(PointerPhase::Hover, C);
        g.ws.commit_tool();
        assert!(g.made().is_empty() && g.ws.tool.placed().len() == 2, "{:?}", g.ws.tool);
        // Return with the pen's curve tool in hand and nothing begun leaves it as it is.
        let mut g = Glass::new(CURVE);
        g.stroke(&[A, C]);
        let made = format!("{:?}", g.made());
        g.ws.commit_tool();
        g.ready(&CURVE, "Return between strokes");
        assert_eq!(format!("{:?}", g.made()), made);
    }

    #[test]
    fn the_banner_says_how_the_pen_draws() {
        use crate::workspace::toolbar::ToolKind;
        let how = "Pull the pen from one point to the next";
        let mut g = Glass::new(CURVE);
        g.stroke(&[A, C]);
        let words = g.ws.seen_banner.clone();
        assert!(words.contains(how) && !words.contains("Return"), "{words}");
        // A finger moving the view changes nothing.
        std::thread::sleep(std::time::Duration::from_millis(400));
        let from = pos2(900.0, 620.0);
        g.frame(PointerTool::Finger, &[(PointerPhase::Down, from)]);
        g.frame(PointerTool::Finger, &[(PointerPhase::Move, from - vec2(60.0, 30.0))]);
        assert!(!g.ws.pen_input && g.ws.seen_banner == words, "{}", g.ws.seen_banner);
        // The mouse has Return.
        let mut g = Glass::new(CURVE);
        g.click(A);
        assert!(g.ws.seen_banner.contains("Return") && !g.ws.seen_banner.contains(how), "{}", g.ws.seen_banner);
        // The same words while the curve waits for its plane.
        let mut g = Glass::new(Tool::PickPlane { hovered: None });
        g.ws.session.active_sketch = None;
        g.ws.pending_tool = Some(ToolKind::Spline);
        g.hover();
        assert_eq!(g.ws.seen_banner, words);
        // Nor does it change with what a stroke makes of the tool while it goes.
        for tool in [LINE, THREE] {
            let mut g = Glass::new(tool.clone());
            g.hover();
            let words = g.ws.seen_banner.clone();
            g.down(A);
            for k in 1..=24 {
                let a = (180.0 + k as f32 * 7.0).to_radians();
                g.pen(PointerPhase::Move, A + vec2(100.0, 0.0) + 100.0 * vec2(a.cos(), a.sin()));
                assert_eq!(g.ws.seen_banner, words, "{tool:?} at {k}");
            }
        }
    }

    /// With the plane still to pick, the pen's stroke picks it and draws in it; where the view turns to the plane first,
    /// it only picks it.
    #[test]
    fn a_stroke_that_picks_the_plane_draws_in_it() {
        use crate::workspace::toolbar::ToolKind;
        for kind in [ToolKind::Line, ToolKind::Arc, ToolKind::Spline, ToolKind::Slot, ToolKind::Ellipse, ToolKind::Circle] {
            for turns in [false, true] {
                let mut g = Glass::new(Tool::PickPlane { hovered: None });
                g.ws.session.active_sketch = None;
                g.ws.pending_tool = Some(kind);
                g.ws.settings.sketch_turns_view = turns;
                let armed = g.ws.sketch_tool(kind);
                g.hover();
                g.stroke(&[A, B]);
                assert!(g.ws.session.active_sketch.is_some(), "{kind:?}: the plane is picked");
                g.ready(&armed, "the plane picked");
                assert_eq!(g.made().is_empty(), turns, "{kind:?}: {:?}", g.made());
                // A tap picks the plane and draws nothing.
                let mut g = Glass::new(Tool::PickPlane { hovered: None });
                g.ws.session.active_sketch = None;
                g.ws.pending_tool = Some(kind);
                g.ws.settings.sketch_turns_view = turns;
                g.hover();
                g.tap(A);
                assert!(g.ws.session.active_sketch.is_some(), "{kind:?}: the plane is picked");
                g.cancelled(&armed, "the plane tapped");
            }
        }
    }

    #[test]
    fn translate_follows_the_pen_only_on_the_glass() {
        let mut g = Glass::new(Tool::Idle);
        let s = &mut g.ws.session;
        s.active_sketch = None;
        s.execute("primitive", &serde_json::json!({"kind": "box", "at": [0, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
        let body = s.doc.bodies.last().unwrap().id;
        s.selection = vec![Pick::Body { body }];
        g.ws.start_tool(crate::workspace::toolbar::ToolKind::Translate);
        g.hover();
        let state = |g: &Glass| match &g.ws.tool {
            Tool::Translate { from, to, aim, .. } => (*from, *to, *aim),
            t => panic!("{t:?}"),
        };
        let corner = g.ws.to_screen(glam::DVec3::new(10.0, 10.0, 10.0)).unwrap();
        g.tap(corner);
        let (from, to, aim) = state(&g);
        assert!(from.is_some() && to.is_none() && aim == from, "{from:?} {to:?} {aim:?}");
        // Hovering takes nothing along.
        for p in [pos2(400.0, 300.0), pos2(1000.0, 600.0)] {
            g.pen(PointerPhase::Hover, p);
            g.pen(PointerPhase::Hover, p);
            assert_eq!(state(&g), (from, None, from));
            assert!(!g.ws.has_live_preview());
        }
        // On the glass it does, and the part stays where the pen lifts.
        let (p, q) = (pos2(1000.0, 600.0), pos2(1060.0, 540.0));
        g.down(p);
        g.slide(p, q);
        g.pen(PointerPhase::Move, q);
        let (_, to, aim) = state(&g);
        assert!(to.is_none() && aim != from, "{aim:?}");
        g.lift(q);
        let (_, to, _) = state(&g);
        assert!(to.is_some() && g.ws.to_screen(to.unwrap()).unwrap().distance(q) < 13.0, "{to:?}");
        // Another slide moves it on; hovering leaves it.
        g.stroke(&[q, p]);
        let (_, next, _) = state(&g);
        assert!(next.is_some() && next != to, "{next:?}");
        g.pen(PointerPhase::Hover, pos2(400.0, 300.0));
        assert_eq!(state(&g).1, next);

        // Both points in one stroke; and a press the system took away leaves the part where it was.
        g.ws.start_tool(crate::workspace::toolbar::ToolKind::Translate);
        g.hover();
        g.stroke(&[corner, p]);
        let (from, to, _) = state(&g);
        assert!(from.is_some() && to.is_some() && from != to, "{from:?} {to:?}");
        g.ws.start_tool(crate::workspace::toolbar::ToolKind::Translate);
        g.hover();
        g.tap(corner);
        g.down(p);
        g.pen(PointerPhase::Move, p + vec2(2.0, 0.0));
        g.pen(PointerPhase::Cancel, p);
        g.hover();
        let (from, _, aim) = state(&g);
        assert!(from.is_some() && aim.is_some(), "{from:?} {aim:?}");

        // Escape while the pen slides: nothing is put down where the pen happens to be, not even when it lifts.
        let before = g.ws.session.undo_depth();
        g.down(p);
        g.slide(p, q);
        g.press(egui::Key::Escape);
        g.pen(PointerPhase::Move, q + vec2(30.0, 0.0));
        g.lift(q + vec2(30.0, 0.0));
        assert_eq!(g.ws.session.undo_depth(), before);
        assert!(matches!(g.ws.tool, Tool::Idle) && !g.ws.has_live_preview(), "{:?}", g.ws.tool);
    }

    #[test]
    fn a_stroke_that_never_ended_leaves_the_tool_in_hand() {
        for tool in tools() {
            let mut g = Glass::new(tool.clone());
            // Bent, so Line draws an arc by now; then nothing of it is heard any more.
            g.down(pos2(800.0, 400.0));
            for k in 1..=24 {
                let a = (k as f32 * 5.0).to_radians();
                g.pen(PointerPhase::Move, pos2(700.0, 400.0) + 100.0 * vec2(a.cos(), a.sin()));
            }
            assert!(!matches!(tool, Tool::Line { .. }) || matches!(g.ws.tool, Tool::Arc { a: Some(_), .. }), "{:?}", g.ws.tool);
            g.ctx.clone().stop_dragging();
            g.pen(PointerPhase::Cancel, pos2(640.0, 480.0));
            g.hover();
            g.cancelled(&tool, "its end was lost");
            // The next stroke is a shape of its own.
            g.stroke(&[A, B]);
            g.ready(&tool, "the next one");
            assert!(!g.made().is_empty(), "{tool:?}");
        }
    }

    #[test]
    fn a_palm_or_a_typed_number_does_not_keep_it() {
        let mut g = Glass::new(LINE);
        g.down(A);
        g.pen(PointerPhase::Move, A + vec2(30.0, 0.0));
        // The hand comes down beside the pen, and goes after it.
        g.frame(PointerTool::Finger, &[(PointerPhase::Down, pos2(1000.0, 700.0))]);
        g.pen(PointerPhase::Move, A);
        g.lift(A);
        g.frame(PointerTool::Finger, &[(PointerPhase::Up, pos2(1000.0, 700.0))]);
        g.hover();
        g.cancelled(&LINE, "a palm");
        // A length begun on the keyboard goes with the line it was for.
        g.down(A);
        g.slide(A, A + vec2(40.0, 0.0));
        g.ws.numeric = Some("5".into());
        g.ws.line_len = Some(12.0);
        g.slide(A + vec2(40.0, 0.0), A);
        g.lift(A);
        g.cancelled(&LINE, "typed");
        // Let go over the panel on the left, with nothing drawn yet.
        g.down(A);
        g.pen(PointerPhase::Move, A + vec2(3.0, 0.0));
        g.lift(A + vec2(3.0, 0.0));
        g.cancelled(&LINE, "a wobble");
    }

    #[test]
    fn a_mouse_still_draws_a_chain_and_the_pen_starts_its_own() {
        let mut g = Glass::new(LINE);
        for at in [A, B, pos2(700.0, 320.0)] {
            g.click(at);
        }
        assert_eq!(g.made().len(), 2);
        assert!(matches!(g.ws.tool, Tool::Line { last: Some(_), .. }), "the mouse's chain goes on: {:?}", g.ws.tool);
        // Taking up the pen: hovering leaves the chain, a stroke is a line of its own.
        g.hover();
        assert!(matches!(g.ws.tool, Tool::Line { last: Some(_), .. }), "{:?}", g.ws.tool);
        g.stroke(&[pos2(600.0, 600.0), pos2(760.0, 640.0)]);
        let made = g.made();
        assert_eq!(made.len(), 3, "{made:?}");
        let (SketchEntity::Line { b: end, .. }, SketchEntity::Line { a: start, .. }) = (&made[1], &made[2]) else { panic!("{made:?}") };
        assert!(start.distance(*end) > 1.0, "not joined to the mouse's chain");
        g.ready(&LINE, "the pen's own");

        // The mouse by itself: a click begins a line and waits, as before.
        let (mut ws, ctx) = sketch_with(&[]);
        ws.tool = LINE;
        tap(&ctx, &mut ws, A);
        assert!(matches!(ws.tool, Tool::Line { last: Some(_), .. }), "{:?}", ws.tool);
        frame(&ctx, &mut ws, vec![button(B, true)]);
        frame(&ctx, &mut ws, vec![button(B, false)]);
        assert_eq!(ws.session.active_sketch().unwrap().entities.len(), 1);
        ws.tool = LINE;
        drag(&ctx, &mut ws, A + vec2(0.0, 150.0), B + vec2(0.0, 150.0));
        assert_eq!(ws.session.active_sketch().unwrap().entities.len(), 2);
        // It keeps its curve tool on too, and nothing it drew is picked.
        ws.tool = CURVE;
        for at in [A, C, B, B] {
            tap(&ctx, &mut ws, at + vec2(0.0, 40.0));
        }
        assert!(matches!(&ws.tool, Tool::Spline { points, .. } if points.is_empty()), "{:?}", ws.tool);
        assert!(ws.session.active_sketch().unwrap().entities.len() == 3 && ws.session.selection.is_empty());
    }
}
