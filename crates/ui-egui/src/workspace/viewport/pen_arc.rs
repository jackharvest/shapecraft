//! Line drawn with the pen turning into an arc or a circle: as the stroke bends ([`super::pen_fit`]), or into an arc and
//! back by a quick wiggle (back and forth) during it.

use egui::Pos2;
use glam::DVec2;

use super::pen_fit::Shape;
use crate::workspace::Workspace;
use crate::workspace::tools::Tool;

/// Watches a pen stroke for a wiggle: two sharp turns back, one soon after the other.
#[derive(Clone, Debug, Default)]
pub(super) struct Wiggle {
    /// Where the pen last turned (or went down), and the farthest it has been from there since.
    pivot: Option<Pos2>,
    far: Pos2,
    /// When it last turned sharply back.
    turned: Option<f64>,
    /// It has turned back at least once: no longer a stroke that could be a circle.
    pub(super) sharp: bool,
}

impl Wiggle {
    /// Both legs of a wiggle are at least this long on screen, and the one between the turns at most `LONGEST`: pulling
    /// a line back to fix its length is no wiggle.
    const LEG: f32 = 9.0;
    const LONGEST: f32 = 90.0;
    /// The second turn comes within this many seconds of the first.
    const SOON: f64 = 0.45;

    /// Adds where the pen is; true when that completes a wiggle.
    pub(super) fn push(&mut self, at: Pos2, now: f64) -> bool {
        let Some(pivot) = self.pivot else {
            (self.pivot, self.far) = (Some(at), at);
            return false;
        };
        let leg = self.far - pivot;
        let back = at - self.far;
        if leg.length() < Self::LEG {
            if at.distance(pivot) > leg.length() {
                self.far = at;
            }
            return false;
        }
        let dir = leg.normalized();
        let along = back.dot(dir);
        if along >= 0.0 {
            self.far = at;
            return false;
        }
        let aside = (back - dir * along).length();
        if back.length() < Self::LEG {
            return false;
        }
        // Turned back: sharply, or round a bend (which is how a circle goes).
        let sharp = aside <= -along;
        let quick = self.turned.is_some_and(|t| now - t <= Self::SOON) && leg.length() <= Self::LONGEST;
        (self.pivot, self.far) = (Some(self.far), at);
        self.sharp |= sharp;
        let done = sharp && quick;
        self.turned = (sharp && !done).then_some(now);
        done
    }
}

impl Workspace {
    /// The pen wiggled while drawing from `start`: a line becomes an arc that sets off as the stroke did, an arc a line.
    pub(super) fn switch_line_and_arc(&mut self, start: Pos2, toward: Pos2) {
        match self.tool {
            Tool::Line { first: Some(a), last: Some(l) } if a.distance(l) < 1e-9 => {
                let Some(pl) = self.sketch_plane() else { return };
                let on_plane = |p| self.sketch_cursor_raw(p).map(|w| pl.to_local(w));
                let (Some(p), Some(q)) = (on_plane(start), on_plane(toward)) else { return };
                let Some(dir) = (q - p).try_normalize() else { return };
                self.pen_stroke.arc = Some(self.smooth_start(a, dir, 0.8));
                self.tool = Tool::Arc { a: Some(a), b: None };
            }
            Tool::Arc { a: Some(a), b: None } if self.pen_stroke.arc.take().is_some() => {
                self.tool = Tool::Line { first: Some(a), last: Some(a) };
            }
            _ => {}
        }
    }

