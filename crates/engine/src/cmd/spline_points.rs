//! Adding a point to a spline that's drawn already, and deleting one.

use std::collections::{BTreeMap, BTreeSet};

use glam::DVec2;
use serde_json::{Value, json};
use shapecraft_doc::sketch_curve::{one_more_pole, spline_spot};
use shapecraft_doc::{ItemId, Pick, Sketch, SketchEntity};

use super::sketch::target_sketch;
use crate::{EngineError, Params, Result, Session};

/// A pattern's copies are remade from the curve they copy, so their own points can't change.
fn refuse_copy(sketch: &Sketch, entity: u32) -> Result<()> {
    if sketch.patterns.iter().any(|p| p.copies.iter().flatten().any(|c| *c == entity)) {
        return Err(EngineError::NotAvailable("This curve is a pattern's copy. Change the one it was copied from.".into()));
    }
    Ok(())
}

fn full(n: usize) -> Result<()> {
    if n < SketchEntity::MAX_POINTS { Ok(()) } else { Err(EngineError::NotAvailable("This spline has as many points as it can.".into())) }
}

/// Gives a spline one more point, as observed in the reference. A fit-point one gets it on the curve where it's nearest
/// to `at`, picked. A control-point one keeps its shape, gets one more control point, and nothing is picked. With `end`
/// it goes on from there instead ([`Sketch::spline_goes_on`]).
pub(super) fn add(s: &mut Session, p: &Params) -> Result<Value> {
    let id = target_sketch(s, p)?;
    let (index, at) = (p.f64("entity")?, p.vec2("at")?);
    let sketch = s.doc.sketch_mut(id).ok_or_else(|| EngineError::BadParams(format!("no sketch {}", id.0)))?;
    let entity = (index >= 0.0 && index < sketch.entities.len() as f64)
        .then_some(index as u32)
        .ok_or_else(|| EngineError::BadParams("no such curve".into()))?;
    refuse_copy(sketch, entity)?;
    if p.has("end") {
        let first = match p.str("end")? {
            "first" => true,
            "last" => false,
            _ => return Err(EngineError::BadParams("'end' must be \"first\" or \"last\"".into())),
        };
        sketch.spline_goes_on(entity, at, first, p.bool_or("anchor", true)).map_err(|why| EngineError::NotAvailable(why.into()))?;
        s.selection.clear();
        return Ok(json!({ "sketch": id.0, "entity": entity }));
    }
    match sketch.entities.get(entity as usize).cloned() {
        Some(SketchEntity::Spline { mut points, handles, closed }) => {
            full(points.len() + handles.iter().flatten().count())?;
            let (place, spot) = spline_spot(&points, &handles, closed, at)
                .ok_or_else(|| EngineError::NotAvailable("The spline already has a point there.".into()))?;
            points.insert(place, spot);
            let new = place as u32;
            sketch.set_spline_points(entity, points, |i| Some(if i < new { i } else { i + 1 }));
            s.selection = vec![Pick::SketchPoint { sketch: id, entity, index: new }];
            Ok(json!({ "sketch": id.0, "entity": entity, "index": new, "at": [spot.x, spot.y] }))
        }
        Some(SketchEntity::ControlSpline { poles }) => {
            full(poles.len())?;
            let last = poles.len().saturating_sub(1) as u32;
            let more = one_more_pole(&poles).ok_or_else(|| EngineError::NotAvailable("This spline can't take another point.".into()))?;
            // The ends stay; every control point between them is a new one, so what was tied to those lets go.
            sketch.set_spline_points(entity, more, |i| match i {
                0 => Some(0),
                i if i == last => Some(last + 1),
                _ => None,
            });
            s.selection.clear();
            Ok(json!({ "sketch": id.0, "entity": entity }))
        }
        _ => Err(EngineError::NotAvailable("Points can be added to splines only.".into())),
    }
}

/// The points left without those in `gone`, and where each of the old ones went; `None` when too few are left to make a
/// curve. A closed spline stays closed as long as three are left.
fn without(points: &[DVec2], gone: &BTreeSet<u32>) -> Option<(Vec<DVec2>, Vec<Option<u32>>)> {
    let last = points.len().checked_sub(1)?;
    let closed = last > 1 && points.first()?.distance(*points.last()?) < 1e-9;
    let picked = |i: usize| gone.contains(&(i as u32));
    // (A closed one's ends are the same point.)
    let goes = |i: usize| picked(i) || closed && (i == 0 && picked(last) || i == last && picked(0));
    let (mut left, mut to) = (Vec::new(), Vec::new());
    for (i, p) in points.iter().enumerate() {
        to.push((!goes(i)).then_some(left.len() as u32));
        if !goes(i) {
            left.push(*p);
        }
    }
    if closed && goes(0) {
        left.push(*left.first()?);
    }
    if closed && left.len() == 3 {
        left.pop();
        to.iter_mut().for_each(|t| *t = t.filter(|i| *i < 2));
    }
    (left.len() >= 2 && left.windows(2).all(|w| w[0].distance(w[1]) >= 1e-9)).then_some((left, to))
}

/// Deletes the picked points of splines, when points are all that is picked: how many went, or `None` when no spline
/// has any of them. A spline left with one point goes too, as observed.
pub(super) fn delete_picked(s: &mut Session) -> Result<Option<usize>> {
    let mut picked: BTreeMap<ItemId, BTreeMap<u32, BTreeSet<u32>>> = BTreeMap::new();
    for pick in &s.selection {
        let Pick::SketchPoint { sketch, entity, index } = *pick else { return Ok(None) };
        let curve = s.doc.sketch(sketch).and_then(|k| k.entities.get(entity as usize));
        if matches!(curve, Some(SketchEntity::Spline { .. } | SketchEntity::ControlSpline { .. })) {
            picked.entry(sketch).or_default().entry(entity).or_default().insert(index);
        }
    }
    let mut n = 0;
    for (id, curves) in picked {
        let Some(sketch) = s.doc.sketch_mut(id) else { continue };
        let mut ended: BTreeSet<u32> = BTreeSet::new();
        for (entity, gone) in curves {
            refuse_copy(sketch, entity)?;
            let Some(SketchEntity::Spline { points, .. } | SketchEntity::ControlSpline { poles: points }) =
                sketch.entities.get(entity as usize)
            else {
                continue;
            };
            n += gone.len();
            match without(points, &gone) {
                Some((left, to)) => sketch.set_spline_points(entity, left, |i| to.get(i as usize).copied().flatten()),
                None => {
                    ended.insert(entity);
                }
            }
        }
        if ended.is_empty() {
            continue;
        }
        let now = |e: u32| (!ended.contains(&e)).then(|| e - ended.range(..e).count() as u32);
        sketch.constraints = sketch.constraints.iter().filter_map(|c| c.remapped(&now)).collect();
        sketch.construction = sketch.construction.iter().filter_map(|e| now(*e)).collect();
        for e in ended.iter().rev() {
            sketch.entities.remove(*e as usize);
        }
        s.renumbered = Some(id);
    }
    Ok((n > 0).then_some(n))
}
