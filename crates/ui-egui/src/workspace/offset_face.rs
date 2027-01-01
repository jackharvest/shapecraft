//! Offset Face on the canvas: its Distance Type and where its value and type pills go.

use egui::{Pos2, Vec2};

use serde_json::{Map, Value, json};
use shapecraft_doc::{Body, HistoryStep, Pick};
use shapecraft_engine::{Session, history};
use shapecraft_kernel::{Kernel, SubShape};

use super::Workspace;
use super::step_picks::{self, Held, Slot};
use super::toolbar::ToolKind;
use super::tools::{OffsetFaceTool, OffsetKind, Tool};

/// How far the nearer pill's edge stays from the arrow when the pills sit past it, and the gap between the two.
const PAST_ARROW: f32 = 28.0;
const GAP: f32 = 5.0;
/// The room the arrow and the line's tip take off the line when the pills lie on it.
const LINE_ENDS: f32 = 40.0;

/// Where the value and the type pill go (their centers) and the way they read: the value first, on the line from the
/// arrow at `s0` to `end` when both fit, else past the arrow, `away` from the part.
pub(super) fn pills(s0: Pos2, away: Vec2, end: Option<Pos2>, value_half: f32, kind_half: f32) -> (Pos2, Pos2, Vec2) {
    let length = 2.0 * (value_half + kind_half) + GAP;
    let line = end.map(|e| e - s0).filter(|l| l.length() >= length + LINE_ENDS);
    let (along, middle) = match line {
        Some(l) => (l.normalized(), s0 + l * 0.5),
        None => (away, s0 + away * (PAST_ARROW + length / 2.0)),
    };
    let reads = Vec2::angled(super::viewport::paint::upright(along));
    let first = middle - reads * (length / 2.0);
    (first + reads * value_half, first + reads * (length - kind_half), reads)
}

/// Sets Offset Face's Distance Type, where its face offers it. The shape stays; the number changes with the type.
pub(super) fn set_kind(ws: &mut Workspace, kind: OffsetKind) {
    let live = ws.is_live();
    let Tool::OffsetFace(t) = &mut ws.tool else { return };
    if let Some((step, _)) = t.step {
        let mut now = t.clone();
        now.set_kind(kind);
        if now.kind() == t.kind() {
            return;
        }
        let params = now.step_params(now.distance);
        ws.numeric = None;
        let _ = ws.run("edit_step", json!({ "step": step, "params": params }));
        return;
    }
    t.set_kind(kind);
    if t.radius.is_some() {
        ws.offset_round = t.round;
    }
    t.picking_opposite = false;
    if let Some((_, from)) = t.dragging.take() {
        t.distance = from;
    }
    ws.numeric = None;
    ws.preview = None;
    if live {
        // The step keeps the type and the number it shows.
        ws.commit_tool();
    }
}

/// A click while Opposite Face is picked: the flat face under it becomes the running tool's opposite face and the moved
/// face stays where it is. A face that can't be says why, and the picking goes on.
pub(super) fn take_opposite(ws: &mut Workspace, hit: Option<Pick>) {
    let (Tool::OffsetFace(t), Some(hit)) = (&ws.tool, hit) else { return };
    let live = ws.is_live();
    let found = || {
        let Pick::Face { body, face } = hit else { return None };
        let (k, moved) = (ws.session.kernel.as_ref(), *t.faces.last()?);
        // The step is made on the model from before it, whose faces can have other numbers.
        let before = if live { ws.session.before_last_step()? } else { &ws.session.doc };
        let b = before.body(body).filter(|_| body == t.body)?;
        let face = if live { same_face(k, ws.session.doc.body(body)?, face, b)? } else { face };
        Some((face, shapecraft_engine::cmd::face_gap(k, b, moved, face).ok()?))
    };
    let Some((face, gap)) = found() else {
        ws.toast(NOT_OPPOSITE);
        return;
    };
    let Tool::OffsetFace(t) = &mut ws.tool else { return };
    (t.opposite, t.thickness, t.picking_opposite) = (Some(face), Some(gap), false);
    ws.numeric = None;
    ws.preview = None;
    if live {
        ws.commit_tool();
    }
}