    /// The pen is at `at`, drawing from `origin`: the running tool becomes what the stroke is so far, so its preview,
    /// snapping and dimensions are those of the line, arc or circle that lifting the pen would leave.
    pub(super) fn shape_pen_stroke(&mut self, origin: Pos2, at: Pos2) {
        if self.pen_stroke.switched {
            return;
        }
        let from = match (&self.tool, self.pen_stroke.shape) {
            (Tool::Line { first: Some(a), last: Some(l) }, Shape::Line) if a.distance(*l) < 1e-9 => Some(*a),
            (Tool::Arc { a: Some(a), b: None }, Shape::Arc { .. }) => Some(*a),
            (Tool::Circle { center: Some(_) }, Shape::Circle { .. }) => self.pen_stroke.from,
            _ => None,
        };
        let (Some(from), Some(pl)) = (from, self.sketch_plane()) else { return };
        let px = self.camera.world_per_pixel(self.size().y);
        let (arcs, circles) = (self.settings.pen_arcs, self.settings.pen_circles);
        for p in [origin, at] {
            if p == origin && self.pen_stroke.from.is_some() {
                continue;
            }
            let Some(flat) = self.sketch_cursor_raw(p).map(|w| pl.to_local(w)) else { return };
            self.pen_stroke.push(p, flat, px, self.now, arcs, circles);
            self.pen_stroke.from = Some(from);
        }
        self.pen_stroke.arc = None;
        self.tool = match self.pen_stroke.shape {
            Shape::Line => Tool::Line { first: Some(from), last: Some(from) },
            Shape::Circle { center, .. } => Tool::Circle { center: Some(center) },
            Shape::Arc { half } => {
                // Bent as the stroke is, from its snapped start to the snapped pen.
                let cursor = self.cursor.replace(at);
                let chord = self.sketch_cursor().and_then(|end| (end - from).try_normalize());
                self.cursor = cursor;
                if let Some(chord) = chord {
                    self.pen_stroke.arc = Some(self.smooth_start(from, DVec2::from_angle(-half).rotate(chord), 0.95));
                }
                Tool::Arc { a: Some(from), b: None }
            }
        };
    }

    /// Ends a pen circle, as it was drawn; false when the stroke isn't one.
    pub(super) fn finish_pen_circle(&mut self) -> bool {
        let (Tool::Circle { center: Some(_) }, Shape::Circle { center, radius }) = (&self.tool, self.pen_stroke.shape) else {
            return false;
        };
        self.add_circle(center, radius);
        self.tool = Tool::Line { first: None, last: None };
        true
    }

    /// Where the circle being drawn about `center` is measured, with the pointer at `at`: at the pointer, or for one the
    /// pen goes round, on the circle beside it.
    pub(super) fn circle_rim(&self, center: DVec2, at: DVec2) -> DVec2 {
        match self.pen_stroke.shape {
            Shape::Circle { radius, .. } => center + (at - center).try_normalize().unwrap_or(DVec2::X) * radius,
            _ => at,
        }
    }

    /// The way an arc from `a` sets off: straight on from a line that ends there when the pen went about that way (the
    /// cosine between them over `about`).
    fn smooth_start(&self, a: DVec2, dir: DVec2, about: f64) -> DVec2 {
        let Some(sk) = self.session.active_sketch() else { return dir };
        sk.entities
            .iter()
            .filter_map(|e| match *e {
                shapecraft_doc::SketchEntity::Line { a: p, b: q } if q.distance(a) < 1e-6 => (q - p).try_normalize(),
                shapecraft_doc::SketchEntity::Line { a: p, b: q } if p.distance(a) < 1e-6 => (p - q).try_normalize(),
                _ => None,
            })
            .find(|on| on.dot(dir) > about)
            .unwrap_or(dir)
    }

    /// Ends a pen arc at the pointer. A stroke that ended up straight is a line.
    pub(super) fn finish_pen_arc(&mut self) {
        if let (Tool::Arc { a: Some(a), b: None }, Some(p)) = (&self.tool, self.sketch_cursor()) {
            let a = *a;
            match self.arc_preview(a, None, p) {
                Some((a, mid, b)) => self.add_arc(a, mid, b),
                None if a.distance(p) > 1e-6 => {
                    self.add_line(a, p);
                }
                None => {}
            }
        }
        self.pen_stroke.arc = None;
        self.tool = Tool::Line { first: None, last: None };
    }
}

