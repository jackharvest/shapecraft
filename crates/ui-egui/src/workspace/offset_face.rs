//! Offset Face on the canvas: its Distance Type and where its value and type pills go.

use std::collections::{BTreeMap, HashSet};

use egui::{Pos2, Vec2};

use serde_json::{Map, Value, json};
use shapecraft_doc::{Body, HistoryStep, ItemId, Pick};
use shapecraft_engine::{Session, history};
use shapecraft_kernel::{Kernel, SubShape};

use super::Workspace;
use super::step_card;
use super::step_picks::{self, Held, Slot};
use super::toolbar::ToolKind;
use super::tools::{OffsetFaceTool, OffsetField, OffsetKind, Tool, more_json};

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
pub(super) fn step_faces(h: &HistoryStep) -> Vec<Pick> {
    let slot = &step_picks::slots("offset_face")[0];
    let more = h.entries.first().and_then(|e| e.params.get("more")).and_then(Value::as_array);
    step_picks::picks(h, slot).into_iter().chain(more.into_iter().flatten().flat_map(step_picks::entry)).collect()
}

/// The faces among `picks`, by body.
pub(super) fn by_body(picks: Vec<Pick>) -> BTreeMap<ItemId, HashSet<u32>> {
    let mut all: BTreeMap<ItemId, HashSet<u32>> = BTreeMap::new();
    for p in picks {
        if let Pick::Face { body, face } = p {
            all.entry(body).or_default().insert(face);
        }
    }
    all
}

/// The faces moved in what shows while a field of an opened step is edited: the tool's, but the step's own until the
/// step has changed to the ones just picked.
pub(super) fn shown_faces(ws: &Workspace, t: &OffsetFaceTool) -> Vec<Pick> {
    let step = t.step.filter(|_| ws.working.is_some()).and_then(|(i, _)| ws.session.doc.history.get(i));
    step.map_or_else(|| t.picks(), step_faces)
}

/// The tool of an opened step whose faces are edited is put up again when the model changed since, so that the view never
/// draws the model from before that.
pub(super) fn follow_model(ws: &mut Workspace) {
    if matches!(&ws.tool, Tool::OffsetFace(t) if t.editing.is_some()) {
        step_card::step_tool(ws);
    }
}

