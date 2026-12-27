//! Drawing with the pen, as observed: every stroke is a whole shape, made when the pen lifts. Nothing waits for another
//! tap, and nothing follows the pen above the glass. A tap draws nothing: the tool stays on, and what is under the pen
//! is picked. (Only a circle through three points takes three taps as well as a stroke.)

use std::cmp::Reverse;

use egui::{Event, PointerButton, Pos2, Response, Ui};
use glam::DVec2;
use serde_json::json;
use shapecraft_doc::{Document, Pick, SketchEntity};

use super::PenStroke;
use super::pen_fit::{self, Shape};
use super::pen_lift::SAME_POINT;
use super::snap::{ellipse_minor, slot_end, slot_ends, slot_radius};
use crate::workspace::Workspace;
use crate::workspace::tools::{PointShape, Tool};

/// A stroke that gets no farther than this from where it began, or ends this near to it, draws nothing (points; as
/// observed, one of 15 doesn't).
const SLIP: f32 = 16.0;
/// A new curve sets off the way the stroke went this far out (points; measured)…
const SETS_OFF: f64 = 57.0;
/// …but turned no farther than this from the line to its other end (radians; measured).
const MOST_TURNED: f64 = std::f64::consts::FRAC_PI_6;

/// A shape while the pen draws it.
#[derive(Clone, Debug)]
pub(super) struct Begun {
    /// The tool as it was: what is left when the stroke draws nothing.
    before: Tool,
    /// Coming down, the pen picked the sketch's plane too.
    plane: bool,
    /// The farthest it has been from there (points).
    far: f32,
    /// Where it has been, in the sketch, about 3 points apart, and the last of those places on screen.
    path: Vec<DVec2>,
    last: Pos2,
    /// Where it is now, snapped.
    to: Option<DVec2>,
    /// The stroke has a corner (or a bend, for a circle through three points).
    cornered: bool,
    /// The curve it goes on with: its number, whether from its first point, and its points, the one it goes on from last.
    longer: Option<(u32, bool, Vec<DVec2>)>,
    /// The handle a new curve gets where it starts.
    handle: Option<DVec2>,
}

impl Workspace {
    /// The pen's press, pull and lift with a drawing tool in hand. False when it's something else that goes on.
    pub(super) fn pen_strokes(&mut self, ui: &Ui, resp: &Response) -> bool {
        if resp.drag_started_by(PointerButton::Primary)
            && self.pen_input
            && !self.touch_drag
            && self.draws()
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
            && !self.begin_stroke(origin)
        {
            return true;
        }
        let Some(origin) = self.sketch_drag.filter(|_| self.pen_stroke.begun.is_some()) else { return false };
        // Another tool was taken meanwhile, or a number and Return made the shape: the rest of the stroke draws nothing.
        if self.tool.without_pending().is_none() {
            self.forget_stroke(self.tool.clone());
            return true;
        }
        // Everywhere the pen has been since the last frame: a quick stroke is over in a few.
        let (path, up, cut) = ui.input(|i| {
            let (mut path, mut up, mut cut) = (Vec::new(), false, false);
            for e in &i.events {
                match *e {
                    _ if up => break,
                    Event::PointerMoved(p) => path.push(p),
                    Event::PointerGone => cut = true,
                    Event::PointerButton { pos, button: PointerButton::Primary, pressed, .. } => {
                        if pressed {
                            (path, cut) = (Vec::new(), false);
                        }
                        path.push(pos);
                        up = !pressed;
                    }
                    _ => {}
                }
            }
            if !up {
                path.extend(i.pointer.interact_pos());
            }
            (path, up, cut && up)
        });
        if cut {
            // The system took the pen away: that's no end.
            self.drop_pen_stroke();
            return true;
        }
        let at = path.last().copied().unwrap_or(origin);
        for p in path {
            self.stroke_goes(origin, p);
        }
        self.shape_stroke(at);
        // (Escape stops a drag too, with the pen still down. What it gives up is for the keyboard to say.)
        if up {
            self.stroke_ends(ui, origin, at);
        }
        true
    }

    /// A drawing tool is in hand, or waits for the plane that the next press picks.
    fn draws(&self) -> bool {
        let waits = self.pending_tool.filter(|_| matches!(self.tool, Tool::PickPlane { .. }));
        self.tool.is_sketch_tool() || waits.is_some_and(|k| self.sketch_tool(k).is_sketch_tool())
    }

    /// The pen has set off from `origin`: a shape begins there. False when it only picked a plane, or nothing.
    fn begin_stroke(&mut self, origin: Pos2) -> bool {
        self.drop_begun_shape();
        let before = self.tool.clone();
        let plane = matches!(before, Tool::PickPlane { .. });
        self.tool = before.without_pending().unwrap_or(before.clone());
        let aimed = self.cursor.replace(origin);
        let on_point = self.sketch_snap().is_some_and(|s| s.point && s.curve.is_none() && s.body_edge.is_none());
        self.click_at(origin, false);
        self.cursor = aimed;
        let Some(fresh) = self.tool.without_pending() else { return false };
        let longer = match &self.tool {
            Tool::Spline { points, control } => {
                points.first().and_then(|from| self.curve_to_go_on(*from, origin, on_point, *control)).map(|l| (l, *control))
            }
            _ => None,
        };
        if let Some(((_, _, points), control)) = &longer {
            self.tool = Tool::Spline { points: points.clone(), control: *control };
        }
        self.sketch_drag = Some(origin);
        let path = self.on_sketch(origin).into_iter().collect();
        self.pen_stroke = PenStroke::start(self.now);
        self.pen_stroke.begun = Some(Begun {
            before: if plane { fresh } else { before },
            plane,
            far: 0.0,
            path,
            last: origin,
            to: None,
            cornered: false,
            longer: longer.map(|(l, _)| l),
            handle: None,
        });
        true
    }

    /// The curve with an end where a stroke begins (`from`, snapped; `on_point`: onto a point): the nearest one, and of
    /// several that end there the picked one, else the latest.
    fn curve_to_go_on(&self, from: DVec2, origin: Pos2, on_point: bool, control: bool) -> Option<(u32, bool, Vec<DVec2>)> {
        let sk = self.session.active_sketch()?;
        // A hand doesn't come down on a point exactly. Where that is on another point, it means that one.
        let off = |p: DVec2| {
            if p.distance(from) < 1e-6 {
                return Some(0.0);
            }
            let at = self.to_screen(sk.plane.to_world(p))?;
            Some(at.distance(origin)).filter(|d| !on_point && *d < SAME_POINT)
        };
        let picked = |i: u32| {
            let on = |p: &Pick| matches!(*p, Pick::SketchEntity { sketch, entity } | Pick::SketchPoint { sketch, entity, .. } if sketch == sk.id && entity == i);
            self.session.selection.iter().any(on)
        };
        let copy = |i: u32| sk.patterns.iter().any(|p| p.copies.iter().flatten().any(|c| *c == i));
        let (mut least, mut best) = ((f32::INFINITY, true, Reverse(0)), None);
        for (i, e) in (0..).zip(&sk.entities) {
            let points = match e {
                SketchEntity::Spline { points, .. } if !control => points,
                SketchEntity::ControlSpline { poles } if control => poles,
                _ => continue,
            };
            let [start, .., end] = points[..] else { continue };
            if start.distance(end) < 1e-9 || points.len() >= SketchEntity::MAX_POINTS || copy(i) {
                continue;
            }
            for (first, p) in [(true, start), (false, end)] {
                let Some(d) = off(p) else { continue };
                let rank = (d, !picked(i), Reverse(i));
                if rank < least {
                    (least, best) = (rank, Some((i, first, points)));
                }
            }
        }
        let (i, first, points) = best?;
        let mut points = points.clone();
        if first {
            points.reverse();
        }
        Some((i, first, points))
    }

    /// The pen goes to `at`.
    fn stroke_goes(&mut self, origin: Pos2, at: Pos2) {
        let flat = self.on_sketch(at).filter(|p| p.is_finite());
        let Some(begun) = &mut self.pen_stroke.begun else { return };
        let was = begun.far;
        begun.far = was.max(at.distance(origin));
        if at.distance(begun.last) >= 3.0 {
            begun.last = at;
            begun.path.extend(flat);
        }
        let line = matches!(begun.before, Tool::Line { .. });
        // (No sooner: a tap that slipped may be on a button of what is picked.)
        if was < SLIP && begun.far >= SLIP {
            self.session.selection.clear();
        }
        // Line becomes the arc or circle the pen draws while it draws it; a quick back and forth switches between a line
        // and an arc by hand. Preferences ▸ Tablet turns either off.
        if line && self.pen_stroke.wiggled(at, self.now) && self.settings.pen_arcs {
            self.pen_stroke.switched = true;
            self.switch_line_and_arc(origin, at);
        } else if line {
            self.shape_pen_stroke(origin, at);
        }
    }

