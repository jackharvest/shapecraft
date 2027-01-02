//! What bodies are painted with, carried to the model as an earlier History step left it. Paint isn't a modeling step:
//! where an earlier model shows, it is there too, on the faces that are the same.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use glam::DVec3;
use shapecraft_doc::{Appearance, Body, Decal, Document, ItemId, Origin, Pick};

use crate::Session;
use crate::origins::Origins;

/// What a face is painted with.
type Paint = (Option<[f32; 3]>, Option<Appearance>);

/// The painted faces of the bodies that have any.
pub(crate) fn painted(doc: &Document) -> BTreeMap<ItemId, BTreeMap<u32, Paint>> {
    let mut out: BTreeMap<ItemId, BTreeMap<u32, Paint>> = BTreeMap::new();
    for b in doc.bodies.iter().filter(|b| !b.face_colors.is_empty() || !b.face_appearances.is_empty()) {
        let faces = out.entry(b.id).or_default();
        for (f, c) in &b.face_colors {
            faces.entry(*f).or_default().0 = Some(*c);
        }
        for (f, a) in &b.face_appearances {
            faces.entry(*f).or_default().1 = Some(a.clone());
        }
    }
    out
}

/// The traced faces by where they come from. Pieces of a face that was cut up come from the same.
fn by_origin(origins: &Origins) -> HashMap<*const Origin, Vec<(ItemId, u32, DVec3)>> {
    let mut out: HashMap<_, Vec<_>> = HashMap::new();
    for (body, face, origin, center) in origins.faces() {
        out.entry(Arc::as_ptr(origin)).or_default().push((body, face, center));
    }
    out
}

/// After a step: the faces of the bodies it changed are numbered afresh, so what was `painted` goes to the numbers its
/// faces have now. All the pieces of a face that the step cut up have its paint, and so do the faces of a body that became
/// part of another.
pub(crate) fn follow(doc: &mut Document, painted: &BTreeMap<ItemId, BTreeMap<u32, Paint>>, before: &Origins, after: &Origins) {
    if painted.is_empty() {
        return;
    }
    let was = by_origin(before);
    let mut now: BTreeMap<ItemId, Vec<(u32, Option<&Paint>)>> = BTreeMap::new();
    for (body, face, origin, center) in after.faces().filter(|(body, ..)| !before.stands(after, *body)) {
        let Some(from) = was.get(&Arc::as_ptr(origin)) else { continue };
        // (Pieces of one face can have been painted apart since: the nearest is meant.)
        let near = from.iter().min_by(|a, b| {
            (a.0 != body, a.2.distance(center)).partial_cmp(&(b.0 != body, b.2.distance(center))).unwrap_or(std::cmp::Ordering::Equal)
        });
        let paint = near.and_then(|(of, f, _)| painted.get(of)?.get(f));
        now.entry(body).or_default().push((face, paint));
    }
    for b in &mut doc.bodies {
        if before.stands(after, b.id) || !after.has(b.id) {
            continue;
        }
        // A copy, whose faces come from nowhere, has the numbers of the body it was made of, and its paint.
        let faces = now.remove(&b.id);
        if faces.is_none() && !before.has(b.id) {
            continue;
        }
        let faces: Vec<(u32, &Paint)> = faces.unwrap_or_default().into_iter().filter_map(|(f, p)| Some((f, p?))).collect();
        b.face_colors = faces.iter().filter_map(|(f, p)| Some((*f, p.0?))).collect();
        b.face_appearances = faces.iter().filter_map(|(f, p)| Some((*f, p.1.clone()?))).collect();
    }
}

/// As [`follow`], for decals: each stays on its face, or on the nearest piece of it.
pub(crate) fn follow_decals(decals: &mut [Decal], before: &Origins, after: &Origins) {
    if decals.iter().all(|d| before.stands(after, d.body)) {
        return;
    }
    let same = |a: &Arc<Origin>, b: &Arc<Origin>| Arc::ptr_eq(a, b) || a == b;
    for d in decals.iter_mut().filter(|d| !before.stands(after, d.body)) {
        let Some((.., origin, _)) = before.faces().find(|(body, face, ..)| (*body, *face) == (d.body, d.face)) else { continue };
        let pieces = after.faces().filter(|(_, _, o, _)| same(o, origin));
        let far = |body: ItemId, center: DVec3| (body != d.body, center.distance(d.center));
        let near = pieces.map(|(body, face, _, center)| (far(body, center), body, face));
        if let Some((_, body, face)) = near.min_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal)) {
            (d.body, d.face) = (body, face);
        }
    }
}

