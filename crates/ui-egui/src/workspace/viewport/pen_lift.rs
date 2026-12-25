//! Lifting the pen ends what it was drawing. A line, rectangle, circle or polygon is one stroke, so one that has only
//! begun when the tip leaves the glass is dropped, and nothing follows the pen as it hovers.

use egui::{PointerButton, Response, Ui};

use crate::workspace::Workspace;
use crate::workspace::tools::Tool;

impl Workspace {
    /// After the view's clicks and drags: once the pen that pressed on the view is up again, however that came about (a
    /// tap, a stroke of nearly no length, one the system cut short), a shape it only began is dropped. The tool stays
    /// armed. Shapes made of several taps (an arc, a spline, a slot, an ellipse with its first axis) wait for the next.
    pub(super) fn drop_unfinished_stroke(&mut self, ui: &Ui, view: &Response) {
        let down = ui.input(|i| i.pointer.primary_down());
        let on_view = down && view.is_pointer_button_down_on() || view.clicked() || view.drag_stopped_by(PointerButton::Primary);
        if self.pen_input && on_view && !self.pen_nav_press {
            self.pen_on_view = true;
        }
        if down || !std::mem::take(&mut self.pen_on_view) {
            return;
        }
        // A stroke still running here never saw its end. One that Line had turned into an arc or a circle is Line again.
        let running = self.sketch_drag.take().is_some();
        if running && (self.pen_stroke.from.is_some() || self.pen_stroke.arc.is_some()) {
            self.tool = Tool::Line { first: None, last: None };
            self.numeric = None;
            self.line_len = None;
        }
        self.pen_stroke.clear();
        self.drop_one_stroke_shape();
    }