/// The flat face of `before` in the plane of `now`'s flat face `face`; of several, the one nearest to it.
fn same_face(k: &dyn Kernel, now: &Body, face: u32, before: &Body) -> Option<u32> {
    let plane = k.face_plane(&now.shape, face).ok()??;
    let middle = |b: &Body, f| k.measure(&b.shape, SubShape::Face(f)).ok().map(|(_, at)| at);
    let at = middle(now, face)?;
    (0..k.face_count(&before.shape).ok()?)
        .filter(|&f| {
            k.face_plane(&before.shape, f)
                .ok()
                .flatten()
                .is_some_and(|p| p.normal.dot(plane.normal) > 1.0 - 1e-6 && (p.origin - plane.origin).dot(plane.normal).abs() < 1e-6)
        })
        .filter_map(|f| Some((f, middle(before, f)?.distance(at))))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(f, _)| f)
}

/// The x on the running card's `k`th Face chip: that face lets go (all of them past the last chip), and with none left
/// the tool waits for faces. A step already made stays.
pub(super) fn let_go(ws: &mut Workspace, k: usize) {
    if k < ws.session.selection.len() {
        ws.session.selection.remove(k);
    } else {
        ws.session.selection.clear();
    }
    ws.live_step = None;
    ws.numeric = None;
    ws.preview = None;
    ws.tool = Tool::Idle;
    ws.start_tool(ToolKind::OffsetFace);
}

/// The faces an Offset Face step moves, on every body.
fn step_faces(h: &HistoryStep) -> Vec<Pick> {
    let slot = &step_picks::slots("offset_face")[0];
    let more = h.entries.first().and_then(|e| e.params.get("more")).and_then(Value::as_array);
    step_picks::picks(h, slot).into_iter().chain(more.into_iter().flatten().flat_map(step_picks::entry)).collect()
}

/// The number an Offset Face or Offset Plane step has for its distance, whatever it measures.
pub(super) fn step_distance(ws: &Workspace, h: &HistoryStep) -> Option<f64> {
    let field = history::feature(&h.kind)?.fields.first()?;
    Some(history::value(h, field, &ws.session.doc.variables))
}

/// The Distance Type of an Offset Face step.
pub(super) fn step_kind(h: &HistoryStep) -> Option<OffsetKind> {
    let params = &h.entries.first().filter(|_| h.kind == "offset_face")?.params;
    params.get("distance_type").and_then(Value::as_str).map_or(Some(OffsetKind::Offset), OffsetKind::from_param)
}

/// Whether an Offset Face step measures its total from an opposite face.
pub(super) fn is_total(h: &HistoryStep) -> bool {
    step_kind(h) == Some(OffsetKind::Total)
}

/// Why a face can't be the opposite one.
pub(super) const NOT_OPPOSITE: &str = "Pick a flat face behind the moved one and parallel to it";

/// How far `opposite` lies behind the face a total step moves, in `s`, the model from before the step. None when it
/// can't be its opposite face.
pub(super) fn gap_to(s: &Session, h: &HistoryStep, opposite: Pick) -> Option<f64> {
    let (Pick::Face { body, face }, Pick::Face { body: far, face: opposite }) = (*step_faces(h).first()?, opposite) else { return None };
    let b = s.doc.body(body).filter(|_| far == body)?;
    shapecraft_engine::cmd::face_gap(s.kernel.as_ref(), b, face, opposite).ok()
}