impl Session {
    /// Gives `earlier`, the model as it was at a step before `now`, the looks, face colors, decals and Visualization
    /// settings of `now`. What is on a face that `earlier` doesn't have for certain is left out.
    ///
    /// `moved` are the faces of `earlier` that were moved on the way to `now`, which are found by the way they look.
    pub fn carry_paint(&self, earlier: &mut Document, now: &Document, moved: &[Pick]) {
        earlier.decal_images.clone_from(&now.decal_images);
        earlier.visual.clone_from(&now.visual);
        let mut decals = now.decals.clone();
        for b in &mut earlier.bodies {
            let Some(from) = now.body(b.id) else { continue };
            b.appearance.clone_from(&from.appearance);
            if Arc::ptr_eq(&b.mesh, &from.mesh) {
                b.face_colors.clone_from(&from.face_colors);
                b.face_appearances.clone_from(&from.face_appearances);
                continue;
            }
            let on_it = decals.iter().filter(|d| d.body == b.id).map(|d| d.face);
            let painted: BTreeSet<u32> = from
                .face_colors
                .iter()
                .map(|(face, _)| *face)
                .chain(from.face_appearances.iter().map(|(face, _)| *face))
                .chain(on_it)
                .collect();
            let origins = if painted.is_empty() { Vec::new() } else { self.face_origins(b, from, moved, &painted) };
            let origin = |face: u32| origins.get(face as usize).copied().flatten();
            b.face_colors = paint_on(&origins, &from.face_colors);
            b.face_appearances = paint_on(&origins, &from.face_appearances);
            decals.retain_mut(|d| {
                if d.body != b.id {
                    return true;
                }
                let Some(face) = origin(d.face) else { return false };
                d.face = face;
                true
            });
        }
        let has = |id: ItemId| earlier.bodies.iter().any(|b| b.id == id);
        decals.retain(|d| has(d.body));
        earlier.decals = decals;
    }

    /// For each face of `now`, the face of `earlier` that it is, as far as it matters for its `painted` faces.
    ///
    /// Working out a face's plane goes through the whole body, so that is done once a face, and only for faces that
    /// could change where the paint goes.
    fn face_origins(&self, earlier: &Body, now: &Body, moved: &[Pick], painted: &BTreeSet<u32>) -> Vec<Option<u32>> {
        let k = self.kernel.as_ref();
        let known = RefCell::new(BTreeMap::new());
        let plane = |is_now: bool, face: u32| {
            let b = if is_now { now } else { earlier };
            *known.borrow_mut().entry((is_now, face)).or_insert_with(|| k.face_plane(&b.shape, face).ok())
        };
        // Both flat and looking the same way, or both not flat.
        let same_way = |was: u32, face: u32| match (plane(false, was), plane(true, face)) {
            (Some(Some(a)), Some(Some(b))) => a.normal.dot(b.normal) > 1.0 - 1e-6,
            (Some(None), Some(None)) => true,
            _ => false,
        };
        let moved: BTreeSet<u32> = moved
            .iter()
            .filter_map(|p| match p {
                Pick::Face { body, face } if *body == earlier.id => Some(*face),
                _ => None,
            })
            .collect();
        let mut origins = k.match_faces(&earlier.shape, &now.shape).unwrap_or_default();
        let origin = |face: &u32| origins.get(*face as usize).copied().flatten();
        let asked: BTreeSet<u32> = painted.iter().filter_map(origin).chain(moved.iter().copied()).collect();
        for (face, was) in (0u32..).zip(&mut origins) {
            *was = was.filter(|w| !asked.contains(w) || same_way(*w, face));
        }
        let lost: Vec<u32> = (0u32..).zip(&origins).filter(|(face, was)| was.is_none() && painted.contains(face)).map(|(f, _)| f).collect();
        if lost.is_empty() {
            return origins;
        }
        // The rest: a face that was moved, or one that grew and covers the place it had. Only when no other face could be
        // meant.
        let lies_on = k.match_faces(&now.shape, &earlier.shape).unwrap_or_default();
        let taken: BTreeSet<u32> = origins.iter().copied().flatten().collect();
        for face in lost {
            let mut could_be = (0u32..)
                .zip(&lies_on)
                .filter(|(w, on)| (**on == Some(face) || moved.contains(w)) && !taken.contains(w) && same_way(*w, face))
                .map(|(w, _)| w);
            let (Some(was), None) = (could_be.next(), could_be.next()) else { continue };
            let another = |(f, from): (u32, &Option<u32>)| f != face && from.is_none() && same_way(was, f);
            if moved.contains(&was) && (0u32..).zip(&origins).any(another) {
                continue;
            }
            if let Some(slot) = origins.get_mut(face as usize) {
                *slot = Some(was);
            }
        }
        origins
    }
}

/// What faces are painted with, on the faces they come from. A face that was cut up since has it only when all its pieces do.
fn paint_on<T: Clone + PartialEq>(origins: &[Option<u32>], paint: &[(u32, T)]) -> Vec<(u32, T)> {
    let paint: BTreeMap<u32, &T> = paint.iter().map(|(face, p)| (*face, p)).collect();
    let mut on: BTreeMap<u32, Option<&T>> = BTreeMap::new();
    for (face, was) in (0u32..).zip(origins).filter_map(|(face, was)| Some((face, (*was)?))) {
        let has = paint.get(&face).copied();
        let kept = on.entry(was).or_insert(has);
        if *kept != has {
            *kept = None;
        }
    }
    on.into_iter().filter_map(|(face, p)| Some((face, p?.clone()))).collect()
}