    /// The shape as far as the stroke goes, with the pen at `at`.
    fn shape_stroke(&mut self, at: Pos2) {
        let Some(begun) = self.pen_stroke.begun.clone() else { return };
        // (What Line draws is made out as the pen goes.)
        if matches!(begun.before, Tool::Line { .. }) {
            let to = self.snapped_from(at);
            if let Some(begun) = &mut self.pen_stroke.begun {
                begun.to = to;
            }
            return;
        }
        let px = self.camera.world_per_pixel(self.size().y);
        let mut path = begun.path;
        path.extend(self.on_sketch(at).filter(|p| p.is_finite()));
        let circle3 = matches!(begun.before, Tool::ByPoints { shape: PointShape::Circle3, .. });
        // Where the stroke turns, snapped as the pen is (but never to where it was thought to turn a moment ago).
        let turn = match &self.tool {
            Tool::Rect3 { .. } | Tool::Slot { .. } => corner(&path, px, begun.cornered),
            _ if circle3 => bulge(&path, px, begun.cornered),
            _ => None,
        };
        match &mut self.tool {
            Tool::Rect3 { b, .. } | Tool::Slot { b, .. } => *b = None,
            Tool::ByPoints { shape, pts } if circle3 => {
                *shape = PointShape::Circle2;
                pts.truncate(1);
            }
            _ => {}
        }
        let turn = turn.and_then(|p| self.to_screen(self.sketch_plane()?.to_world(p))).and_then(|p| self.snapped_from(p));
        let to = self.snapped_from(at);
        let (mut handle, mut arc) = (None, None);
        match &mut self.tool {
            Tool::Arc { a: Some(a), .. } => {
                let bend = pen_fit::bend(&path, px).unwrap_or(0.0);
                arc = to.and_then(|to| (to - *a).try_normalize()).map(|chord| DVec2::from_angle(-bend).rotate(chord));
            }
            Tool::Rect3 { a: Some(a), b } => *b = turn.filter(|k| k.distance(*a) > 1e-6),
            Tool::Slot { middle, a: Some(a), b, length, .. } => {
                *b = turn.filter(|k| k.distance(*a) > 1e-6).map(|k| slot_end(*middle, *a, k, *length));
            }
            // Through its start, its bend and its end; straight on it's the circle's diameter.
            Tool::ByPoints { shape, pts } if circle3 => {
                if let ([a], Some(k), Some(to)) = (&pts[..], turn, to)
                    && PointShape::Circle3.solve(&[*a, k, to]).is_some()
                {
                    (*shape, *pts) = (PointShape::Circle3, vec![*a, k]);
                }
            }
            Tool::Spline { points, control } => {
                // Two points can't be closed: from one of them to the other goes a new curve.
                let back = |all: &[DVec2]| matches!((all, to), ([other, _], Some(to)) if to.distance(*other) < 1e-9);
                match &begun.longer {
                    Some((.., all)) if !back(all) => points.clone_from(all),
                    _ => {
                        *points = points.last().copied().into_iter().collect();
                        handle = points.last().zip(to).filter(|_| !*control).and_then(|(a, b)| sets_off(&path, px, *a, b));
                    }
                }
            }
            _ => {}
        }
        // (With the corner found, the pen may line up with it.)
        let to = self.snapped_from(at);
        self.pen_stroke.arc = arc;
        if let Some(begun) = &mut self.pen_stroke.begun {
            (begun.to, begun.cornered, begun.handle) = (to, turn.is_some(), handle);
        }
    }

    /// The place in the sketch that a pointer at `at` (on screen) means.
    fn snapped_from(&mut self, at: Pos2) -> Option<DVec2> {
        let aimed = self.cursor.replace(at);
        let p = self.sketch_cursor();
        self.cursor = aimed;
        p
    }

    /// The pen lifts at `end`.
    fn stroke_ends(&mut self, ui: &Ui, origin: Pos2, end: Pos2) {
        let Some(begun) = self.pen_stroke.begun.clone() else { return };
        // A tap that slipped is one where the pen came down. (One that picked the plane has done its work, but for the
        // first of three taps.)
        if begun.far < SLIP {
            let taps = !begun.plane || matches!(begun.before, Tool::ByPoints { shape: PointShape::Circle3, .. });
            self.forget_stroke(begun.before);
            if taps {
                let aimed = self.cursor.replace(origin);
                self.click_in_view(ui, origin, false);
                self.cursor = aimed;
            }
            return;
        }
        // Back where it began it has no size, but a circle that the pen went round.
        let round = matches!((&self.tool, self.pen_stroke.shape), (Tool::Circle { .. }, Shape::Circle { .. }));
        if !round && end.distance(origin) < SLIP {
            return self.forget_stroke(begun.before);
        }
        let aimed = self.cursor.replace(end);
        self.finish_stroke(&begun, end);
        self.cursor = aimed;
        self.forget_stroke(begun.before.without_pending().unwrap_or(begun.before));
    }

    /// Makes the shape the stroke drew, up to `end`.
    fn finish_stroke(&mut self, begun: &Begun, end: Pos2) {
        // A number typed meanwhile counts, as with Return.
        let both_axes = matches!(self.tool, Tool::Ellipse { major: None, .. });
        if self.numeric.as_deref().is_some_and(|t| !t.trim().is_empty() && self.check_typed(t).is_ok()) {
            self.commit_tool();
        }
        if self.tool.without_pending().is_none() || self.finish_pen_circle() {
            return;
        }
        let Some(to) = begun.to else { return };
        match self.tool.clone() {
            Tool::Arc { .. } => self.finish_pen_arc(),
            // Without a corner, or a width, it's a line.
            Tool::Rect3 { a: Some(a), b } if b.is_none_or(|b| (b - a).perp_dot(to - b).abs() < 1e-6 * (b - a).length()) => {
                self.leave_line(a, b.unwrap_or(to));
            }
            Tool::Slot { middle, a: Some(a), b, length, radius }
                if b.is_none_or(|b| radius.unwrap_or_else(|| slot_radius(a, b, to)) < 1e-6) =>
            {
                let (p, q) = slot_ends(middle, a, b.unwrap_or_else(|| slot_end(middle, a, to, length)));
                self.leave_line(p, q);
            }
            Tool::Ellipse { center: Some(c), major } => {
                let m = major.unwrap_or(to);
                self.add_ellipse(c, m, if both_axes { c.distance(m) / 2.0 } else { ellipse_minor(c, m, to) });
            }
            Tool::Spline { points, control } => self.finish_pen_curve(begun, &points, control, to),
            _ => self.click_at(end, false),
        }
    }

    fn leave_line(&mut self, a: DVec2, b: DVec2) {
        if a.distance(b) > 1e-6 {
            self.add_line(a, b);
        }
    }

    /// The curve the stroke went on with gets `to` as its new end; else there's a new one from `points`' last to `to`.
    fn finish_pen_curve(&mut self, begun: &Begun, points: &[DVec2], control: bool, to: DVec2) {
        let Some(from) = points.last().filter(|p| p.distance(to) > 1e-6) else { return };
        let (from, at) = ([from.x, from.y], [to.x, to.y]);
        let made = match &begun.longer {
            Some((entity, first, all)) if all.len() == points.len() => {
                let end = if *first { "first" } else { "last" };
                self.run("add_spline_point", json!({ "entity": entity, "at": at, "end": end }))
            }
            _ if control => self.run("spline", json!({ "points": [from, at], "control": true })),
            _ => match begun.handle {
                Some(h) => self.run("spline", json!({ "points": [from, at], "handles": [[h.x, h.y], null] })),
                None => self.run("spline", json!({ "points": [from, at] })),
            },
        };
        if let Some(v) = made {
            self.select_new_entity(&v);
        }
    }

