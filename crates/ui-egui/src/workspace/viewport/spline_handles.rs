//! The tangent handles of a fit-point spline in the open sketch, as observed: a picked spline shows them all, a picked
//! point its own. One is a line through the point with a dot at each end (at the spline's own ends, on the curve's side
//! only), purple while the curve finds its own way there and green once it has been set. Dragging a dot sets it: the
//! other one mirrors it, and it keeps its length and direction when points move. A locked point's can be dragged too.

use egui::Pos2;
use glam::DVec2;
use shapecraft_doc::{Pick, SketchEntity};
use shapecraft_render::{Overlay, Rgba};

use crate::workspace::Workspace;

/// How near (screen points) a press has to be to a dot; a pen or finger reaches a little further.
const REACH: f32 = 8.0;
/// A picked spline with more points than this (an imported outline) shows no handles until a point is picked.
const MOST_SHOWN: usize = 200;

/// One dot of a handle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(in crate::workspace) struct Dot {
    pub entity: u32,
    pub index: u32,
    /// 1 along the curve, -1 against it.
    pub side: f64,
    pub point: DVec2,
    pub end: DVec2,
    pub set: bool,
}

impl Workspace {
    /// The open sketch's fit-point spline that is picked, or has its one picked point: its number and the point's. A
    /// pattern's copy isn't one, as it's remade from the curve it copies.
    pub(in crate::workspace) fn picked_fit_spline(&self) -> Option<(u32, Option<u32>)> {
        if !self.shows_picked() || self.measuring || self.visualizing || self.drawings.is_some() {
            return None;
        }
        let sk = self.session.active_sketch()?;
        let (sketch, entity, index) = match self.session.selection[..] {
            [Pick::SketchEntity { sketch, entity }] => (sketch, entity, None),
            [Pick::SketchPoint { sketch, entity, index }] => (sketch, entity, Some(index)),
            _ => return None,
        };
        let copy = sk.patterns.iter().any(|p| p.copies.iter().flatten().any(|c| *c == entity));
        let fits = matches!(sk.entities.get(entity as usize), Some(SketchEntity::Spline { .. }));
        (sketch == sk.id && fits && !copy).then_some((entity, index))
    }

    /// The dots of the handles that show.
    pub(in crate::workspace) fn spline_handles(&self) -> Vec<Dot> {
        let Some((entity, only)) = self.picked_fit_spline() else { return Vec::new() };
        let Some(SketchEntity::Spline { points, handles, closed }) =
            self.session.active_sketch().and_then(|sk| sk.entities.get(entity as usize))
        else {
            return Vec::new();
        };
        if only.is_none() && points.len() > MOST_SHOWN {
            return Vec::new();
        }
        let Some(fit) = shapecraft_doc::spline_fit(points, handles, *closed) else { return Vec::new() };
        let k = shapecraft_kernel::spline::handle_scale(points.len(), fit.closed);
        let last = points.len() - 1;
        // A closed one's ends are one point, with one handle to both sides.
        let (closed, only) = (fit.closed, only.map(|o| if fit.closed && o as usize == last { 0 } else { o }));
        let shown = (0..points.len() - usize::from(closed)).filter(|i| only.is_none_or(|o| o as usize == *i));
        shown
            .flat_map(|i| {
                let by = fit.derivative(fit.params[i]).truncate() / k;
                let is_set = |i: usize| handles.get(i).is_some_and(Option::is_some);
                let set = is_set(i) || closed && i == 0 && is_set(last);
                let dot = move |side: f64| Dot { entity, index: i as u32, side, point: points[i], end: points[i] + by * side, set };
                [(i < last).then(|| dot(1.0)), (i > 0 || closed).then(|| dot(-1.0))]
            })
            .flatten()
            .filter(|d| d.end.is_finite() && d.end.distance(d.point) > 1e-9)
            .collect()
    }

    /// The dot a press at `p` takes: the nearest in reach, unless the point it belongs to is nearer still.
    pub(super) fn spline_handle_at(&self, p: Pos2) -> Option<Dot> {
        let plane = self.sketch_plane()?;
        let off = |q: DVec2| self.to_screen(plane.to_world(q)).map_or(f32::MAX, |s| s.distance(p));
        let reach = REACH * self.pick_slop.clamp(1.0, 1.5);
        let near = self.spline_handles().into_iter().map(|d| (off(d.end), d));
        let (_, dot) = near.filter(|(o, d)| *o < reach && *o < off(d.point)).min_by(|a, b| a.0.total_cmp(&b.0))?;
        Some(dot)
    }

