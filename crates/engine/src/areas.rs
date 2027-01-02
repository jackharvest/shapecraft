//! Areas of sketches that history steps point at. A sketch's areas are numbered by size, so one drawn or resized later
//! can take the number a step names. Each step therefore also keeps what its areas were like when it ran, and a replay
//! points it at the same ones: the area that hasn't changed, else the one the same curves close, else the one that now
//! covers the place.

use std::collections::{BTreeSet, HashMap};

use glam::DVec2;
use serde_json::Value;
use shapecraft_doc::{AreaRef, Document, ItemId, LogEntry, Pick, Region, Sketch};

/// Sketches with more areas or curves than this (a page of letters) are followed without their curves, which take long
/// to tell.
const MOST_AREAS: usize = 300;
const MOST_CURVES: usize = 3000;

fn number(v: &Value) -> Option<u32> {
    let n = v.as_u64().or_else(|| v.as_f64().filter(|f| f.fract() == 0.0 && *f >= 0.0 && *f < 4e9).map(|f| f as u64))?;
    u32::try_from(n).ok()
}

/// Calls `f` with the sketch and the value of every `"region"` and `"regions"` in `v`. One with no `"sketch"` beside it
/// is in the open sketch.
fn walk(v: &mut Value, open: Option<ItemId>, f: &mut impl FnMut(ItemId, &mut Value)) {
    match v {
        Value::Object(m) => {
            if let Some(sketch) = m.get("sketch").and_then(Value::as_u64).map(ItemId).or(open) {
                for key in ["region", "regions"] {
                    if let Some(n) = m.get_mut(key) {
                        f(sketch, n);
                    }
                }
            }
            m.iter_mut().for_each(|(_, child)| walk(child, open, f));
        }
        Value::Array(list) => list.iter_mut().for_each(|c| walk(c, open, f)),
        _ => {}
    }
}

/// The areas a command names, in its parameters and the selection. None when there are too many to follow.
pub(crate) fn named(params: &Value, selection: &[Pick], open: Option<ItemId>) -> BTreeSet<(ItemId, u32)> {
    let mut out = BTreeSet::new();
    walk(&mut params.clone(), open, &mut |sketch, v| match v {
        Value::Array(list) => out.extend(list.iter().filter_map(number).map(|n| (sketch, n))),
        v => out.extend(number(v).map(|n| (sketch, n))),
    });
    out.extend(selection.iter().filter_map(|p| match *p {
        Pick::Region { sketch, region } => Some((sketch, region)),
        _ => None,
    }));
    if out.len() > 64 { BTreeSet::new() } else { out }
}

/// Among an area's curves: it reaches an edge of the face that the sketch is on. What lies around a shape on a face has the
/// same curves as the shape but for that.
const FACE_EDGE: u32 = u32::MAX;

fn curves(sk: &Sketch, region: u32) -> Vec<u32> {
    if sk.regions().len() > MOST_AREAS || sk.entities.len() > MOST_CURVES {
        return Vec::new();
    }
    let mut curves = sk.region_entities(region);
    curves.extend(sk.region_at_bounds(region).then_some(FACE_EDGE));
    curves
}

/// What an area looks like now.
fn look(doc: &Document, sketch: ItemId, index: u32) -> Option<AreaRef> {
    let sk = doc.sketch(sketch)?;
    let r = sk.region(index)?;
    let size = |t: &[DVec2; 3]| (t[1] - t[0]).perp_dot(t[2] - t[0]).abs();
    let widest = r.triangles.iter().max_by(|a, b| size(a).total_cmp(&size(b)))?;
    let inside = (widest[0] + widest[1] + widest[2]) / 3.0;
    Some(AreaRef { sketch, index, area: r.area, centroid: r.centroid.to_array(), inside: inside.to_array(), curves: curves(sk, index) })
}

/// The areas a command is about to use, as they are now.
pub(crate) fn collect(doc: &Document, params: &Value, selection: &[Pick], open: Option<ItemId>) -> Vec<AreaRef> {
    named(params, selection, open).into_iter().filter_map(|(sketch, n)| look(doc, sketch, n)).collect()
}