/// Which of the `moved` faces are drawn teal where they were before the offset: all, or the opposite one instead while
/// that is edited. None while the arrow is held.
pub(super) fn lit(t: &OffsetFaceTool, moved: Vec<Pick>) -> Vec<Pick> {
    if t.dragging.is_some() {
        Vec::new()
    } else if t.editing == Some(OffsetField::Opposite) {
        t.opposite.map(|face| Pick::Face { body: t.body, face }).into_iter().collect()
    } else {
        moved
    }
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
        let offset = if kind == OffsetKind::Total {
            let was = step_picks::entry(h.entries.first()?.params.get("opposite")?).first().copied()?;
            step_distance(ws, h)? - gap_to(s, h, was)?
        } else {
            tool_on(s, step_faces(h), kind)?.offset_for(kind, step_distance(ws, h)?)
        };
        if slot.held == Held::Opposite {
            return Some(json!({ "distance": offset + gap_to(s, h, *picks.first()?)? }));
        }
        Some(tool_on(s, picks.to_vec(), kind)?.step_params(offset))
    };
    match changes() {
        Some(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// The tool an Offset Face step of this type has on `picks`, in the model of `s`: an Offset where they don't offer it.
fn tool_on(s: &Session, picks: Vec<Pick>, kind: OffsetKind) -> Option<OffsetFaceTool> {
    let mut base = s.fork();
    base.selection = picks;
    let mut t = OffsetFaceTool::from_selection(&base, None)?;
    // The step is an offset of its faces, also of a fillet's.
    t.fillet = None;
    t.set_kind(kind);
    if t.kind() != kind {
        t.set_kind(OffsetKind::Offset);
    }
    Some(t)
}

/// Whether these are the same faces, in any order.
fn same_faces(a: &[Pick], b: &[Pick]) -> bool {
    a.len() == b.len() && a.iter().all(|p| b.contains(p))
}

/// Whether the opened step's tool `t` stands on the faces the step moves.
pub(super) fn has_step_faces(ws: &Workspace, t: &OffsetFaceTool) -> bool {
    let doc = &ws.session.doc;
    t.step.and_then(|(i, _)| doc.history.iter().chain(&doc.future).nth(i)).is_some_and(|h| same_faces(&t.picks(), &step_faces(h)))
}

/// Edit... on a field of an opened Offset Face step: canvas clicks pick for it, the tool staying up; on the one being
/// edited (its Done), that ends.
pub(super) fn edit(ws: &mut Workspace, field: OffsetField) {
    let Tool::OffsetFace(OffsetFaceTool { step: Some(_), editing: was, .. }) = ws.tool else { return };
    if was.is_some() {
        edit_end(ws);
    }
    if was != Some(field) {
        start_editing(ws, field);
    }
}

fn start_editing(ws: &mut Workspace, field: OffsetField) {
    let Tool::OffsetFace(t) = &mut ws.tool else { return };
    t.editing = Some(field);
    ws.session.selection.clear();
    ws.history.focused = false;
    paint_models(ws);
}

/// While a field of an opened step is edited, the models from before and right after the step show: what is painted now
/// is on them too.
pub(super) fn paint_models(ws: &mut Workspace) {
    let Tool::OffsetFace(OffsetFaceTool { step: Some((i, _)), editing: Some(_), .. }) = ws.tool else { return };
    let Some(moved) = ws.session.all_steps().get(i).map(step_faces) else { return };
    let (Some(before), Some((_, after))) = (&mut ws.card.tool_before, &mut ws.card.tool_after) else { return };
    ws.session.carry_paint(after, &ws.session.doc, &[]);
    // (By way of the model after the step: from there only the faces the step moved are elsewhere.)
    ws.session.carry_paint(&mut before.doc, after, &moved);
}

/// The editing of an opened Offset Face step's field ends, the step staying open. With no face picked, the step's own
/// come back.
pub(super) fn edit_end(ws: &mut Workspace) {
    let Tool::OffsetFace(t) = &mut ws.tool else { return };
    t.editing = None;
    if t.faces.is_empty() {
        ws.tool = Tool::Idle;
        ws.card.step_tool_for = None;
        step_card::step_tool(ws);
    }
}

/// A click while a field of an opened Offset Face step is edited, on `hit` in the model from before the step: the step
/// changes at once. Anything but a face does nothing.
pub(super) fn edit_click(ws: &mut Workspace, hit: Option<Pick>) {
    let (Tool::OffsetFace(t), Some(face @ Pick::Face { .. })) = (&ws.tool, hit) else { return };
    match t.editing {
        Some(OffsetField::Faces) => {
            let mut picks = t.picks();
            if let Some(k) = picks.iter().position(|p| *p == face) {
                picks.remove(k);
            } else {
                // A face of a body with none picked starts over there.
                if !picks.iter().any(|p| p.body() == face.body()) {
                    picks.clear();
                }
                picks.push(face);
            }
            repick(ws, picks);
        }
        Some(OffsetField::Opposite) => repick_opposite(ws, face),
        None => {}
    }
}

/// The × on an opened Offset Face step's `k`th Face chip: the step goes on without that face (without any past the last
/// chip). The last one gone, its faces are picked again.
pub(super) fn drop_face(ws: &mut Workspace, k: usize) {
    let Tool::OffsetFace(t) = &ws.tool else { return };
    let mut picks = t.picks();
    if k < picks.len() {
        picks.remove(k);
    } else {
        picks.clear();
    }
    repick(ws, picks);
    if matches!(&ws.tool, Tool::OffsetFace(t) if t.faces.is_empty()) {
        start_editing(ws, OffsetField::Faces);
    }
}

/// Has the opened step move `picks` instead, as far as before; with none it stays as it is and the tool waits for one.
fn repick(ws: &mut Workspace, picks: Vec<Pick>) {
    // (The step still changing takes nothing else.)
    if ws.working.is_some() {
        return;
    }
    let (Tool::OffsetFace(t), Some(before)) = (&mut ws.tool, ws.card.tool_before.as_ref()) else { return };
    let Some((step, _)) = t.step else { return };
    ws.numeric = None;
    ws.preview = None;
    if picks.is_empty() {
        t.faces.clear();
        t.more.clear();
        return;
    }
    let was = t.kind();
    let Some(new) = tool_on(before, picks, was) else { return };
    *t = OffsetFaceTool { distance: t.distance, step: t.step, editing: t.editing, ..new };
    let mut params = json!({
        "body": t.body.0,
        "faces": t.faces,
        "more": if t.more.is_empty() { Value::Null } else { more_json(&t.more) },
    });
    // (A plain offset keeps its number as it was typed.)
    if was != OffsetKind::Offset || t.kind() != OffsetKind::Offset {
        params["opposite"] = Value::Null;
        if let (Value::Object(all), Value::Object(measured)) = (&mut params, t.step_params(t.distance)) {
            all.extend(measured);
        }
    }
    if matches!(&ws.tool, Tool::OffsetFace(t) if has_step_faces(ws, t)) {
        // The step's own again: the tool is put up from the step.
        ws.card.step_tool_for = None;
        return;
    }
    let _ = ws.run("edit_step", json!({ "step": step, "params": params }));
}

/// Has the opened step measure its total from `opposite`; the moved face stays where it is.
fn repick_opposite(ws: &mut Workspace, opposite: Pick) {
    // (The step still changing takes nothing else.)
    if ws.working.is_some() {
        return;
    }
    let (Tool::OffsetFace(t), Some(before)) = (&ws.tool, ws.card.tool_before.as_ref()) else { return };
    let Some((step, _)) = t.step else { return };
    let all = ws.session.all_steps();
    let Some(gap) = all.get(step).and_then(|h| gap_to(before, h, opposite)) else {
        ws.toast(NOT_OPPOSITE);
        return;
    };
    let Pick::Face { face, .. } = opposite else { return };
    if t.opposite == Some(face) {
        return;
    }
    let params = json!({ "opposite": step_picks::pick_json(&opposite), "distance": t.distance + gap });
    ws.numeric = None;
    ws.preview = None;
    let _ = ws.run("edit_step", json!({ "step": step, "params": params }));
}

/// How far the opened step moves the face its tool `t` stands on.
pub(super) fn step_offset(ws: &Workspace, t: &OffsetFaceTool) -> Option<f64> {
    let (step, _) = t.step?;
    Some(t.offset_for(t.kind(), step_distance(ws, ws.session.all_steps().get(step)?)?))
}

/// The tool for an Offset Face step opened from History: its arrow on the face as the model was before the step, its
/// distance, Distance Type and opposite face. None when its faces can't be measured in its type (several given a radius).
pub(super) fn step_tool(ws: &mut Workspace, i: usize) -> Option<OffsetFaceTool> {
    // (The model after it is made from the one before it, so that comes along.)
    let after = ws.model_after_ready(i);
    if ws.waiting_step().is_some() {
        return None;
    }
    let doc = ws.model_before_ready(i)?;
    let all = ws.session.all_steps();
    let h = all.get(i)?;
    let params = &h.entries.first()?.params;
    let kind = step_kind(h)?;
    let mut base = ws.session.fork();
    base.doc = doc;
    step_card::shown_as_now(&mut base.doc, &ws.session.doc);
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
    let mut after = after.unwrap_or_else(|| ws.session.doc.clone());
    step_card::shown_as_now(&mut after, &ws.session.doc);
    ws.card.tool_before = Some(base);
    ws.card.tool_after = Some((ws.session.content_revision, after));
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
    use crate::workspace::viewport::scene::ALIGN_TINT;
    use egui::{pos2, vec2};
    use glam::DVec3;
    use shapecraft_render::Overlay;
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

    /// The model these `primitive` commands make, and its first face that isn't flat, or else its top.
    fn primitives(all: &[Value]) -> (Workspace, Pick) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Offset Face");
        for p in all {
            s.execute("primitive", p).unwrap();
        }
        s.selection.clear();
        let ws = Workspace::new(s, crate::settings::Settings::default());
        let pick = round(&ws).unwrap_or_else(|| face(&ws, DVec3::Z));
        (ws, pick)
    }

    /// The first body's first face that isn't flat.
    fn round(ws: &Workspace) -> Option<Pick> {
        let b = &ws.session.doc.bodies[0];
        let k = &ws.session.kernel;
        let face = (0..k.face_count(&b.shape).unwrap()).find(|&f| k.face_plane(&b.shape, f).unwrap().is_none())?;
        Some(Pick::Face { body: b.id, face })
    }

    /// The running tool's arrow held at `d`, its result shown.
    fn hold(ws: &mut Workspace, d: f64) {
        ws.tool = Tool::OffsetFace(OffsetFaceTool { distance: d, dragging: Some((pos2(0.0, 0.0), 0.0)), ..tool(ws) });
        // (Later than the last preview: they're made a little apart.)
        ws.now += 1.0;
        ws.update_preview();
        assert!(ws.has_live_preview(), "no preview at {d}");
    }

    fn let_go_of_arrow(ws: &mut Workspace) {
        ws.commit_tool();
        ws.update_preview();
    }

    /// The triangles drawn see-through teal.
    fn teal(ws: &Workspace) -> Vec<[DVec3; 3]> {
        let fill = |o| if let Overlay::Fill { tris, color: ALIGN_TINT } = o { Some(tris) } else { None };
        ws.overlays().into_iter().filter_map(fill).flatten().collect()
    }

    /// The highest point of the first body's stand-in from before the offset.
    fn stand_in_top(ws: &Workspace) -> Option<f32> {
        let shown = ws.shown_doc();
        let b = shown.body(Workspace::before_id(ws.session.doc.bodies[0].id))?;
        b.mesh.bounds().map(|(_, hi)| hi[2])
    }

    /// Every body shows with its stand-in from before; the larger of the two is see-through, the other plain.
    fn assert_see_through(ws: &Workspace, bodies: usize) {
        let all: Vec<_> = ws.session.doc.bodies.iter().map(|b| b.id).collect();
        let shown = ws.shown_doc();
        assert_eq!(shown.bodies.len(), 2 * bodies);
        assert!(all.iter().all(|b| shown.body(Workspace::before_id(*b)).is_some()), "the bodies before");
        let tints = ws.split_tints();
        assert_eq!(tints.len(), bodies, "{tints:?}");
        let outer = |b| if tool(ws).distance < 0.0 { Workspace::before_id(b) } else { b };
        assert!(all.iter().all(|b| tints.iter().any(|(id, c)| *id == outer(*b) && c.3 == 150)), "{tints:?}");
        assert!(ws.scene_selection().is_empty());
    }

    /// Pulls `pick` to `d`, lets go, pulls again and presses Done, looking at each moment. `old` tells the points of
    /// the face where it was.
    fn assert_looks_until_done(ws: &mut Workspace, pick: Pick, kind: Option<OffsetKind>, d: f64, old: impl Fn(&DVec3) -> bool) {
        start(ws, pick);
        if let Some(kind) = kind {
            set_kind(ws, kind);
            assert_eq!(tool(ws).kind(), kind);
        }
        let old_face_teal = |ws: &Workspace| {
            let teal = teal(ws);
            !teal.is_empty() && teal.iter().flatten().all(&old)
        };
        hold(ws, d);
        assert_see_through(ws, 1);
        assert!(teal(ws).is_empty(), "nothing teal while held");
        let_go_of_arrow(ws);
        assert_see_through(ws, 1);
        assert!(old_face_teal(ws), "the old face");
        hold(ws, d * 1.2);
        assert_see_through(ws, 1);
        assert!(teal(ws).is_empty(), "held again");
        let_go_of_arrow(ws);
        assert_see_through(ws, 1);
        assert!(old_face_teal(ws), "still where it was before the first pull");
        ws.press_done();
        ws.update_preview();
        assert_eq!(stand_in_top(ws), None);
        assert!(teal(ws).is_empty() && ws.split_tints().is_empty());
    }

    #[test]
    fn a_new_offset_shows_the_body_before_inside_its_result_until_done() {
        for d in [5.0, -5.0] {
            let (mut ws, pick) = block(DVec3::Z);
            assert_looks_until_done(&mut ws, pick, None, d, |p| (p.z - 20.0).abs() < 1e-4);
            assert!((top(&ws) - (20.0 + d * 1.2)).abs() < 1e-5);
        }
    }

    #[test]
    fn a_round_face_offset_looks_as_a_flat_one() {
        let rod = [json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 10, "height": 20})];
        let hole = [
            json!({"kind": "box", "at": [0, 0, 0], "length": 30, "width": 30, "height": 20}),
            json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 10, "height": 20, "result": "subtract"}),
        ];
        for model in [&rod[..], &hole[..]] {
            for kind in [OffsetKind::Offset, OffsetKind::Radius, OffsetKind::Diameter] {
                for d in [1.0, -1.0] {
                    let (mut ws, pick) = primitives(model);
                    assert_looks_until_done(&mut ws, pick, Some(kind), d, |p| (p.truncate().length() - 5.0).abs() < 1e-4);
                }
            }
        }
    }

    #[test]
    fn every_body_of_an_offset_is_see_through() {
        let cube = |x: i32| json!({"kind": "box", "at": [x, 0, 0], "length": 10, "width": 10, "height": 10});
        let (mut ws, first) = primitives(&[cube(0), cube(40)]);
        let Pick::Face { face, .. } = first else { panic!() };
        let second = Pick::Face { body: ws.session.doc.bodies[1].id, face };
        ws.session.selection = vec![first, second];
        ws.start_tool(ToolKind::OffsetFace);
        assert_eq!(tool(&ws).picks(), [first, second]);
        hold(&mut ws, 3.0);
        assert_see_through(&ws, 2);
        assert!(teal(&ws).is_empty());
        let_go_of_arrow(&mut ws);
        assert_see_through(&ws, 2);
        let teal = teal(&ws);
        let points = || teal.iter().flatten();
        assert!(points().any(|p| p.x < 20.0) && points().any(|p| p.x > 20.0), "on both");
        assert!(points().all(|p| (p.z - 10.0).abs() < 1e-4));
    }

    #[test]
    fn a_second_offset_starts_from_the_first_ones_result() {
        let (mut ws, pick) = block(DVec3::Z);
        ws.view_rect = egui::Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0));
        start(&mut ws, pick);
        hold(&mut ws, 5.0);
        let_go_of_arrow(&mut ws);
        assert_eq!(stand_in_top(&ws), Some(20.0));
        ws.click_at(ws.to_screen(DVec3::new(20.0, 10.0, 8.0)).unwrap(), false);
        let side = face(&ws, DVec3::X);
        assert_eq!(tool(&ws).picks(), [side]);
        hold(&mut ws, 3.0);
        assert_see_through(&ws, 1);
        assert!((stand_in_top(&ws).unwrap() - 25.0).abs() < 1e-4);
        let_go_of_arrow(&mut ws);
        assert_see_through(&ws, 1);
        assert!((stand_in_top(&ws).unwrap() - 25.0).abs() < 1e-4);
        let teal = teal(&ws);
        assert!(!teal.is_empty() && teal.iter().flatten().all(|p| (p.x - 20.0).abs() < 1e-4));
    }

    #[test]
    fn a_fillets_face_keeps_its_look() {
        let (mut ws, _) = block(DVec3::Z);
        let body = ws.session.doc.bodies[0].id;
        ws.session.execute("fillet", &json!({"body": body.0, "edges": [0], "radius": 2})).unwrap();
        let pick = round(&ws).unwrap();
        start(&mut ws, pick);
        assert!(tool(&ws).fillet.is_some());
        let plain = |ws: &Workspace| {
            assert!(ws.growing().is_none());
            assert_eq!(stand_in_top(ws), None);
            assert!(ws.split_tints().is_empty() && teal(ws).is_empty());
        };
        hold(&mut ws, 0.5);
        assert!(ws.has_live_preview());
        plain(&ws);
        let_go_of_arrow(&mut ws);
        assert!(tool(&ws).fillet.is_some());
        plain(&ws);
    }

    #[test]
    fn a_new_offset_let_go_still_lights_what_is_under_the_pointer() {
        let (mut ws, pick) = block(DVec3::Z);
        start(&mut ws, pick);
        hold(&mut ws, 5.0);
        ws.hover = Some(face(&ws, DVec3::X));
        assert_eq!(ws.scene_hover(), None, "held");
        let_go_of_arrow(&mut ws);
        let side = face(&ws, DVec3::X);
        ws.hover = Some(side);
        assert_eq!(ws.scene_hover(), Some(side));
        // Held again, before its result is there.
        ws.tool = Tool::OffsetFace(OffsetFaceTool { dragging: Some((pos2(0.0, 0.0), 5.0)), ..tool(&ws) });
        assert!(!ws.has_live_preview());
        assert_eq!(ws.scene_hover(), None, "held again");
    }

    #[test]
    fn nothing_lights_up_behind_the_arrow() {
        let (mut ws, pick) = block(DVec3::Z);
        ws.view_rect = egui::Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0));
        start(&mut ws, pick);
        hold(&mut ws, 5.0);
        let_go_of_arrow(&mut ws);
        let (at, ..) = ws.arrow_handle().unwrap();
        ws.cursor = ws.to_screen(at);
        ws.update_hover();
        assert_eq!(ws.scene_hover(), None, "on the arrow");
        ws.cursor = ws.to_screen(DVec3::new(2.0, 2.0, 25.0));
        ws.update_hover();
        assert_eq!(ws.scene_hover(), Some(face(&ws, DVec3::Z)), "beside it");
    }
}