    /// Return while the pen draws a curve: it ends where the pen is. False when it isn't drawing one.
    pub(in crate::workspace) fn end_pen_curve(&mut self) -> bool {
        let Some(begun) = self.pen_stroke.begun.clone() else { return false };
        let (Tool::Spline { points, control }, Some(to)) = (self.tool.clone(), begun.to) else { return false };
        self.finish_pen_curve(&begun, &points, control, to);
        self.forget_stroke(begun.before.without_pending().unwrap_or(begun.before));
        true
    }

    /// Escape or Undo while the pen draws, or the stroke cut short: nothing is made. False when it isn't drawing.
    pub(in crate::workspace) fn drop_pen_stroke(&mut self) -> bool {
        let Some(begun) = self.pen_stroke.begun.take() else { return false };
        self.forget_stroke(begun.before);
        true
    }

    /// The stroke is over: `tool` stays in hand.
    fn forget_stroke(&mut self, tool: Tool) {
        self.tool = tool;
        self.sketch_drag = None;
        self.pen_stroke.clear();
        (self.numeric, self.line_len, self.rect_width) = (None, None, None);
    }

    /// A shape begun by no stroke goes: a first point placed as the pen tapped the plane, or what the mouse left waiting
    /// (a curve of two points or more is finished). The tool stays in hand.
    pub(super) fn drop_begun_shape(&mut self) {
        let Some(fresh) = self.tool.without_pending() else { return };
        match &self.tool {
            // Three taps make it, too.
            Tool::ByPoints { shape: PointShape::Circle3, .. } => return,
            Tool::Spline { points, control } if points.len() > 1 => {
                let (points, control) = (points.clone(), *control);
                self.finish_spline(points, control);
            }
            _ => self.tool = fresh,
        }
        (self.numeric, self.line_len, self.rect_width) = (None, None, None);
    }

    /// A tap of the pen with a drawing tool in hand picks the point or curve of the sketch that it's on, or lets go of
    /// what was picked.
    pub(super) fn pen_taps(&mut self, c: Pos2) {
        if matches!(self.tool, Tool::ByPoints { shape: PointShape::Circle3, .. }) {
            return self.click_at(c, false);
        }
        self.drop_begun_shape();
        let curve = |ws: &Self| {
            ws.pick_at(c)
                .map(|(p, _)| p)
                .filter(|p| matches!(p, Pick::SketchEntity { sketch, .. } if Some(*sketch) == ws.session.active_sketch))
        };
        self.session.selection = self.sketch_point_at(c).or_else(|| curve(self)).into_iter().collect();
        self.just_drawn.clear();
        self.live_step = None;
    }

    /// What is picked shows its handles and buttons: with no tool on, and with the pen's drawing tool between strokes.
    pub(in crate::workspace) fn shows_picked(&self) -> bool {
        let between = || self.by_pen() && self.tool.is_sketch_tool() && self.sketch_drag.is_none() && self.tool.without_pending().is_none();
        matches!(self.tool, Tool::Idle) || between()
    }

    /// The tool in hand, whatever the pen's stroke makes of it for the moment.
    pub(in crate::workspace) fn tool_in_hand(&self) -> &Tool {
        self.pen_stroke.begun.as_ref().map_or(&self.tool, |b| &b.before)
    }

    /// The ellipse being drawn about `center` with the pointer at `c`: where its first axis ends, and half its other one
    /// once it has one. A stroke of the pen gives both, the second half as long as the first, as observed.
    pub(super) fn ellipse_axes(&self, center: DVec2, major: Option<DVec2>, c: DVec2) -> (DVec2, Option<f64>) {
        match major {
            Some(m) => (m, Some(ellipse_minor(center, m, c))),
            None => (c, self.pen_stroke.begun.is_some().then(|| center.distance(c) / 2.0)),
        }
    }

    /// The handles of the curve being drawn.
    pub(super) fn drawn_handles(&self) -> Vec<Option<DVec2>> {
        self.pen_stroke.begun.as_ref().and_then(|b| b.handle).map(Some).into_iter().collect()
    }

    /// The curve of the open sketch that the pen is making longer.
    pub(super) fn longer_curve(&self) -> Option<u32> {
        let Tool::Spline { points, .. } = &self.tool else { return None };
        let (entity, _, all) = self.pen_stroke.begun.as_ref()?.longer.as_ref()?;
        (all.len() == points.len()).then_some(*entity)
    }

    /// The model with that curve as it will be: the old one doesn't show beside it.
    pub(in crate::workspace) fn doc_with_longer_curve(&self) -> Option<Document> {
        let entity = self.longer_curve()?;
        let begun = self.pen_stroke.begun.as_ref()?;
        let (_, first, _) = begun.longer.as_ref()?;
        let mut doc = self.session.doc.clone();
        doc.sketch_mut(self.session.active_sketch?)?.spline_goes_on(entity, begun.to?, *first, false).ok()?;
        Some(doc)
    }
}

/// The handle a curve from `a` to `b` gets at `a` to set off as the stroke did (measured): a quarter of the way to `b`
/// long, turned as the stroke's place a little way out is from its end.
fn sets_off(path: &[DVec2], px: f64, a: DVec2, b: DVec2) -> Option<DVec2> {
    let (start, end) = (*path.first()?, *path.last()?);
    // (Between two of its places, which a quick stroke has far apart.)
    let past = path.iter().position(|p| p.distance(start) >= SETS_OFF * px)?;
    let (near, far) = (*path.get(past.checked_sub(1)?)?, path[past]);
    let (d, e) = (near.distance(start), far.distance(start));
    let (out, on) = (near.lerp(far, (SETS_OFF * px - d) / (e - d)) - start, end - start);
    let turned = on.perp_dot(out).atan2(on.dot(out)).clamp(-MOST_TURNED, MOST_TURNED);
    Some(DVec2::from_angle(turned).rotate(b - a) / 4.0).filter(|h| h.is_finite() && h.length() > 1e-9)
}

/// The place of a bent stroke farthest beside the line from its start to its end; `None` where it's straight. `had`: it
/// had one a moment ago, and keeps it a little longer than it takes to get one, so the shape doesn't flicker.
fn bulge(path: &[DVec2], px: f64, had: bool) -> Option<DVec2> {
    let (a, b) = (*path.first()?, *path.last()?);
    let side = (b - a).try_normalize()?.perp();
    let beside = |p: &DVec2| (*p - a).dot(side).abs();
    path.iter().copied().max_by(|p, q| beside(p).total_cmp(&beside(q))).filter(|p| beside(p) >= px * if had { 5.0 } else { 7.0 })
}

/// The corner of a stroke that goes straight, turns and goes straight again. Going back on a way it came, as a hand does to
/// fix a length, is no corner and hides none. `had` as for [`bulge`].
fn corner(path: &[DVec2], px: f64, had: bool) -> Option<DVec2> {
    // Few enough places to try each.
    let step = path.len().div_ceil(128).max(1);
    let mut pts: Vec<DVec2> = path.iter().copied().step_by(step).collect();
    pts.extend(path.last().filter(|_| path.len() % step != 1 % step));
    let start = *pts.first()?;
    let farthest =
        |from: DVec2, on: &[DVec2]| on.iter().copied().max_by(|p, q| p.distance(from).total_cmp(&q.distance(from))).unwrap_or(from);
    let off = |from: DVec2, to: DVec2, on: &[DVec2]| on.iter().map(|p| beside_way(*p, from, to).powi(2)).sum::<f64>();
    let (mut best, mut least) = (None, f64::INFINITY);
    for (k, at) in pts.iter().enumerate() {
        let (one, two) = pts.split_at(k);
        let out = farthest(*at, two);
        if at.distance(start) < 20.0 * px || out.distance(*at) < 12.0 * px {
            continue;
        }
        let far = off(start, farthest(start, &pts[..=k]), one) + off(*at, out, two);
        if far < least {
            (best, least) = (Some((*at, out)), far);
        }
    }
    let (at, out) = best?;
    let (one, two) = (at - start, out - at);
    let turn = one.perp_dot(two).atan2(one.dot(two)).abs();
    let whole = farthest(start, &pts);
    let bow = |from: DVec2, to: DVec2, on: &[DVec2]| on.iter().map(|p| beside_way(*p, from, to)).fold(0.0, f64::max);
    let (sharp, share, wide) = if had { (0.26, 0.5, 5.0) } else { (0.38, 0.35, 7.0) };
    // (A hook where the pen came down is no side of its own: that one is far from straight.)
    let first = pts.iter().position(|p| *p == at).map_or(&pts[..], |k| &pts[..k]);
    let found = turn >= sharp && bow(start, at, first) < 0.3 * one.length() && bow(start, whole, &pts) >= wide * px;
    (found && least.sqrt() < share * off(start, whole, &pts).sqrt()).then_some(at)
}