    /// Drops a begun shape that takes a single stroke, with the size typed for it.
    pub(super) fn drop_one_stroke_shape(&mut self) {
        let one_stroke = matches!(
            self.tool,
            Tool::Line { .. } | Tool::Rectangle { .. } | Tool::Circle { .. } | Tool::Polygon { .. } | Tool::Ellipse { major: None, .. }
        );
        if one_stroke && let Some(fresh) = self.tool.without_pending() {
            self.tool = fresh;
            self.numeric = None;
            self.line_len = None;
            self.rect_width = None;
        }
    }
}
#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use egui::{Pos2, pos2, vec2};
    use shapecraft_doc::SketchEntity;

    use super::super::in_app::{button, drag, frame, sketch_with, tap};
    use crate::tablet::{NativeTouch, Pointer, PointerPhase, PointerTool};
    use crate::workspace::{Tool, Workspace};

    const LINE: Tool = Tool::Line { first: None, last: None };
    const A: Pos2 = pos2(600.0, 400.0);
    const B: Pos2 = pos2(800.0, 460.0);

    /// A pen and fingers on this computer's screen, through the router the real ones go through.
    struct Glass {
        ctx: egui::Context,
        ws: Workspace,
        touch: NativeTouch,
    }

    impl Glass {
        fn new(tool: Tool) -> Self {
            let (mut ws, ctx) = sketch_with(&[]);
            ws.settings.animate_camera = false;
            ws.tool = tool;
            Self { ctx, ws, touch: NativeTouch::default() }
        }

        fn frame(&mut self, tool: PointerTool, does: &[(PointerPhase, Pos2)]) {
            let id = if tool == PointerTool::Pen { 1 } else { 2 };
            let all = does.iter().map(|(phase, pos)| Pointer { tool, id, phase: *phase, pos: *pos, button: 0 }).collect();
            let screen_rect = Some(egui::Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0)));
            let mut raw = egui::RawInput { screen_rect, ..Default::default() };
            self.touch.input(&mut raw, Some(all), Some(&mut self.ws));
            let ws = &mut self.ws;
            self.ctx.run_ui(raw, |ui| ws.ui(ui, None)).textures_delta.clear();
            self.touch.after_frame(&self.ctx, self.ws.viewport_hot);
        }

        fn pen(&mut self, phase: PointerPhase, at: Pos2) {
            self.frame(PointerTool::Pen, &[(phase, at)]);
        }

        fn down(&mut self, at: Pos2) {
            self.pen(PointerPhase::Hover, at);
            self.pen(PointerPhase::Down, at);
        }

        fn slide(&mut self, from: Pos2, to: Pos2) {
            for k in 1..=8 {
                self.pen(PointerPhase::Move, from + (to - from) * (k as f32 / 8.0));
            }
        }

        /// Lifts the pen, which then hovers somewhere else.
        fn lift(&mut self, at: Pos2) {
            self.pen(PointerPhase::Up, at);
            self.hover();
        }

        fn hover(&mut self) {
            for k in 0..4 {
                self.pen(PointerPhase::Hover, pos2(700.0 + 20.0 * k as f32, 600.0));
            }
        }

        fn made(&self) -> Vec<SketchEntity> {
            self.ws.session.active_sketch().unwrap().entities.clone()
        }

        /// Nothing is begun, nothing was made, and the tool is still in hand.
        fn cancelled(&self, armed: &Tool, how: &str) {
            assert_eq!(format!("{:?}", self.ws.tool), format!("{armed:?}"), "{how}");
            assert!(self.ws.tool.without_pending().is_none() && self.ws.sketch_drag.is_none(), "{how}");
            assert!(self.made().is_empty() && self.ws.numeric.is_none(), "{how}: {:?}", self.made());
        }
    }

    fn one_stroke_tools() -> [Tool; 5] {
        [
            LINE,
            Tool::Rectangle { first: None },
            Tool::Circle { center: None },
            Tool::Polygon { center: None },
            Tool::Ellipse { center: None, major: None },
        ]
    }

    #[test]
    fn a_shape_only_begun_is_dropped_when_the_pen_lifts() {
        for tool in one_stroke_tools() {
            let mut g = Glass::new(tool.clone());
            let steps = g.ws.session.undo_depth();
            g.down(A);
            g.lift(A);
            g.cancelled(&tool, "a tap");
            g.down(B);
            g.lift(B);
            g.cancelled(&tool, "a second tap elsewhere");
            // Down and up within one frame.
            g.frame(PointerTool::Pen, &[(PointerPhase::Down, A), (PointerPhase::Up, A)]);
            g.hover();
            g.cancelled(&tool, "a very quick tap");
            // Out and back to where it began: no length.
            g.down(A);
            g.slide(A, B);
            assert!(g.ws.tool.without_pending().is_some(), "it shows while the pen is down");
            g.slide(B, A + vec2(2.0, 1.0));
            g.lift(A + vec2(2.0, 1.0));
            // (Line went out and back: still nothing.)
            g.cancelled(&tool, "back to its start");
            // The system takes the pen away.
            g.down(A);
            g.pen(PointerPhase::Cancel, A);
            g.hover();
            g.cancelled(&tool, "a tap cut short");
            assert_eq!(g.ws.session.undo_depth(), steps, "nothing to undo");
        }
    }

    #[test]
    fn a_whole_stroke_still_draws_and_leaves_nothing_begun() {
        for tool in &one_stroke_tools()[..4] {
            let mut g = Glass::new(tool.clone());
            g.down(A);
            g.slide(A, B);
            g.lift(B);
            let n = g.made().len();
            assert!(n >= 1, "{tool:?}");
            assert!(g.ws.tool.without_pending().is_none(), "{:?}", g.ws.tool);
            // A tap after it adds nothing.
            g.down(A + vec2(0.0, 120.0));
            g.lift(A + vec2(0.0, 120.0));
            assert_eq!(g.made().len(), n, "{tool:?}");
            assert!(g.ws.tool.without_pending().is_none(), "{:?}", g.ws.tool);
        }
        // Two strokes, the second from the first one's end: two lines that meet.
        let mut g = Glass::new(LINE);
        for (a, b) in [(A, B), (B, B + vec2(40.0, 160.0))] {
            g.down(a);
            g.slide(a, b);
            g.lift(b);
        }
        let [SketchEntity::Line { b, .. }, SketchEntity::Line { a, .. }] = g.made()[..] else { panic!("{:?}", g.made()) };
        assert!(a.distance(b) < 1e-9, "{a} {b}");
    }

    #[test]
    fn shapes_of_several_taps_wait_for_the_next() {
        let mut g = Glass::new(Tool::Arc { a: None, b: None });
        for at in [A, B] {
            g.down(at);
            g.lift(at);
        }
        assert!(matches!(g.ws.tool, Tool::Arc { a: Some(_), b: Some(_) }), "{:?}", g.ws.tool);
        g.down(pos2(700.0, 330.0));
        g.lift(pos2(700.0, 330.0));
        assert!(matches!(g.made()[..], [SketchEntity::Arc { .. }]), "{:?}", g.made());

        let mut g = Glass::new(Tool::Spline { points: Vec::new(), control: false });
        for at in [A, B, pos2(700.0, 320.0)] {
            g.down(at);
            g.lift(at);
        }
        assert!(matches!(&g.ws.tool, Tool::Spline { points, .. } if points.len() == 3), "{:?}", g.ws.tool);

        // An ellipse's first axis is a stroke, and its other one the next tap.
        let mut g = Glass::new(Tool::Ellipse { center: None, major: None });
        g.down(A);
        g.slide(A, B);
        g.lift(B);
        assert!(matches!(g.ws.tool, Tool::Ellipse { major: Some(_), .. }), "{:?}", g.ws.tool);
        g.down(pos2(620.0, 330.0));
        g.lift(pos2(620.0, 330.0));
        assert_eq!(g.made().len(), 1, "{:?}", g.made());
    }

    #[test]
    fn a_stroke_the_pen_bent_or_never_ended_leaves_line_in_hand() {
        // Bent into an arc, then the end is lost: a finger is all there is.
        let mut g = Glass::new(LINE);
        let bend: Vec<Pos2> =
            (0..=24).map(|k| (k as f32 * 5.0).to_radians()).map(|a| pos2(700.0, 400.0) + 100.0 * vec2(a.cos(), a.sin())).collect();
        g.down(bend[0]);
        for p in &bend[1..] {
            g.pen(PointerPhase::Move, *p);
        }
        assert!(matches!(g.ws.tool, Tool::Arc { a: Some(_), .. }), "{:?}", g.ws.tool);
        g.ws.sketch_drag = Some(bend[0]);
        let ctx = g.ctx.clone();
        ctx.stop_dragging();
        g.pen(PointerPhase::Cancel, bend[24]);
        g.hover();
        assert_eq!(format!("{:?}", g.ws.tool), format!("{LINE:?}"));
        assert!(g.ws.sketch_drag.is_none());
        // The next stroke is a line of its own.
        let n = g.made().len();
        g.down(A);
        g.slide(A, B);
        g.lift(B);
        assert!(matches!(g.made().last(), Some(SketchEntity::Line { .. })) && g.made().len() == n + 1, "{:?}", g.made());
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
        assert!(g.ws.line_len.is_none());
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
            tap(&g.ctx, &mut g.ws, at);
        }
        assert_eq!(g.made().len(), 2);
        assert!(matches!(g.ws.tool, Tool::Line { last: Some(_), .. }), "the mouse's chain goes on: {:?}", g.ws.tool);
        // Taking up the pen: hovering leaves the chain, a stroke is a line of its own.
        g.hover();
        assert!(matches!(g.ws.tool, Tool::Line { last: Some(_), .. }), "{:?}", g.ws.tool);
        let (c, d) = (pos2(600.0, 600.0), pos2(760.0, 640.0));
        g.down(c);
        g.slide(c, d);
        g.lift(d);
        let made = g.made();
        assert_eq!(made.len(), 3, "{made:?}");
        let (SketchEntity::Line { b: end, .. }, SketchEntity::Line { a: start, .. }) = (&made[1], &made[2]) else { panic!("{made:?}") };
        assert!(start.distance(*end) > 1.0, "not joined to the mouse's chain");
        assert!(g.ws.tool.without_pending().is_none(), "{:?}", g.ws.tool);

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
    }
}