/// What else changes in an Offset Face step given as a total, a radius or a diameter whose `slot` is now `picks`, so
/// that its offset stays: the number, a total's opposite face, or the type where the new face doesn't offer it. The
/// session holds the model from before the step. Empty when the picks are the step's own.
pub(super) fn repicked(ws: &Workspace, step: usize, slot: &Slot, picks: &[Pick]) -> Map<String, Value> {
    let changes = || {
        let s = &ws.session;
        let h = s.doc.history.iter().chain(&s.doc.future).nth(step)?;
        let kind = step_kind(h).filter(|k| *k != OffsetKind::Offset)?;
        if step_picks::picks(h, slot) == picks {
            return None;
        }
        let on = |picks: Vec<Pick>| {
            let mut base = s.fork();
            base.selection = picks;
            let mut t = OffsetFaceTool::from_selection(&base, None)?;
            t.set_kind(kind);
            Some(t)
        };
        let offset = if kind == OffsetKind::Total {
            let was = step_picks::entry(h.entries.first()?.params.get("opposite")?).first().copied()?;
            step_distance(ws, h)? - gap_to(s, h, was)?
        } else {
            on(step_faces(h))?.offset_for(kind, step_distance(ws, h)?)
        };
        if slot.held == Held::Opposite {
            return Some(json!({ "distance": offset + gap_to(s, h, *picks.first()?)? }));
        }
        Some(on(picks.to_vec())?.step_params(offset))
    };
    match changes() {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// How far the opened step moves the face its tool `t` stands on.
pub(super) fn step_offset(ws: &Workspace, t: &OffsetFaceTool) -> Option<f64> {
    let (step, _) = t.step?;
    Some(t.offset_for(t.kind(), step_distance(ws, ws.session.all_steps().get(step)?)?))
}

/// The tool for an Offset Face step opened from History: its arrow on the face as the model was before the step, its
/// distance, Distance Type and opposite face. None when its faces can't be measured in its type (several given a radius).
pub(super) fn step_tool(ws: &mut Workspace, i: usize) -> Option<OffsetFaceTool> {
    let doc = ws.session.model_before_rebuilt(i)?;
    let all = ws.session.all_steps();
    let h = all.get(i)?;
    let params = &h.entries.first()?.params;
    let kind = step_kind(h)?;
    let mut base = ws.session.fork();
    base.doc = doc;
    base.selection = step_faces(h);
    let mut t = OffsetFaceTool::from_selection(&base, None)?;
    // The step is an offset of its faces, also of a fillet's.
    t.fillet = None;
    t.set_kind(kind);
    if kind == OffsetKind::Total {
        let opposite = params.get("opposite").and_then(|o| step_picks::entry(o).first().copied());
        let Some(Pick::Face { face, .. }) = opposite else { return None };
        let body = base.doc.body(t.body)?;
        t.thickness = Some(shapecraft_engine::cmd::face_gap(base.kernel.as_ref(), body, *t.faces.last()?, face).ok()?);
        t.opposite = Some(face);
    }
    t.kinds = (t.thickness.is_some() || t.radius.is_some()) && t.faces.len() == 1 && t.more.is_empty();
    if t.kind() != kind {
        return None;
    }
    t.distance = t.offset_for(kind, step_distance(ws, h)?);
    t.step = Some(opened_at(ws, i));
    Some(t)
}

/// Step `i` and the undo depth when it was opened, which Cancel goes back to, also when its tool is put up again.
pub(super) fn opened_at(ws: &Workspace, i: usize) -> (usize, usize) {
    let opened = ws.history.open_depth.filter(|(step, _)| *step == i).map(|(_, depth)| depth);
    (i, opened.unwrap_or_else(|| ws.session.undo_depth()))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::super::toolbar::UiAction;
    use super::super::tools::OffsetKind;
    use super::*;
    use egui::{pos2, vec2};
    use std::sync::Arc;

    /// A 20 mm box and its face looking along `dir`.
    fn block(dir: glam::DVec3) -> (Workspace, Pick) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Offset Face");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 20, "result": "new"})).unwrap();
        s.selection.clear();
        let ws = Workspace::new(s, crate::settings::Settings::default());
        let face = face(&ws, dir);
        (ws, face)
    }

    fn face(ws: &Workspace, dir: glam::DVec3) -> Pick {
        let b = &ws.session.doc.bodies[0];
        let k = &ws.session.kernel;
        let face = (0..k.face_count(&b.shape).unwrap())
            .find(|&f| k.face_plane(&b.shape, f).unwrap().is_some_and(|p| p.normal.dot(dir) > 0.99))
            .unwrap();
        Pick::Face { body: b.id, face }
    }

    fn start(ws: &mut Workspace, pick: Pick) {
        ws.session.selection = vec![pick];
        ws.start_tool(ToolKind::OffsetFace);
    }

    fn tool(ws: &Workspace) -> OffsetFaceTool {
        let Tool::OffsetFace(t) = &ws.tool else { panic!("no offset tool: {:?}", ws.tool) };
        t.clone()
    }

    fn kind(ws: &Workspace) -> OffsetKind {
        tool(ws).kind()
    }

    fn top(ws: &Workspace) -> f64 {
        shapecraft_engine::cmd::body_box(&ws.session, &ws.session.doc.bodies[0]).unwrap().max.z
    }

    #[test]
    fn the_value_comes_first_as_the_text_reads() {
        for away in [vec2(1.0, 0.0), vec2(-1.0, 0.0), vec2(0.0, -1.0), vec2(0.0, 1.0)] {
            for reach in [Some(300.0), Some(60.0), None] {
                let s0 = pos2(500.0, 500.0);
                let (value, kind, dir) = pills(s0, away, reach.map(|r| s0 - away * r), 20.0, 25.0);
                // Text reads to the right, or upwards when it stands.
                let reads = if away.y == 0.0 { vec2(1.0, 0.0) } else { vec2(0.0, -1.0) };
                assert!((kind - value).dot(reads) >= 50.0 - 1e-3, "{away:?} {reach:?}");
                assert!(dir.dot(away).abs() > 0.999);
                let on_the_line = (value - s0).dot(away) < 0.0 && (kind - s0).dot(away) < 0.0;
                assert_eq!(on_the_line, reach == Some(300.0), "{away:?} {reach:?}");
            }
        }
    }

    #[test]
    fn a_new_offset_face_starts_on_total() {
        let (mut ws, pick) = block(glam::DVec3::Z);
        start(&mut ws, pick);
        assert_eq!(kind(&ws), OffsetKind::Total);
        set_kind(&mut ws, OffsetKind::Offset);
        assert_eq!(kind(&ws), OffsetKind::Offset);
        ws.ui_action(UiAction::ToolCancel);
        start(&mut ws, pick);
        assert_eq!(kind(&ws), OffsetKind::Total);
    }

    #[test]
    fn a_pulled_total_makes_a_total_step() {
        let (mut ws, pick) = block(glam::DVec3::Z);
        let Pick::Face { face: bottom, .. } = face(&ws, glam::DVec3::NEG_Z) else { panic!() };
        start(&mut ws, pick);
        let (steps, depth) = (ws.session.all_steps().len(), ws.session.undo_depth());
        ws.tool = Tool::OffsetFace(OffsetFaceTool { distance: 5.0, ..tool(&ws) });
        ws.commit_tool();
        let step = |ws: &Workspace| ws.session.all_steps().last().unwrap().entries[0].params.clone();
        let p = step(&ws);
        assert_eq!((p["distance_type"].as_str(), p["distance"].as_f64()), (Some("total"), Some(25.0)));
        assert_eq!(p["opposite"]["face"].as_u64(), Some(u64::from(bottom)));
        set_kind(&mut ws, OffsetKind::Offset);
        let p = step(&ws);
        assert_eq!((p.get("distance_type"), p["distance"].as_f64(), p.get("opposite")), (None, Some(5.0), None));
        assert!((top(&ws) - 25.0).abs() < 1e-5);
        assert_eq!((ws.session.all_steps().len(), ws.session.undo_depth()), (steps + 1, depth + 1), "one step, one undo");
    }

    #[test]
    fn a_total_is_only_offered_opposite_a_parallel_face() {
        let (mut ws, pick) = block(glam::DVec3::Z);
        start(&mut ws, pick);
        let t = tool(&ws);
        assert_eq!((t.thickness.map(|d| (d * 1e6).round() / 1e6), t.kinds), (Some(20.0), true));
        ws.session.selection = vec![pick, face(&ws, glam::DVec3::X)];
        ws.start_tool(ToolKind::OffsetFace);
        assert_eq!(kind(&ws), OffsetKind::Offset, "two faces");
    }
}
