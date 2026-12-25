//! What bodies are painted with, carried to the model as an earlier History step left it. Paint isn't a modeling step:
//! where an earlier model shows, it is there too, on the faces that are the same.

use std::collections::BTreeMap;
use std::sync::Arc;

use shapecraft_doc::{Body, Document, ItemId, Pick};

use crate::Session;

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
                continue;
            }
            let origins = if from.face_colors.is_empty() && !decals.iter().any(|d| d.body == b.id) {
                Vec::new()
            } else {
                self.face_origins(b, from, moved)
            };
            let origin = |face: u32| origins.get(face as usize).copied().flatten();
            b.face_colors = colors_on(&origins, &from.face_colors);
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

    /// For each face of `now`, the face of `earlier` that it is.
    fn face_origins(&self, earlier: &Body, now: &Body, moved: &[Pick]) -> Vec<Option<u32>> {
        let k = self.kernel.as_ref();
        let plane = |b: &Body, face: u32| k.face_plane(&b.shape, face).ok();
        // Both flat and looking the same way, or both not flat.
        let same_way = |was: u32, face: u32| match (plane(earlier, was), plane(now, face)) {
            (Some(Some(a)), Some(Some(b))) => a.normal.dot(b.normal) > 1.0 - 1e-6,
            (Some(None), Some(None)) => true,
            _ => false,
        };
        let level = |was: u32, face: u32| match (plane(earlier, was), plane(now, face)) {
            (Some(Some(a)), Some(Some(b))) => (b.origin - a.origin).dot(a.normal).abs() < 1e-4,
            _ => false,
        };
        let mut origins = k.match_faces(&earlier.shape, &now.shape).unwrap_or_default();
        for (face, was) in (0u32..).zip(&mut origins) {
            *was = was.filter(|w| same_way(*w, face));
        }
        // The rest: a face that was moved, or one that grew past where it was in its own plane. Only when no other face
        // could be meant.
        let left: Vec<u32> = (0..k.face_count(&earlier.shape).unwrap_or(0)).filter(|w| !origins.contains(&Some(*w))).collect();
        let was_moved = |was: u32| moved.contains(&Pick::Face { body: earlier.id, face: was });
        let pairs: Vec<(u32, u32)> = (0u32..)
            .zip(&origins)
            .filter(|(_, was)| was.is_none())
            .flat_map(|(face, _)| left.iter().map(move |was| (face, *was)))
            .filter(|(face, was)| same_way(*was, *face) && (was_moved(*was) || level(*was, *face)))
            .collect();
        for &(face, was) in &pairs {
            let sure = pairs.iter().filter(|(f, w)| *f == face || *w == was).count() == 1;
            if let Some(slot) = origins.get_mut(face as usize).filter(|_| sure) {
                *slot = Some(was);
            }
        }
        origins
    }
}

/// The face `colors` on the faces they come from. A face that was cut up since has a color only when all its pieces do.
fn colors_on(origins: &[Option<u32>], colors: &[(u32, [f32; 3])]) -> Vec<(u32, [f32; 3])> {
    let colors: BTreeMap<u32, [f32; 3]> = colors.iter().copied().collect();
    let mut on: BTreeMap<u32, Option<[f32; 3]>> = BTreeMap::new();
    for (face, was) in (0u32..).zip(origins).filter_map(|(face, was)| Some((face, (*was)?))) {
        let color = colors.get(&face).copied();
        let kept = on.entry(was).or_insert(color);
        if *kept != color {
            *kept = None;
        }
    }
    on.into_iter().filter_map(|(face, color)| Some((face, color?))).collect()
}