/// The number of the area that was `r`.
fn find(sk: &Sketch, r: &AreaRef) -> Option<u32> {
    let (centroid, inside) = (DVec2::from(r.centroid), DVec2::from(r.inside));
    let unchanged = |c: &&Region| {
        (c.area - r.area).abs() <= 1e-6 * (1.0 + r.area.abs()) && c.centroid.distance(centroid) <= 1e-6 * (1.0 + centroid.length())
    };
    if let Some(same) = sk.region(r.index).filter(unchanged).or_else(|| sk.regions().iter().find(unchanged)) {
        return Some(same.index);
    }
    // Moved or resized: closed by the same curves. (Two that cross can close more than one area between them.)
    if !r.curves.is_empty() {
        let alike: Vec<&Region> = sk.regions().iter().filter(|c| curves(sk, c.index) == r.curves).collect();
        let near = |c: &&&Region| c.centroid.distance(centroid);
        let covers = alike.iter().find(|c| c.contains(inside));
        if let Some(one) = covers.or_else(|| alike.iter().min_by(|a, b| near(a).total_cmp(&near(b)))) {
            return Some(one.index);
        }
    }
    // (With a line it needs gone, or a lost line back that now parts it, what covers the place is another area: the step is
    // marked instead.)
    let whole = sk.lost.is_empty() && r.index < crate::WITHOUT_LOST;
    sk.regions().iter().find(|c| whole && c.contains(inside)).map(|c| c.index)
}

/// Points a logged command at its areas in the model as it is now (a replay, just before the command runs again), and
/// remembers them as they are now. One that's gone keeps its number.
pub(crate) fn remap(doc: &Document, e: &mut LogEntry) {
    let mut moved: HashMap<(ItemId, u32), u32> = HashMap::new();
    for r in &mut e.areas {
        let Some(sk) = doc.sketch(r.sketch) else { continue };
        let Some(now) = find(sk, r).and_then(|n| look(doc, r.sketch, n)) else { continue };
        if now.index != r.index {
            moved.insert((r.sketch, r.index), now.index);
        }
        *r = now;
    }
    if moved.is_empty() {
        return;
    }
    let to = |sketch: ItemId, n: u32| moved.get(&(sketch, n)).copied().unwrap_or(n);
    walk(&mut e.params, e.active_sketch, &mut |sketch, v| match v {
        Value::Array(list) => {
            // (Two that have become one area count once.)
            let mut seen = BTreeSet::new();
            list.retain_mut(|v| {
                let Some(n) = number(v) else { return true };
                *v = Value::from(to(sketch, n));
                seen.insert(to(sketch, n))
            });
        }
        v => {
            if let Some(n) = number(v) {
                *v = Value::from(to(sketch, n));
            }
        }
    });
    for p in &mut e.selection {
        if let Pick::Region { sketch, region } = p {
            *region = to(*sketch, *region);
        }
    }
}

/// After an edit changed what a logged command names: areas it no longer names aren't followed any more, and new ones
/// are, as they are in `doc`, the model from before its step.
pub(crate) fn follow_edit(doc: &Document, e: &mut LogEntry) {
    let named = named(&e.params, &e.selection, e.active_sketch);
    e.areas.retain(|r| named.contains(&(r.sketch, r.index)));
    for (sketch, n) in named {
        if !e.areas.iter().any(|r| (r.sketch, r.index) == (sketch, n)) {
            e.areas.extend(look(doc, sketch, n));
        }
    }
}

/// Steps from before areas were followed (a project just opened): each one's areas as they are now, where no step from
/// there on has changed their sketch.
pub(crate) fn fill(doc: &mut Document) {
    let mut last: HashMap<ItemId, usize> = HashMap::new();
    for (k, step) in doc.history.iter().enumerate() {
        last.extend(step.sketch.map(|sketch| (sketch, k)));
    }
    let mut found = Vec::new();
    for (k, step) in doc.history.iter().enumerate() {
        for (i, e) in step.entries.iter().enumerate().filter(|(_, e)| e.areas.is_empty()) {
            let named = named(&e.params, &e.selection, e.active_sketch);
            let settled = named.into_iter().filter(|(sketch, _)| last.get(sketch).is_none_or(|l| *l < k));
            let areas: Vec<AreaRef> = settled.filter_map(|(sketch, n)| look(doc, sketch, n)).collect();
            if !areas.is_empty() {
                found.push((k, i, areas));
            }
        }
    }
    for (k, i, areas) in found {
        if let Some(e) = doc.history.get_mut(k).and_then(|h| h.entries.get_mut(i)) {
            e.areas = areas;
        }
    }
}