/// How far `p` is from the straight way from `a` to `b`.
fn beside_way(p: DVec2, a: DVec2, b: DVec2) -> f64 {
    let d = b - a;
    let t = if d.length_squared() > 0.0 { ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
    p.distance(a + d * t)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use egui::{Pos2, pos2, vec2};
    use glam::{DVec2, dvec2};
    use shapecraft_doc::{Pick, SketchEntity};

    use super::super::in_app::{frame, look_from, screen};
    use super::super::pen_lift::tests::{A, B, C, CURVE, Glass, LINE, THREE, tools};
    use super::{bulge, corner, pen_fit, sets_off};
    use crate::tablet::PointerPhase;
    use crate::workspace::tools::PointShape;
    use crate::workspace::{Tool, Workspace};

    const D: Pos2 = pos2(520.0, 520.0);

    /// The open sketch's fit-point curves: their points on screen, how many handles are set, and whether they're closed.
    fn curves(ws: &Workspace) -> Vec<(Vec<Pos2>, usize, bool)> {
        let of = |e: &SketchEntity| match e {
            SketchEntity::Spline { points, handles, closed } => {
                Some((points.iter().map(|p| screen(ws, *p)).collect(), handles.iter().flatten().count(), *closed))
            }
            _ => None,
        };
        ws.session.active_sketch().unwrap().entities.iter().filter_map(of).collect()
    }

    /// Whether these are about the same places (the pen's snap to the grid).
    fn near(got: &[Pos2], want: &[Pos2]) -> bool {
        got.len() == want.len() && got.iter().zip(want).all(|(a, b)| a.distance(*b) < 9.0)
    }

    /// Looking straight down on the sketch, with nothing to snap to.
    fn free(tool: Tool) -> Glass {
        let mut g = Glass::new(tool);
        look_from(&g.ctx, &mut g.ws, shapecraft_render::StandardView::Top);
        (g.ws.snap_opts.grid, g.ws.snap_opts.guide_lines, g.ws.snap_opts.guide_points) = (false, false, false);
        g
    }

    /// A stroke, another from its end, a tap on the point between them, a pull on its dot: all with the tool in hand.
    #[test]
    fn a_curve_grows_by_strokes_and_a_tap_brings_its_handles() {
        let mut g = Glass::new(CURVE);
        g.stroke(&[A, C]);
        g.ready(&CURVE, "one stroke");
        let made = curves(&g.ws);
        assert!(matches!(&made[..], [(p, 1, false)] if near(p, &[A, C])), "with the handle it set off along: {made:?}");
        assert!(g.ws.session.selection.is_empty() && g.ws.spline_handles().is_empty());
        // A hand doesn't come down on the end exactly.
        g.stroke(&[C + vec2(9.0, -8.0), B]);
        g.ready(&CURVE, "two strokes");
        let made = curves(&g.ws);
        assert!(matches!(&made[..], [(p, 0, false)] if near(p, &[A, C, B])), "one curve, finding its own way again: {made:?}");
        // The tap picks the point between: its two dots, the padlock and the corner button.
        let middle = made[0].0[1];
        g.tap(middle + vec2(3.0, 4.0));
        g.ready(&CURVE, "a tap");
        assert!(matches!(g.ws.session.selection[..], [Pick::SketchPoint { entity: 0, index: 1, .. }]), "{:?}", g.ws.session.selection);
        let dots = g.ws.spline_handles();
        assert!(dots.len() == 2 && dots.iter().all(|d| d.index == 1 && !d.set), "{dots:?}");
        assert!(g.ws.lock_button().is_some() && g.ws.corner_button().is_some());
        assert_eq!(curves(&g.ws), made, "nothing is drawn");
        // Pulled, the dot is green and stays; nothing asks for Done.
        let steps = g.ws.session.undo_depth();
        let from = screen(&g.ws, dots[0].end);
        let to = from + vec2(10.0, 60.0);
        g.stroke(&[from, to]);
        g.ready(&CURVE, "a pull");
        let dots = g.ws.spline_handles();
        assert!(dots.len() == 2 && dots.iter().all(|d| d.set) && screen(&g.ws, dots[0].end).distance(to) < 2.0, "{dots:?}");
        assert!(matches!(&curves(&g.ws)[..], [(p, 1, false)] if *p == made[0].0), "{:?}", curves(&g.ws));
        assert!(!g.ws.is_live() && g.ws.session.undo_depth() == steps + 1, "one step");
        // Undo takes back the pull, then one stroke after the other.
        g.act("undo");
        assert_eq!(curves(&g.ws), made);
        g.act("redo");
        assert_eq!(curves(&g.ws)[0].1, 1);
        for left in [made, vec![(vec![], 1, false)], vec![]] {
            g.act("undo");
            g.ready(&CURVE, "undo");
            let now = curves(&g.ws);
            assert!(now.len() == left.len() && now.iter().zip(&left).all(|(a, b)| a.1 == b.1 && (b.0.is_empty() || a.0 == b.0)), "{now:?}");
        }
    }

    #[test]
    fn a_curve_goes_on_from_either_end_and_closes_at_the_other() {
        let mut g = Glass::new(CURVE);
        g.stroke(&[A, C]);
        g.stroke(&[A, D]);
        g.stroke(&[C, B]);
        let made = curves(&g.ws);
        assert!(matches!(&made[..], [(p, 0, false)] if near(p, &[D, A, C, B])), "{made:?}");
        // While the pen draws, the curve shows once, as it will be.
        g.pull(&[B, pos2(760.0, 560.0)]);
        assert_eq!(g.ws.longer_curve(), Some(0));
        let shown = g.ws.doc_with_longer_curve().unwrap();
        let sketch = g.ws.session.active_sketch.unwrap();
        let points = |d: &shapecraft_doc::Document| match &d.sketch(sketch).unwrap().entities[..] {
            [SketchEntity::Spline { points, .. }] => points.len(),
            e => panic!("{e:?}"),
        };
        assert_eq!((points(&shown), points(&g.ws.session.doc)), (5, 4));
        // Up to the other end it closes, smoothly.
        g.slide(pos2(760.0, 560.0), D);
        g.lift(D);
        let made = curves(&g.ws);
        assert!(matches!(&made[..], [(p, 0, true)] if near(p, &[D, A, C, B, D]) && p[0] == p[4]), "{made:?}");
        // The point it closes at has one handle to both sides, as the others have.
        for at in [D, A, C, B] {
            g.tap(at);
            assert_eq!(g.ws.spline_handles().len(), 2, "at {at}: {:?}", g.ws.session.selection);
            assert!(g.ws.corner_button().is_some());
        }
        g.tap(D);
        let dot = g.ws.spline_handles()[0];
        let from = screen(&g.ws, dot.end);
        g.stroke(&[from, from + vec2(-30.0, 24.0)]);
        let dots = g.ws.spline_handles();
        assert!(dots.len() == 2 && dots.iter().all(|d| d.set), "{dots:?}");
        assert!((dots[0].end + dots[1].end - dots[0].point * 2.0).length() < 1e-9, "one mirrors the other");
        assert!(curves(&g.ws)[0].2, "still closed");
        g.tap(from + vec2(-30.0, 24.0) + vec2(0.0, 200.0));
        // From one of its points, or from beside it, a stroke is a curve of its own.
        for from in [D, C, pos2(900.0, 300.0)] {
            let n = curves(&g.ws).len();
            g.stroke(&[from, from + vec2(60.0, 130.0)]);
            let made = curves(&g.ws);
            assert!(made.len() == n + 1 && made[n].0.len() == 2 && near(&made[n].0[..1], &[from]), "{made:?}");
        }
    }

    #[test]
    fn two_points_do_not_close_and_the_latest_of_two_curves_goes_on() {
        // Back from one end of a two-point curve to the other: a second one beside it.
        let mut g = Glass::new(CURVE);
        g.stroke(&[A, B]);
        g.stroke(&[B, C + vec2(0.0, 20.0), A]);
        let made = curves(&g.ws);
        assert!(matches!(&made[..], [(p, ..), (q, 1, false)] if p.len() == 2 && q.len() == 2 && q[0] == p[1] && q[1] == p[0]), "{made:?}");
        // Two curves end at A and B now. The latest goes on, unless the other is picked.
        g.stroke(&[B, B + vec2(90.0, 80.0)]);
        assert_eq!(curves(&g.ws).iter().map(|c| c.0.len()).collect::<Vec<_>>(), [2, 3]);
        g.act("undo");
        let sketch = g.ws.session.active_sketch.unwrap();
        g.ws.session.selection = vec![Pick::SketchEntity { sketch, entity: 0 }];
        g.stroke(&[B, B + vec2(90.0, 80.0)]);
        assert_eq!(curves(&g.ws).iter().map(|c| c.0.len()).collect::<Vec<_>>(), [3, 2]);
        // Beside another curve's point the pen means that one, not an end a little farther off.
        let mut g = free(CURVE);
        g.stroke(&[A, C]);
        g.stroke(&[C + vec2(20.0, 60.0), B]);
        assert_eq!(curves(&g.ws).len(), 2, "that is no end of the first");
        g.stroke(&[C + vec2(20.0, 60.0), D]);
        assert_eq!(curves(&g.ws).iter().map(|c| c.0.len()).collect::<Vec<_>>(), [2, 3]);
    }

    #[test]
    fn a_control_curve_grows_by_strokes_too() {
        let control = Tool::Spline { points: Vec::new(), control: true };
        let mut g = Glass::new(control.clone());
        let poles = |g: &Glass| match &g.made()[..] {
            [SketchEntity::ControlSpline { poles }] => poles.iter().map(|p| screen(&g.ws, *p)).collect::<Vec<_>>(),
            e => panic!("{e:?}"),
        };
        g.stroke(&[A, C]);
        g.stroke(&[C, B]);
        g.stroke(&[A, D]);
        g.ready(&control, "three strokes");
        assert!(near(&poles(&g), &[D, A, C, B]), "{:?}", poles(&g));
        g.tap(poles(&g)[2]);
        assert!(matches!(g.ws.session.selection[..], [Pick::SketchPoint { entity: 0, index: 2, .. }]), "{:?}", g.ws.session.selection);
        assert!(g.ws.lock_button().is_some() && g.ws.corner_button().is_none() && g.ws.spline_handles().is_empty());
        // A fit-point curve that ends there is another kind: the stroke begins its own.
        g.ws.tool = CURVE;
        g.stroke(&[B, B + vec2(100.0, 90.0)]);
        assert_eq!(g.made().len(), 2, "{:?}", g.made());
    }

    /// Measured: strokes with a bump `height` times their length high set off this many degrees from the line between their
    /// ends.
    #[test]
    fn a_new_curve_sets_off_as_the_stroke_did() {
        for (length, height, degrees) in [
            (180.6, 0.165, 24.67),
            (103.0, 0.165, 18.11),
            (387.0, 0.165, 26.76),
            (180.6, 0.08, 12.57),
            (180.6, -0.12, -17.71),
            (180.6, 0.33, 30.0),
            (180.6, 0.0, 0.0),
        ] {
            let n = (length / 3.0) as usize;
            let path: Vec<DVec2> = (0..=n)
                .map(|k| k as f64 / n as f64)
                .map(|t| dvec2(length * t, length * height * (std::f64::consts::PI * t).sin()))
                .collect();
            let (a, b) = (dvec2(3.0, -2.0), dvec2(3.0, 38.0));
            let handle = sets_off(&path, 1.0, a, b).unwrap();
            assert!((handle.length() - 10.0).abs() < 1e-9, "a quarter of the way");
            let got = (b - a).perp_dot(handle).atan2((b - a).dot(handle)).to_degrees();
            assert!((got - degrees).abs() < 1.0, "{length} long, {height} high: {got}, measured {degrees}");
        }
        assert!(sets_off(&[DVec2::ZERO, dvec2(40.0, 0.0)], 1.0, DVec2::ZERO, DVec2::X).is_none(), "too short to say");
        // The curve drawn has it, on the side the stroke went.
        let mut g = free(CURVE);
        g.stroke(&[A, A + vec2(50.0, -40.0), A + vec2(150.0, -40.0), A + vec2(200.0, 0.0)]);
        let [SketchEntity::Spline { points, handles, .. }] = &g.made()[..] else { panic!("{:?}", g.made()) };
        let (chord, handle) = (points[1] - points[0], handles[0].unwrap());
        assert!((handle.length() - chord.length() / 4.0).abs() < 1e-6 && handles[1..].iter().all(Option::is_none));
        let turned = chord.perp_dot(handle).atan2(chord.dot(handle)).to_degrees();
        assert!((29.0..30.01).contains(&turned), "{turned}");
    }

    fn arc(from: Pos2, around: Pos2, degrees: f32) -> Vec<Pos2> {
        let (r, start) = ((from - around).length(), (from - around).angle());
        (0..=40).map(|k| start + (degrees * k as f32 / 40.0).to_radians()).map(|a| around + r * vec2(a.cos(), a.sin())).collect()
    }

    #[test]
    fn an_arc_bends_as_the_stroke_does() {
        let tool = Tool::Arc { a: None, b: None };
        for degrees in [40.0, -40.0, 90.0, -120.0, 200.0, -280.0] {
            let mut g = free(tool.clone());
            let along = arc(A, A + vec2(90.0, 40.0), degrees);
            g.stroke(&along);
            g.ready(&tool, "an arc");
            let [SketchEntity::Arc { a, mid, b }] = g.made()[..] else { panic!("{degrees}: {:?}", g.made()) };
            let (c, r) = shapecraft_doc::circle_through(a, mid, b).unwrap();
            let radius = r / g.ws.camera.world_per_pixel(g.ws.size().y);
            assert!(screen(&g.ws, c).distance(A + vec2(90.0, 40.0)) < 6.0 && (radius - 98.5).abs() < 6.0, "{degrees}: {c} {radius}");
            assert!(screen(&g.ws, mid).distance(along[20]) < 8.0, "on the same side: {degrees}");
            assert!(screen(&g.ws, a).distance(along[0]) < 1.5 && screen(&g.ws, b).distance(along[40]) < 1.5);
        }
    }

    #[test]
    fn a_stroke_with_a_corner_gives_two_sides_a_width_or_a_third_point() {
        let (k, end) = (A + vec2(180.0, 20.0), A + vec2(160.0, 110.0));
        let on = |g: &Glass, p: Pos2| g.ws.on_sketch(p).unwrap();
        // A hand's stroke: wavy, and with a rounded corner.
        let wavy: Vec<Pos2> = {
            let at = |t: f32| if t < 0.5 { A + (k - A) * (2.0 * t) } else { k + (end - k) * (2.0 * t - 1.0) };
            let round = |t: f32| (at(t - 0.02) + at(t).to_vec2() + at(t + 0.02).to_vec2()).to_vec2() / 3.0;
            (0..=80)
                .map(|n| n as f32 / 80.0)
                .map(|t| if t < 0.03 || t > 0.97 { at(t) } else { round(t).to_pos2() + 1.2 * vec2((40.0 * t).sin(), (31.0 * t).cos()) })
                .collect()
        };
        for along in [vec![A, k, end], wavy] {
            let hand = if along.len() > 3 { 6.0 } else { 3.0 };
            // Rectangle: along the first side, and out as wide as the stroke ended beside it.
            let tool = Tool::Rect3 { a: None, b: None };
            let mut g = free(tool.clone());
            g.stroke(&along);
            g.ready(&tool, "a rectangle");
            let sides: Vec<(DVec2, DVec2)> =
                g.made().iter().map(|e| if let SketchEntity::Line { a, b } = e { (*a, *b) } else { panic!("{e:?}") }).collect();
            assert_eq!(sides.len(), 4, "{sides:?}");
            assert!(screen(&g.ws, sides[0].0).distance(A) < hand && screen(&g.ws, sides[0].1).distance(k) < hand, "{sides:?}");
            let side = (sides[0].1 - sides[0].0).normalize();
            let (width, want) = (sides[1].0.distance(sides[1].1), (on(&g, end) - sides[0].0).perp_dot(side).abs());
            assert!((width - want).abs() < 0.02 * want, "{width} {want}");

            // Slot: from center to center, and out to its side.
            for middle in [false, true] {
                let tool = Tool::Slot { middle, a: None, b: None, length: None, radius: None };
                let mut g = free(tool.clone());
                g.stroke(&along);
                g.ready(&tool, "a slot");
                let made = g.made();
                let far = |p: Pos2| {
                    let p = on(&g, p);
                    let off = |e: &SketchEntity| match *e {
                        SketchEntity::Line { a, b } => super::beside_way(p, a, b),
                        SketchEntity::Arc { a, mid, b } => {
                            shapecraft_doc::circle_through(a, mid, b).map_or(f64::MAX, |(c, r)| (p.distance(c) - r).abs())
                        }
                        _ => f64::MAX,
                    };
                    made.iter().map(off).fold(f64::MAX, f64::min) / g.ws.camera.world_per_pixel(g.ws.size().y)
                };
                assert!(made.len() >= 4, "{made:?}");
                assert!(far(end) < f64::from(hand), "its side goes through the stroke's end: {}", far(end));
                // Its rounded end lies as far past the center.
                let radius = f64::from(((end - A) - (k - A).normalized() * (end - A).dot((k - A).normalized())).length());
                let past = k + (k - A).normalized() * radius as f32;
                assert!(far(past) < 2.0 * f64::from(hand), "middle {middle}: {}", far(past));
            }

            // A circle through the stroke's start, its corner and its end.
            let mut g = free(THREE);
            g.stroke(&along);
            g.ready(&THREE, "a circle");
            let [SketchEntity::Circle { center, radius }] = g.made()[..] else { panic!("{:?}", g.made()) };
            let (c, r) = shapecraft_doc::circle_through(on(&g, A), on(&g, k), on(&g, end)).unwrap();
            assert!(center.distance(c) < 0.06 * r && (radius - r).abs() < 0.06 * r, "{center} {radius}, {c} {r}");
        }
    }

    /// The same shapes while they are drawn: what shows is what lifting the pen leaves.
    #[test]
    fn a_shape_shows_as_it_will_be() {
        let mut g = free(Tool::Rect3 { a: None, b: None });
        let (k, end) = (A + vec2(180.0, 20.0), A + vec2(160.0, 110.0));
        g.pull(&[A, k]);
        assert!(matches!(g.ws.tool, Tool::Rect3 { a: Some(_), b: None }), "straight so far: {:?}", g.ws.tool);
        g.slide(k, end);
        assert!(matches!(g.ws.tool, Tool::Rect3 { b: Some(_), .. }), "{:?}", g.ws.tool);
        // Back at the corner it has no width: the side alone is left.
        g.slide(end, k);
        g.lift(k);
        let (a, b) = (g.ws.on_sketch(A).unwrap(), g.ws.on_sketch(k).unwrap());
        assert!(
            matches!(g.made()[..], [SketchEntity::Line { a: p, b: q }] if p.distance(a) < 0.5 && q.distance(b) < 0.5),
            "{:?}",
            g.made()
        );
        // A circle's kind follows the bend, and goes back.
        let mut g = free(THREE);
        g.pull(&[A, k]);
        assert!(matches!(&g.ws.tool, Tool::ByPoints { shape: PointShape::Circle2, pts } if pts.len() == 1), "{:?}", g.ws.tool);
        assert!(matches!(g.ws.tool_in_hand(), Tool::ByPoints { shape: PointShape::Circle3, .. }));
        g.slide(k, end);
        assert!(matches!(&g.ws.tool, Tool::ByPoints { shape: PointShape::Circle3, pts } if pts.len() == 2), "{:?}", g.ws.tool);
        g.lift(end);
        g.ready(&THREE, "lifted");
        // An ellipse is whole from the start, half as wide as long.
        let mut g = free(Tool::Ellipse { center: None, major: None });
        g.pull(&[A, k]);
        let (c, m) = (g.ws.on_sketch(A).unwrap(), g.ws.on_sketch(k).unwrap());
        let (end, half) = g.ws.ellipse_axes(c, None, m);
        assert!(end == m && (half.unwrap() - c.distance(m) / 2.0).abs() < 1e-9);
        g.lift(k);
        let [SketchEntity::Ellipse { rx, ry, .. }] = g.made()[..] else { panic!("{:?}", g.made()) };
        assert!((ry - rx / 2.0).abs() < 1e-9 && (rx - c.distance(m)).abs() < 0.01 * rx, "{rx} {ry}");
        assert!(g.ws.ellipse_axes(c, None, m).1.is_none(), "the mouse gives one axis at a time");
    }

    #[test]
    fn a_tap_picks_with_the_tool_in_hand() {
        for tool in tools().into_iter().filter(|t| !matches!(t, Tool::ByPoints { shape: PointShape::Circle3, .. })) {
            let mut g = Glass::new(CURVE);
            g.stroke(&[A, C]);
            g.stroke(&[C, B]);
            g.ws.tool = tool.clone();
            g.hover();
            let made = format!("{:?}", g.made());
            // On the curve, away from its points: all of it, with every handle.
            let SketchEntity::Spline { points, .. } = &g.made()[0] else { panic!() };
            let on = screen(&g.ws, shapecraft_doc::spline_points(points, &[], false, 8)[4]);
            g.tap(on);
            assert!(
                matches!(g.ws.session.selection[..], [Pick::SketchEntity { entity: 0, .. }]),
                "{tool:?}: {:?} at {on}, {:?}",
                g.ws.session.selection,
                curves(&g.ws)
            );
            assert_eq!(g.ws.spline_handles().len(), 4, "{tool:?}");
            g.tap(C);
            assert!(matches!(g.ws.session.selection[..], [Pick::SketchPoint { index: 1, .. }]), "{tool:?}: {:?}", g.ws.session.selection);
            assert_eq!(g.ws.spline_handles().len(), 2, "{tool:?}");
            // Nothing there: nothing picked.
            g.tap(pos2(500.0, 600.0));
            assert!(g.ws.session.selection.is_empty(), "{tool:?}: {:?}", g.ws.session.selection);
            g.ready(&tool, "after taps");
            assert_eq!(format!("{:?}", g.made()), made, "{tool:?}: nothing drawn");
            // A stroke lets go of it too.
            g.tap(C);
            g.stroke(&[pos2(560.0, 600.0), pos2(700.0, 640.0)]);
            assert!(g.ws.session.selection.is_empty() && g.ws.spline_handles().is_empty(), "{tool:?}");
        }
    }

    #[test]
    fn the_buttons_of_a_picked_point_work_with_the_tool_in_hand() {
        for slip in [vec2(0.0, 0.0), vec2(9.0, 4.0)] {
            let mut g = Glass::new(CURVE);
            g.stroke(&[A, C]);
            g.stroke(&[C, B]);
            g.tap(C);
            for locked in [false, true] {
                // (Locked, it isn't picked any more, as with the mouse.)
                g.tap(C);
                let (r, .., was) = g.ws.lock_button().unwrap();
                assert_eq!(was, locked, "the padlock");
                g.stroke(&[r.center(), r.center() + slip]);
                g.ready(&CURVE, "the padlock");
            }
            g.tap(C);
            assert!(!g.ws.lock_button().unwrap().3);
            let at = g.ws.corner_button().unwrap().0.center();
            g.stroke(&[at, at + slip]);
            g.ready(&CURVE, "the corner button");
            assert_eq!(curves(&g.ws).iter().map(|c| c.0.len()).collect::<Vec<_>>(), [2, 2], "two curves that meet in a corner");
        }
        // On a closed curve too, also where it closes: it stays one, and can have a corner there.
        for at in [A, B] {
            let mut g = Glass::new(CURVE);
            for along in [[A, C], [C, B], [B, A]] {
                g.stroke(&along);
            }
            assert!(curves(&g.ws)[0].2, "{:?}", curves(&g.ws));
            g.tap(at);
            let button = g.ws.corner_button().unwrap().0.center();
            g.tap(button);
            g.ready(&CURVE, "the corner button of a closed curve");
            let now = curves(&g.ws);
            assert!(matches!(&now[..], [(p, 0, false)] if p.len() == 4 && p[0] == p[3] && near(&p[..1], &[at])), "at {at}: {now:?}");
        }
        // Delete takes what is picked, and Escape puts the tool down.
        let mut g = Glass::new(CURVE);
        g.stroke(&[A, C]);
        g.stroke(&[pos2(560.0, 600.0), pos2(700.0, 640.0)]);
        g.tap(screen(
            &g.ws,
            match &g.made()[0] {
                SketchEntity::Spline { points, .. } => (points[0] + points[1]) / 2.0,
                e => panic!("{e:?}"),
            },
        ));
        assert!(matches!(g.ws.session.selection[..], [Pick::SketchEntity { entity: 0, .. }]), "{:?}", g.ws.session.selection);
        g.press(egui::Key::Delete);
        assert_eq!(curves(&g.ws).len(), 1, "{:?}", g.made());
        g.ws.tool = CURVE;
        g.press(egui::Key::Escape);
        assert!(matches!(g.ws.tool, Tool::Idle) && g.ws.session.active_sketch.is_some(), "{:?}", g.ws.tool);
    }

    #[test]
    fn a_stroke_given_up_half_way_draws_nothing() {
        let ways: [(&str, fn(&mut Glass)); 5] = [
            ("Undo", |g| g.ws.act(crate::workspace::toolbar::Action::Command("undo"), "Undo")),
            ("Redo", |g| g.ws.act(crate::workspace::toolbar::Action::Command("redo"), "Redo")),
            ("Escape", |g| g.press(egui::Key::Escape)),
            ("the same tool again", |g| g.ws.start_tool(crate::workspace::toolbar::ToolKind::Spline)),
            ("another tool", |g| g.ws.start_tool(crate::workspace::toolbar::ToolKind::Line)),
        ];
        for tool in tools() {
            for (how, way) in ways {
                let mut g = Glass::new(CURVE);
                g.stroke(&[A, C]);
                g.stroke(&[C, B]);
                g.ws.tool = tool.clone();
                let (made, steps) = (format!("{:?}", g.made()), g.ws.session.undo_depth());
                // (From the end of what is there, so a curve would go on with it.)
                let (from, to) = (B, B + vec2(-30.0, 160.0));
                g.pull(&[from, to]);
                way(&mut g);
                g.pen(PointerPhase::Move, to);
                g.slide(to, to + vec2(-90.0, 20.0));
                g.lift(to + vec2(-90.0, 20.0));
                let what = format!("{tool:?}, {how}");
                assert!(g.ws.tool.is_sketch_tool() && g.ws.tool.without_pending().is_none(), "{what}: {:?}", g.ws.tool);
                assert!(g.ws.sketch_drag.is_none() && g.ws.pen_stroke.begun.is_none() && g.ws.area.is_none(), "{what}");
                assert_eq!((format!("{:?}", g.made()), g.ws.session.undo_depth()), (made.clone(), steps), "{what}");
                if how == "Undo" || how == "Escape" {
                    g.ready(&tool, how);
                }
                // The next one draws.
                g.stroke(&[pos2(560.0, 600.0), pos2(700.0, 640.0)]);
                assert_ne!(format!("{:?}", g.made()), made, "{what}");
            }
        }
        // Escape in a sketch with nothing in it stays there. A number being typed goes first, and the stroke goes on.
        for tool in tools() {
            let mut g = Glass::new(tool.clone());
            g.pull(&[A, C]);
            g.press(egui::Key::Escape);
            g.lift(C);
            assert!(g.ws.session.active_sketch.is_some());
            g.cancelled(&tool, "Escape");
            g.pull(&[A, C]);
            g.ws.numeric = Some("7".into());
            g.press(egui::Key::Escape);
            assert!(g.ws.numeric.is_none() && g.ws.pen_stroke.begun.is_some(), "{tool:?}: {:?}", g.ws.tool);
            g.slide(C, B);
            g.lift(B);
            g.ready(&tool, "Escape took the number");
            let made = format!("{:.3?}", g.made());
            let mut plain = Glass::new(tool.clone());
            plain.stroke(&[A, C, B]);
            assert_eq!(made, format!("{:.3?}", plain.made()), "{tool:?}: as without the number");
        }
    }

    /// A number typed while the pen is down counts when it lifts, as it does with Return.
    #[test]
    fn a_typed_number_sizes_what_the_pen_draws() {
        let (k, end) = (A + vec2(180.0, 20.0), A + vec2(160.0, 110.0));
        let typed = |tool: Tool, along: &[Pos2], number: &str| {
            let mut g = free(tool.clone());
            g.pull(along);
            g.ws.numeric = Some(number.into());
            g.lift(along[along.len() - 1]);
            g.ready(&tool, "a number");
            g.made()
        };
        let made = typed(LINE, &[A, B], "7");
        assert!(matches!(made[..], [SketchEntity::Line { a, b }] if (a.distance(b) - 7.0).abs() < 1e-6), "{made:?}");
        let made = typed(Tool::Circle { center: None }, &[A, B], "7");
        assert!(
            matches!(made[..], [SketchEntity::Circle { radius, .. }] if (radius - 3.5).abs() < 1e-6),
            "a diameter, as with the mouse: {made:?}"
        );
        let made = typed(Tool::Ellipse { center: None, major: None }, &[A, B], "7");
        assert!(
            matches!(made[..], [SketchEntity::Ellipse { rx, ry, .. }] if (rx - 7.0).abs() < 1e-6 && (ry - 3.5).abs() < 1e-6),
            "{made:?}"
        );
        let made = typed(Tool::Rect3 { a: None, b: None }, &[A, k, end], "7");
        let sides: Vec<f64> =
            made.iter().map(|e| if let SketchEntity::Line { a, b } = e { a.distance(*b) } else { panic!("{e:?}") }).collect();
        assert!(sides.len() == 4 && (sides[1] - 7.0).abs() < 1e-6, "{sides:?}");
        let made = typed(Tool::Slot { middle: false, a: None, b: None, length: None, radius: None }, &[A, k, end], "2");
        let round: Vec<f64> = made
            .iter()
            .filter_map(|e| if let SketchEntity::Arc { a, mid, b } = e { shapecraft_doc::circle_through(*a, *mid, *b) } else { None })
            .map(|c| c.1)
            .collect();
        assert!(round.len() == 2 && round.iter().all(|r| (r - 2.0).abs() < 1e-6), "{made:?}");
        // An arc's is how far it goes round, on the side the stroke bends to.
        for degrees in [60.0, -60.0] {
            let along = arc(A, A + vec2(90.0, 40.0), degrees);
            let made = |number: &str| match typed(Tool::Arc { a: None, b: None }, &along, number)[..] {
                [SketchEntity::Arc { a, mid, b }] => (a, mid, b),
                ref other => panic!("{degrees}, {number}: {other:?}"),
            };
            let side = |(a, mid, b): (DVec2, DVec2, DVec2)| (b - a).perp_dot(mid - a).signum();
            let (a, mid, b) = made("90");
            let (c, _) = shapecraft_doc::circle_through(a, mid, b).unwrap();
            assert!(
                (a - c).angle_to(b - c).to_degrees().abs() - 90.0 < 1e-6 && side((a, mid, b)) == side(made("")),
                "{degrees}: {a} {mid} {b}"
            );
        }
        // One that is no number is as if it weren't there.
        let made = typed(Tool::Circle { center: None }, &[A, B], "7+");
        assert!(matches!(made[..], [SketchEntity::Circle { radius, .. }] if (radius - 3.5).abs() > 0.5), "{made:?}");
    }

    #[test]
    fn return_while_the_pen_is_down_ends_its_stroke() {
        let enter = |g: &mut Glass| g.press(egui::Key::Enter);
        // A curve ends where the pen is, also one it goes on with; the rest of the stroke draws nothing.
        for tool in [CURVE, Tool::Spline { points: Vec::new(), control: true }] {
            let mut g = Glass::new(tool.clone());
            for (along, n) in [([A, C], 2), ([C, B], 3)] {
                g.pull(&along);
                enter(&mut g);
                let on = along[1] + vec2(40.0, 90.0);
                g.slide(along[1], on);
                g.lift(on);
                g.ready(&tool, "Return");
                let made = g.made();
                let [SketchEntity::Spline { points, .. } | SketchEntity::ControlSpline { poles: points }] = &made[..] else {
                    panic!("{made:?}")
                };
                assert!(points.len() == n && near(&[screen(&g.ws, points[n - 1])], &along[1..]), "{points:?}");
            }
        }
        // With a number the tools go on as they do with the mouse. It's one shape in the end, whatever the rest of the stroke does.
        for tool in tools() {
            let mut g = Glass::new(tool.clone());
            g.pull(&[A, B]);
            g.ws.numeric = Some("7".into());
            enter(&mut g);
            let on = B + vec2(-30.0, 90.0);
            g.slide(B, on);
            g.lift(on);
            g.ready(&tool, "a number and Return");
            let made = g.made();
            // (A slot has the line between its centers as well.)
            let parts = match tool {
                Tool::Polygon { .. } => made.len().max(3),
                Tool::Slot { .. } => 5,
                _ => 4,
            };
            assert!(made.len() == 1 || made.len() == parts, "{tool:?}: {made:?}");
            assert!(g.ws.search.is_none(), "{tool:?}");
        }
    }

    #[test]
    fn what_the_mouse_left_waiting_is_settled_before_the_pen_draws() {
        // A curve of two points is one; a single point is nothing yet.
        for (clicks, before) in [(vec![A, C], 1), (vec![A], 0)] {
            let mut g = Glass::new(CURVE);
            for at in &clicks {
                g.click(*at);
            }
            assert_eq!(g.ws.tool.placed().len(), clicks.len());
            g.stroke(&[pos2(560.0, 600.0), pos2(700.0, 640.0)]);
            g.ready(&CURVE, "the pen's stroke");
            assert_eq!(curves(&g.ws).iter().map(|c| c.0.len()).collect::<Vec<_>>(), vec![2; before + 1], "{:?}", g.made());
            // So it is when the pen only taps.
            let mut g = Glass::new(CURVE);
            for at in &clicks {
                g.click(*at);
            }
            g.tap(pos2(560.0, 600.0));
            g.ready(&CURVE, "the pen's tap");
            assert_eq!(curves(&g.ws).len(), before, "{:?}", g.made());
        }
        // And the mouse after the pen draws its own way.
        let mut g = Glass::new(CURVE);
        g.stroke(&[A, C]);
        crate::tablet::mark_pen_seen();
        g.ws.pen_input = false;
        for at in [C, B, D] {
            g.click(at);
        }
        frame(&g.ctx, &mut g.ws, Vec::new());
        assert_eq!(g.ws.tool.placed().len(), 3, "{:?}", g.ws.tool);
        assert_eq!(curves(&g.ws).len(), 1);
    }

    #[test]
    fn a_pen_held_on_a_dot_brings_no_wheel() {
        let mut g = Glass::new(CURVE);
        g.stroke(&[A, C]);
        g.stroke(&[C, B]);
        g.tap(C);
        let dot = screen(&g.ws, g.ws.spline_handles()[0].end);
        assert!(g.ws.spline_handle_at(dot).is_some() && g.ws.pen_on_handle(dot) && !g.ws.pen_on_handle(dot + vec2(60.0, 60.0)));
    }

    /// A stroke from here to there, one place every 3 points, with a hand's unrest.
    fn hand(through: &[DVec2], unrest: f64) -> Vec<DVec2> {
        let mut out = vec![through[0]];
        for w in through.windows(2) {
            let n = (w[0].distance(w[1]) / 3.0).ceil() as usize;
            out.extend((1..=n).map(|k| w[0].lerp(w[1], k as f64 / n as f64)));
        }
        let last = out.len() - 1;
        for (k, p) in out.iter_mut().enumerate().filter(|(k, _)| *k > 0 && *k < last) {
            let t = k as f64;
            *p += unrest * dvec2((0.9 * t).sin() + (0.31 * t).cos(), (0.7 * t).cos() - (0.23 * t).sin()) / 2.0;
        }
        out
    }

    #[test]
    fn a_corner_is_found_where_a_stroke_turns() {
        let (o, k) = (DVec2::ZERO, dvec2(150.0, 0.0));
        let turned = |deg: f64, len: f64| k + DVec2::from_angle(deg.to_radians()) * len;
        for unrest in [0.0, 1.5, 2.5] {
            for (deg, len) in [(90.0, 80.0), (-90.0, 25.0), (45.0, 120.0), (-60.0, 60.0), (135.0, 90.0), (160.0, 100.0), (90.0, 300.0)] {
                let path = hand(&[o, k, turned(deg, len)], unrest);
                let at = corner(&path, 1.0, false);
                assert!(at.is_some_and(|p| p.distance(k) < 8.0), "{deg}° for {len}, unrest {unrest}: {at:?}");
                assert!(corner(&path, 1.0, true).is_some());
            }
            // No corner: straight, a smooth bend, a length pulled back, back and forth, a hook where it began.
            let bend = |h: f64| -> Vec<DVec2> {
                (0..=60).map(|n| n as f64 / 60.0).map(|t| dvec2(200.0 * t, h * (std::f64::consts::PI * t).sin())).collect()
            };
            assert!(
                corner(&hand(&bend(50.0), unrest), 1.0, false).is_some_and(|p| p.distance(dvec2(100.0, 50.0)) < 12.0),
                "one bent this much has one"
            );
            for (what, path) in [
                ("straight", hand(&[o, dvec2(220.0, 30.0)], unrest)),
                ("a slight bend", hand(&bend(14.0), unrest)),
                ("pulled back", hand(&[o, dvec2(220.0, 0.0), dvec2(170.0, 0.0)], unrest)),
                ("back and forth", hand(&[o, dvec2(220.0, 0.0), dvec2(150.0, 0.0), dvec2(200.0, 0.0)], unrest)),
                ("a hook", hand(&[o, dvec2(0.0, 9.0), dvec2(200.0, 9.0)], unrest)),
                ("short", hand(&[o, dvec2(14.0, 0.0), dvec2(14.0, 14.0)], unrest)),
            ] {
                assert_eq!(corner(&path, 1.0, false), None, "{what}, unrest {unrest}");
            }
            // A second leg gone too far and back keeps its corner.
            let path = hand(&[o, k, turned(90.0, 120.0), turned(90.0, 80.0)], unrest);
            assert!(corner(&path, 1.0, true).is_some_and(|p| p.distance(k) < 8.0), "unrest {unrest}");
        }
        // The same at any zoom; and a long stroke is as quick.
        let px = 0.02;
        let path: Vec<DVec2> = hand(&[o, k, turned(90.0, 80.0)], 1.0).iter().map(|p| *p * px).collect();
        assert!(corner(&path, px, false).is_some_and(|p| p.distance(k * px) < 8.0 * px));
        let long = hand(&[o, k * 40.0, k * 40.0 + dvec2(0.0, 4000.0)], 1.0);
        assert!(corner(&long, 1.0, false).is_some_and(|p| p.distance(k * 40.0) < 80.0));
        for path in [vec![], vec![o], vec![o, o], vec![o, o, o, k]] {
            assert_eq!((corner(&path, 1.0, false), bulge(&path, 1.0, false)), (None, None), "{path:?}");
        }
    }

    #[test]
    fn a_bend_is_found_where_a_stroke_is_farthest_from_straight() {
        let bend = |h: f64| -> Vec<DVec2> {
            (0..=50).map(|n| n as f64 / 50.0).map(|t| dvec2(200.0 * t, h * (std::f64::consts::PI * t).sin())).collect()
        };
        assert!(bulge(&bend(40.0), 1.0, false).is_some_and(|p| p.distance(dvec2(100.0, 40.0)) < 1.0));
        assert!(bulge(&bend(-40.0), 1.0, false).is_some_and(|p| p.y < -39.0));
        assert_eq!(bulge(&bend(3.0), 1.0, false), None);
        // Kept a little longer than it takes to get.
        assert!(bulge(&bend(6.0), 1.0, false).is_none() && bulge(&bend(6.0), 1.0, true).is_some());
        // How far an arc bends: half its sweep, positive to the left.
        for sweep in [-200.0_f64, -60.0, 40.0, 150.0] {
            let path: Vec<DVec2> = (0..=60).map(|n| DVec2::from_angle((sweep * n as f64 / 60.0).to_radians()) * 100.0).collect();
            let half = pen_fit::bend(&path, 1.0).unwrap().to_degrees();
            assert!((half - sweep / 2.0).abs() < 3.0, "{sweep}: {half}");
        }
        assert_eq!(pen_fit::bend(&hand(&[DVec2::ZERO, dvec2(180.0, 40.0)], 1.0), 1.0), None, "straight");
        assert_eq!(pen_fit::bend(&[], 1.0), None);
    }
}