/// The arc from `a`, setting off along `dir` (unit), to `end`, as (start, middle, end). None when it's as good as
/// straight, or would have to turn all the way round.
pub(super) fn tangent_arc(a: DVec2, dir: DVec2, end: DVec2) -> Option<(DVec2, DVec2, DVec2)> {
    let d = end - a;
    let chord = d.length();
    // Half the arc's sweep: the angle from the way it sets off to its chord.
    let half = dir.perp_dot(d).atan2(dir.dot(d));
    if !chord.is_finite() || chord < 1e-6 || half.abs() < 0.01 || half.abs() > 3.05 {
        return None;
    }
    let to_middle = chord / (2.0 * (half / 2.0).cos());
    Some((a, a + DVec2::from_angle(half / 2.0).rotate(dir) * to_middle, end))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::in_app::{button, frame_after, look_from, screen, sketch_with};
    use super::{Wiggle, tangent_arc};
    use crate::workspace::{Tool, Workspace};
    use egui::{Event, Pos2, pos2};
    use glam::{DVec2, dvec2};
    use shapecraft_doc::SketchEntity;

    #[test]
    fn an_arc_sets_off_along_its_direction() {
        // A quarter circle of radius 10 about (0, 10), from the origin along +X.
        let (_, mid, _) = tangent_arc(DVec2::ZERO, DVec2::X, dvec2(10.0, 10.0)).unwrap();
        assert!((mid.distance(dvec2(0.0, 10.0)) - 10.0).abs() < 1e-9, "{mid}");
        // Three quarters of it, and the same bending the other way.
        let (_, mid, _) = tangent_arc(DVec2::ZERO, DVec2::X, dvec2(-10.0, 10.0)).unwrap();
        assert!((mid.distance(dvec2(0.0, 10.0)) - 10.0).abs() < 1e-9 && mid.x > 0.0, "{mid}");
        let (_, mid, _) = tangent_arc(DVec2::ZERO, DVec2::X, dvec2(10.0, -10.0)).unwrap();
        assert!(mid.y < 0.0);
        assert!(tangent_arc(DVec2::ZERO, DVec2::X, dvec2(10.0, 0.0)).is_none(), "straight");
        assert!(tangent_arc(DVec2::ZERO, DVec2::X, dvec2(f64::NAN, 0.0)).is_none());
    }

    fn wiggles(pts: &[Pos2], dt: f64) -> usize {
        let mut w = Wiggle::default();
        pts.iter().enumerate().filter(|(k, p)| w.push(**p, *k as f64 * dt)).count()
    }

    fn along(xs: &[f32]) -> Vec<Pos2> {
        let mut out = vec![pos2(xs[0], 0.0)];
        for w in xs.windows(2) {
            let n = ((w[1] - w[0]).abs() / 5.0).ceil();
            out.extend((1..=n as i32).map(|k| pos2(w[0] + (w[1] - w[0]) * k as f32 / n, 0.0)));
        }
        out
    }

    #[test]
    fn back_and_forth_is_a_wiggle_and_other_strokes_are_not() {
        assert_eq!(wiggles(&along(&[0.0, 100.0, 75.0, 105.0]), 0.01), 1);
        assert_eq!(wiggles(&along(&[0.0, 100.0]), 0.01), 0, "a line");
        assert_eq!(wiggles(&along(&[0.0, 200.0, 150.0]), 0.01), 0, "pulled back once");
        assert_eq!(wiggles(&along(&[0.0, 300.0, 100.0, 200.0]), 0.01), 0, "a long pull back and out again");
        assert_eq!(wiggles(&along(&[0.0, 100.0, 75.0, 105.0]), 0.12), 0, "slowly");
        let round: Vec<Pos2> =
            (0..=100).map(|k| (k as f32 / 100.0 * 4.0 * std::f32::consts::PI).sin_cos()).map(|(s, c)| pos2(60.0 * c, 60.0 * s)).collect();
        assert_eq!(wiggles(&round, 0.01), 0, "twice round a circle");
    }

    /// Draws a pen stroke through these points, about 6 points a frame.
    fn stroke(ctx: &egui::Context, ws: &mut Workspace, pts: &[Pos2]) {
        frame_after(ctx, ws, vec![Event::PointerMoved(pts[0])], 0.01);
        frame_after(ctx, ws, vec![button(pts[0], true)], 0.01);
        for w in pts.windows(2) {
            let n = (w[0].distance(w[1]) / 6.0).ceil() as i32;
            for k in 1..=n {
                frame_after(ctx, ws, vec![Event::PointerMoved(w[0] + (w[1] - w[0]) * (k as f32 / n as f32))], 0.008);
            }
        }
        frame_after(ctx, ws, vec![button(pts[pts.len() - 1], false)], 0.01);
        frame_after(ctx, ws, Vec::new(), 0.5);
    }

    fn drawn(pts: &[Pos2], on: bool) -> (Vec<SketchEntity>, Tool) {
        let (mut ws, ctx) = sketch_with(&[]);
        ws.settings.pen_arcs = on;
        ws.pen_input = true;
        ws.tool = Tool::Line { first: None, last: None };
        stroke(&ctx, &mut ws, pts);
        (ws.session.active_sketch().unwrap().entities.clone(), ws.tool.clone())
    }

    #[test]
    fn a_wiggle_makes_the_pens_line_an_arc_and_another_makes_it_a_line_again() {
        let once = [pos2(500.0, 400.0), pos2(600.0, 400.0), pos2(570.0, 400.0), pos2(610.0, 400.0), pos2(700.0, 520.0)];
        let (made, tool) = drawn(&once, true);
        assert!(matches!(made.as_slice(), [SketchEntity::Arc { .. }]), "{made:?}");
        assert!(matches!(tool, Tool::Line { last: None, .. }), "Line is ready again: {tool:?}");
        let twice = [
            pos2(500.0, 400.0),
            pos2(600.0, 400.0),
            pos2(570.0, 400.0),
            pos2(610.0, 400.0),
            pos2(700.0, 460.0),
            pos2(675.0, 443.0),
            pos2(710.0, 466.0),
            pos2(760.0, 520.0),
        ];
        let (made, _) = drawn(&twice, true);
        assert!(matches!(made.as_slice(), [SketchEntity::Line { .. }]), "{made:?}");
        let (made, _) = drawn(&once, false);
        assert!(!made.iter().any(|e| matches!(e, SketchEntity::Arc { .. })), "turned off: {made:?}");
    }

    /// Points on screen round `c`, from the right, through `deg`.
    fn round(c: Pos2, r: f32, deg: f32) -> Vec<Pos2> {
        (0..=60).map(|k| (deg * k as f32 / 60.0).to_radians()).map(|a| c + r * egui::vec2(a.cos(), a.sin())).collect()
    }

    /// Where a point of the screen is in the open sketch.
    fn flat(ws: &Workspace, p: Pos2) -> DVec2 {
        ws.sketch_plane().unwrap().to_local(ws.sketch_cursor_raw(p).unwrap())
    }

    #[test]
    fn a_loop_is_a_circle_where_it_was_drawn_and_a_bend_an_arc() {
        let c = pos2(700.0, 380.0);
        let (mut ws, ctx) = sketch_with(&[]);
        look_from(&ctx, &mut ws, shapecraft_render::StandardView::Top);
        ws.pen_input = true;
        ws.tool = Tool::Line { first: None, last: None };
        let steps = ws.session.undo_depth();
        stroke(&ctx, &mut ws, &round(c, 110.0, 358.0));
        let made = ws.session.active_sketch().unwrap().entities.clone();
        let [SketchEntity::Circle { center, radius }] = made[..] else { panic!("{made:?}") };
        let (middle, rim) = (flat(&ws, c), flat(&ws, c + egui::vec2(110.0, 0.0)));
        let r = middle.distance(rim);
        assert!(center.distance(middle) < 0.05 * r && (radius - r).abs() < 0.05 * r, "{center} {radius}, drawn {middle} {r}");
        assert!(matches!(ws.tool, Tool::Line { first: None, last: None }), "Line is ready again: {:?}", ws.tool);
        assert_eq!(ws.session.undo_depth(), steps + 1, "one undo takes it back");
        // The next stroke starts afresh: a bend beside it is an arc through its middle.
        let bend = round(pos2(400.0, 300.0), 90.0, 130.0);
        stroke(&ctx, &mut ws, &bend);
        let made = ws.session.active_sketch().unwrap().entities.clone();
        assert!(matches!(made[..], [SketchEntity::Circle { .. }, SketchEntity::Arc { .. }]), "{made:?}");
        let (on, r) = (flat(&ws, bend[30]), flat(&ws, bend[0]).distance(flat(&ws, pos2(400.0, 300.0))));
        let near = made[1].outline().iter().map(|p| p.distance(on)).fold(f64::INFINITY, f64::min);
        assert!(near < 0.08 * r, "{near} off the stroke's middle, radius {r}");
    }

    #[test]
    fn a_flick_of_a_few_frames_is_still_a_circle() {
        let (mut ws, ctx) = sketch_with(&[]);
        look_from(&ctx, &mut ws, shapecraft_render::StandardView::Top);
        ws.pen_input = true;
        ws.tool = Tool::Line { first: None, last: None };
        let pts = round(pos2(700.0, 380.0), 60.0, 358.0);
        frame_after(&ctx, &mut ws, vec![Event::PointerMoved(pts[0])], 0.01);
        frame_after(&ctx, &mut ws, vec![button(pts[0], true)], 0.01);
        for few in pts[1..].chunks(15) {
            frame_after(&ctx, &mut ws, few.iter().map(|p| Event::PointerMoved(*p)).collect(), 0.016);
        }
        frame_after(&ctx, &mut ws, vec![button(pts[60], false)], 0.01);
        let made = &ws.session.active_sketch().unwrap().entities;
        assert!(matches!(made[..], [SketchEntity::Circle { .. }]), "{made:?}");
    }

    #[test]
    fn a_circle_drawn_as_it_looks_in_a_tilted_view_is_that_circle() {
        let (mut ws, ctx) = sketch_with(&[]);
        ws.pen_input = true;
        ws.tool = Tool::Line { first: None, last: None };
        let (middle, r) = (dvec2(2.0, -3.0), 9.0);
        let pts: Vec<Pos2> = (0..=60).map(|k| screen(&ws, middle + DVec2::from_angle(k as f64 * 0.104) * r)).collect();
        stroke(&ctx, &mut ws, &pts);
        let made = ws.session.active_sketch().unwrap().entities.clone();
        let [SketchEntity::Circle { center, radius }] = made[..] else { panic!("{made:?}") };
        assert!(center.distance(middle) < 0.05 * r && (radius - r).abs() < 0.05 * r, "{center} {radius}");
    }

    #[test]
    fn the_shape_shows_before_the_pen_lifts_and_a_mouse_only_draws_lines() {
        let loop_ = round(pos2(700.0, 380.0), 110.0, 358.0);
        for pen in [true, false] {
            let (mut ws, ctx) = sketch_with(&[]);
            ws.pen_input = pen;
            ws.tool = Tool::Line { first: None, last: None };
            frame_after(&ctx, &mut ws, vec![Event::PointerMoved(loop_[0])], 0.01);
            frame_after(&ctx, &mut ws, vec![button(loop_[0], true)], 0.01);
            let mut seen = Vec::new();
            for p in &loop_[1..] {
                frame_after(&ctx, &mut ws, vec![Event::PointerMoved(*p)], 0.008);
                seen.push(match ws.tool {
                    Tool::Line { .. } => 'l',
                    Tool::Arc { .. } => 'a',
                    Tool::Circle { .. } => 'c',
                    _ => '?',
                });
            }
            let seen: String = seen.into_iter().collect();
            assert!(ws.session.active_sketch().unwrap().entities.is_empty(), "nothing is made until the pen lifts");
            if pen {
                let (arc, circle) = (seen.find('a').unwrap(), seen.find('c').unwrap());
                assert!(arc < 20 && arc < circle && circle < 58, "{seen}");
            } else {
                assert!(seen.chars().all(|c| c == 'l'), "{seen}");
            }
        }
    }
}