    pub(super) fn draw_spline_handles(&self, out: &mut Vec<Overlay>) {
        let (Some(plane), Some(sk)) = (self.sketch_plane(), self.session.active_sketch()) else { return };
        let dots = self.spline_handles();
        let w = |p: DVec2| plane.to_world(p);
        for d in &dots {
            let color = if d.set { Rgba::hex(0x1fae12) } else { Rgba::hex(0x8438ff) };
            out.push(Overlay::Line { a: w(d.point), b: w(d.end), color, width: 1.25 });
        }
        for d in &dots {
            let color = if d.set { Rgba::hex(0x22f71f) } else { Rgba::hex(0xd946ff) };
            out.push(Overlay::PickedPoint { p: w(d.end), color, joined: false, locked: false });
        }
        // With the whole curve picked its points stand out as well, in their own color.
        if matches!(self.picked_fit_spline(), Some((_, None))) {
            for d in dots.iter().filter(|d| d.side > 0.0 || !dots.iter().any(|o| o.index == d.index && o.side > 0.0)) {
                let el = shapecraft_doc::Element::Point { entity: d.entity, index: d.index };
                let locked = shapecraft_doc::constraints::locked_at(&sk.entities, &sk.constraints, el).is_some();
                let color = if locked { Rgba::hex(0x2ecd05) } else { Rgba::hex(0x2e68ff) };
                out.push(Overlay::PickedPoint { p: w(d.point), color, joined: false, locked });
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use egui::{Event, pos2, vec2};
    use serde_json::json;

    use super::super::in_app::{button, drag, frame, screen, sketch_with, tap, watch};
    use super::*;
    use crate::workspace::tools::Tool;

    /// An open sketch with a spline through four points, seen from above.
    fn a_spline() -> (Workspace, egui::Context) {
        let (mut ws, ctx) = sketch_with(&[json!(["spline", {"points": [[-20, -15], [-5, 15], [12, 15], [25, -15]]}])]);
        ws.settings.animate_camera = false;
        ws.tool = Tool::Idle;
        ws.zoom_to_fit();
        for _ in 0..5 {
            frame(&ctx, &mut ws, Vec::new());
        }
        (ws, ctx)
    }

    fn spline(ws: &Workspace) -> (Vec<DVec2>, Vec<Option<DVec2>>) {
        match &ws.session.active_sketch().unwrap().entities[0] {
            SketchEntity::Spline { points, handles, .. } => (points.clone(), handles.clone()),
            e => panic!("{e:?}"),
        }
    }

    fn pick(ws: &mut Workspace, index: Option<u32>) {
        let sketch = ws.session.active_sketch.unwrap();
        ws.session.selection = vec![match index {
            Some(index) => Pick::SketchPoint { sketch, entity: 0, index },
            None => Pick::SketchEntity { sketch, entity: 0 },
        }];
    }

    #[test]
    fn a_picked_spline_shows_every_handle_and_a_picked_point_its_own() {
        let (mut ws, _) = a_spline();
        assert!(ws.spline_handles().is_empty());
        pick(&mut ws, None);
        let shown: Vec<_> = ws.spline_handles().iter().map(|d| (d.index, d.side)).collect();
        assert_eq!(shown, [(0, 1.0), (1, 1.0), (1, -1.0), (2, 1.0), (2, -1.0), (3, -1.0)]);
        for (index, n) in [(0, 1), (1, 2), (3, 1)] {
            pick(&mut ws, Some(index));
            let dots = ws.spline_handles();
            assert!(dots.len() == n && dots.iter().all(|d| d.index == index && !d.set), "{dots:?}");
        }
        // Not with a tool on, nor on a control-point spline.
        ws.tool = Tool::Line { first: None, last: None };
        assert!(ws.spline_handles().is_empty());
        let (mut ws, _) = sketch_with(&[json!(["spline", {"points": [[0, 0], [5, 9], [10, 0]], "control": true}])]);
        ws.tool = Tool::Idle;
        pick(&mut ws, Some(1));
        assert!(ws.spline_handles().is_empty());
    }

    #[test]
    fn dragging_a_dot_sets_the_handle_and_one_undo_takes_it_back() {
        let (mut ws, ctx) = a_spline();
        let before = spline(&ws);
        assert!(before.1.is_empty());
        for (side, to) in [(1.0, DVec2::new(3.0, 22.0)), (-1.0, DVec2::new(-14.0, 20.0))] {
            pick(&mut ws, Some(1));
            let picked = ws.session.selection.clone();
            let dot = ws.spline_handles().into_iter().find(|d| d.side == side).unwrap();
            let (from, end) = (screen(&ws, dot.end), screen(&ws, to));
            watch(&ctx, &mut ws, from, end, |ws, phase| {
                assert_eq!(ws.session.selection, picked, "{phase}");
                assert!(ws.area.is_none() && ws.hover.is_none(), "{phase}");
            });
            frame(&ctx, &mut ws, Vec::new());
            let (points, handles) = spline(&ws);
            assert_eq!(points, before.0);
            let set = handles[1].unwrap();
            assert!(set.distance((to - before.0[1]) * side) < 0.05, "{set} for side {side}");
            assert_eq!(handles.iter().flatten().count(), 1);
            // Both dots stay, mirrored, and say it's set.
            let dots = ws.spline_handles();
            assert!(dots.len() == 2 && dots.iter().all(|d| d.set));
            assert!((dots[0].end + dots[1].end - before.0[1] * 2.0).length() < 1e-9);
            assert_eq!(ws.session.selection, picked);
            let _ = ws.run("undo", json!({}));
            assert_eq!(spline(&ws), before, "one undo");
        }
    }

    #[test]
    fn a_set_handle_stays_as_it_is_while_points_move() {
        let (mut ws, ctx) = a_spline();
        pick(&mut ws, Some(1));
        let dot = ws.spline_handles()[0];
        let (from, to) = (screen(&ws, dot.end), screen(&ws, DVec2::new(3.0, 22.0)));
        drag(&ctx, &mut ws, from, to);
        let set = spline(&ws).1;
        for (index, to) in [(1, DVec2::new(-8.0, 9.0)), (3, DVec2::new(20.0, -4.0))] {
            let (from, to) = (screen(&ws, spline(&ws).0[index]), screen(&ws, to));
            drag(&ctx, &mut ws, from, to);
            assert_eq!(spline(&ws).1, set);
        }
        assert!(spline(&ws).0[1].distance(DVec2::new(-8.0, 9.0)) < 1.0, "{:?}", spline(&ws).0);
        // A locked point's handle can still be dragged.
        ws.session
            .execute("constrain", &json!({"kind": "lock", "entities": [], "elements": [{"kind": "point", "entity": 0, "index": 1}]}))
            .unwrap();
        pick(&mut ws, Some(1));
        let points = spline(&ws).0;
        let dot = ws.spline_handles()[0];
        let (from, to) = (screen(&ws, dot.end), screen(&ws, DVec2::new(2.0, 1.0)));
        drag(&ctx, &mut ws, from, to);
        assert_eq!(spline(&ws).0, points);
        assert!(spline(&ws).1[1].unwrap().distance(DVec2::new(2.0, 1.0) - points[1]) < 0.05);
    }

    #[test]
    fn a_click_on_a_dot_does_nothing() {
        let (mut ws, ctx) = a_spline();
        pick(&mut ws, None);
        let (before, picked) = (spline(&ws), ws.session.selection.clone());
        for d in ws.spline_handles() {
            let at = screen(&ws, d.end);
            tap(&ctx, &mut ws, at);
            assert_eq!((spline(&ws), &ws.session.selection), (before.clone(), &picked));
            frame(&ctx, &mut ws, vec![Event::PointerMoved(at)]);
            assert!(ws.hover.is_none());
        }
        // Beside them it goes to what is there.
        tap(&ctx, &mut ws, pos2(700.0, 860.0));
        assert!(ws.session.selection.is_empty());
    }

    #[test]
    fn the_corner_button_breaks_the_spline_at_its_point() {
        let (mut ws, ctx) = a_spline();
        pick(&mut ws, Some(0));
        assert!(ws.corner_button().is_none(), "nothing to break at an end");
        ws.session
            .execute(
                "set_entity",
                &json!({"sketch": ws.session.active_sketch.unwrap().0, "entity": 0, "value": {"type": "spline",
                    "points": [[-20, -15], [-5, 15], [12, 15], [25, -15]], "handles": [[3, 9], [9, 2], null, [2, -9]]}}),
            )
            .unwrap();
        pick(&mut ws, Some(1));
        let (at, pad) = (ws.corner_button().unwrap().0.center(), ws.lock_button().unwrap().0.center());
        assert_eq!(at - pad, vec2(19.0, 0.0), "side by side, the padlock first");
        frame(&ctx, &mut ws, vec![Event::PointerMoved(at)]);
        frame(&ctx, &mut ws, vec![button(at, true)]);
        frame(&ctx, &mut ws, vec![button(at, false)]);
        let es = &ws.session.active_sketch().unwrap().entities;
        let [SketchEntity::Spline { points: a, handles: ha, .. }, SketchEntity::Spline { points: b, handles: hb, .. }] = &es[..] else {
            panic!("{es:?}")
        };
        assert_eq!((a.len(), b.len()), (2, 3));
        assert_eq!((a[1], b[0]), (DVec2::new(-5.0, 15.0), DVec2::new(-5.0, 15.0)));
        // The other points keep their handles, the broken one has none.
        assert_eq!(ha[..], [Some(DVec2::new(3.0, 9.0)), None]);
        assert_eq!(hb[..], [None, None, Some(DVec2::new(2.0, -9.0))]);
        assert!(ws.session.selection.is_empty());
        let _ = ws.run("undo", json!({}));
        assert_eq!(spline(&ws).0.len(), 4, "one undo");
    }
}
