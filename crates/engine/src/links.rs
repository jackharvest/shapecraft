//! Where a point drawn on a sketch links to the edges of the bodies around it: an end drawn on an edge slides along it,
//! on its middle stays there, on a corner is held there. A replay draws the curve again from what was recorded about its
//! links, at the edges as they are then.

use std::collections::{BTreeMap, BTreeSet};

use glam::{DVec2, DVec3};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use shapecraft_doc::constraints::{error, holds_at, locked_at, placed, points, projected_lines, residuals, segment_of, solve, with_point};
use shapecraft_doc::sketch_ops::lies_on;
use shapecraft_doc::{
    Body, BodySpot, Constraint, Document, EdgeShape, Element, ItemId, LogEntry, Sketch, SketchEntity, SketchPlane, TopoRef, circle_through,
};
use shapecraft_kernel::EdgeCurve;

use crate::cmd::{body_edge_entities, edge_entity, keep_sizes};
use crate::keep::follow;
use crate::{EngineError, Params, Result, Session, refs};

/// A body's edge that lies on a sketch's plane, as a curve of the sketch.
pub struct BodyEdgeOn {
    pub body: ItemId,
    pub edge: u32,
    pub curve: SketchEntity,
}

/// The edges of the shown `bodies` that lie on `plane`, as curves in its coordinates.
pub fn body_edges_on(s: &Session, bodies: &[Body], plane: &SketchPlane) -> Vec<BodyEdgeOn> {
    bodies.iter().flat_map(|b| edges_of(s, b, plane, None)).collect()
}

/// The edges of the shown `bodies` off `plane` that show on it as a line (see [`projected_edge`]), `curve` holding that
/// line. An edge whose mesh points don't make a line on the plane is passed over before the kernel is asked for its curve.
pub fn projected_edges_on(s: &Session, bodies: &[Body], plane: &SketchPlane) -> Vec<BodyEdgeOn> {
    let shows_as_line = |line: &[[f32; 3]]| {
        let world: Vec<DVec3> = line.iter().map(|p| DVec3::from(p.map(f64::from))).collect();
        let on: Vec<DVec2> = world.iter().map(|p| plane.to_local(*p)).collect();
        let (Some(&a), Some(w)) = (on.first(), world.first()) else { return false };
        let Some(&b) = on.iter().max_by(|p, q| p.distance(a).total_cmp(&q.distance(a))) else { return false };
        let (reach, along) = (reach(*w), (b - a).normalize_or_zero());
        a.distance(b) > reach && on.iter().all(|p| (*p - a).perp_dot(along).abs() < reach)
    };
    let mut out = Vec::new();
    for b in bodies.iter().filter(|b| !b.is_mesh() && s.doc.item_shown(b.id)) {
        let off = b.mesh.edges.iter().zip(&b.mesh.edge_ids).filter(|(line, _)| !line.is_empty() && !plane.contains_mesh_edge(line));
        for (_, &edge) in off.filter(|(line, _)| shows_as_line(line)) {
            if refs::beside(b, edge).is_some()
                && let Some(shape) = projected_edge(s, b, edge, plane)
            {
                out.push(BodyEdgeOn { body: b.id, edge, curve: shape.entity() });
            }
        }
    }
    out
}

/// The edges of one body on the plane; with `near` (a world point and a reach), only those whose polyline's box, grown
/// by its own diagonal and the reach, holds the point, so the kernel isn't asked for the others' curves.
fn edges_of(s: &Session, b: &Body, plane: &SketchPlane, near: Option<(DVec3, f64)>) -> Vec<BodyEdgeOn> {
    if b.is_mesh() || !s.doc.item_shown(b.id) {
        return Vec::new();
    }
    b.mesh
        .edges
        .iter()
        .zip(&b.mesh.edge_ids)
        .filter(|(line, _)| !line.is_empty() && plane.contains_mesh_edge(line) && near.is_none_or(|n| close(line, n)))
        .filter_map(|(_, &edge)| {
            let curve = edge_entity(plane, s.kernel.edge_curve(&b.shape, edge).ok()?)?;
            Some(BodyEdgeOn { body: b.id, edge, curve })
        })
        .collect()
}

/// Whether a body's mesh point `p` lies on `plane`, to within what single-precision mesh points carry. Not further: a
/// board's silkscreen and pads 0.002 mm above its face show no points while the parts standing on the face do.
pub fn mesh_point_on(plane: &SketchPlane, p: DVec3) -> bool {
    (p - plane.origin).dot(plane.normal()).abs() < 5e-4 + 1e-6 * p.length()
}

/// The area-weighted middles of body `b`'s faces that lie flat on `plane`, by face, in its coordinates. Triangles the mesh
/// gives no face count as one face, numbered `u32::MAX`.
pub fn face_centers_on(b: &Body, plane: &SketchPlane) -> Vec<(u32, DVec2)> {
    let on = |p: DVec3| mesh_point_on(plane, p);
    let m = &b.mesh;
    let at = |i: u32| m.positions.get(i as usize).map(|p| DVec3::from(p.map(f64::from)));
    // (Most bodies have nothing on the plane: a look at their vertices settles it.)
    if !m.positions.iter().any(|p| on(DVec3::from(p.map(f64::from)))) {
        return Vec::new();
    }
    let mut faces: BTreeMap<u32, (f64, DVec3, bool)> = BTreeMap::new();
    for (t, tri) in m.indices.as_chunks::<3>().0.iter().enumerate() {
        let (Some(a), Some(b), Some(c)) = (at(tri[0]), at(tri[1]), at(tri[2])) else { continue };
        let face = m.triangle_faces.get(t).copied().unwrap_or(u32::MAX);
        let area = (b - a).cross(c - a).length() / 2.0;
        let e = faces.entry(face).or_insert((0.0, DVec3::ZERO, true));
        e.0 += area;
        e.1 += (a + b + c) / 3.0 * area;
        e.2 &= on(a) && on(b) && on(c);
    }
    faces
        .into_iter()
        .filter(|(_, (area, _, flat))| *flat && *area > 1e-12)
        .map(|(f, (area, sum, _))| (f, plane.to_local(sum / area)))
        .collect()
}

/// The area-weighted middle of body `b`'s face `face`, in `plane`'s coordinates; `None` unless the face lies flat on it.
pub fn face_center_on(b: &Body, face: u32, plane: &SketchPlane) -> Option<DVec2> {
    face_centers_on(b, plane).into_iter().find(|(f, _)| *f == face).map(|(_, p)| p)
}

/// A point where a sketch's plane cuts through a body's edge, in the plane's coordinates.
pub struct CrossingOn {
    pub body: ItemId,
    pub edge: u32,
    pub at: DVec2,
}

/// Where `plane` cuts through the edges of the shown `bodies`. A body or an edge whose mesh points all lie on one side
/// of the plane (or on it) is passed over before the kernel is asked for its curve.
pub fn crossings_on(s: &Session, bodies: &[Body], plane: &SketchPlane) -> Vec<CrossingOn> {
    crossings_near(s, bodies, plane, None)
}

/// [`crossings_on`], shown bodies only (a held point is followed on a hidden one by [`crossings_at`]); with `near` (a
/// world point and a reach), only on edges whose polyline's box, grown by its own diagonal and the reach, holds the
/// point, so the kernel isn't asked for the others' curves.
fn crossings_near(s: &Session, bodies: &[Body], plane: &SketchPlane, near: Option<(DVec3, f64)>) -> Vec<CrossingOn> {
    let shown = bodies.iter().filter(|b| s.doc.item_shown(b.id));
    shown.flat_map(|b| crossings_in(s, b, plane, |_, line| near.is_none_or(|n| close(line, n)))).collect()
}

/// Where `plane` cuts through edge `edge` of body `b`, shown or not: a link holds on a hidden body too.
fn crossings_at(s: &Session, b: &Body, edge: u32, plane: &SketchPlane) -> impl Iterator<Item = DVec2> + use<> {
    crossings_in(s, b, plane, |e, _| e == edge).into_iter().map(|c| c.at)
}

/// Where `plane` cuts through the edges of body `b` that `wanted` takes, by number and mesh points.
fn crossings_in(s: &Session, b: &Body, plane: &SketchPlane, wanted: impl Fn(u32, &[[f32; 3]]) -> bool) -> Vec<CrossingOn> {
    let n = plane.normal();
    // -1, 0 or 1: below the plane, on it within what single-precision mesh points carry, or above it.
    let side = |p: &[f32; 3]| {
        let q = DVec3::from(p.map(f64::from));
        let d = (q - plane.origin).dot(n);
        if d.abs() < 1e-3 + 1e-6 * q.length() { 0 } else { d.signum() as i32 }
    };
    let cut = |points: &[[f32; 3]]| points.iter().any(|p| side(p) < 0) && points.iter().any(|p| side(p) > 0);
    let mut out = Vec::new();
    if b.is_mesh() || !cut(&b.mesh.positions) {
        return out;
    }
    for (_, &edge) in b.mesh.edges.iter().zip(&b.mesh.edge_ids).filter(|(line, edge)| wanted(**edge, line) && cut(line)) {
        let Ok(curve) = s.kernel.edge_curve(&b.shape, edge) else { continue };
        out.extend(crossings_of(&curve, plane).into_iter().map(|at| CrossingOn { body: b.id, edge, at }));
    }
    out
}

/// Where `plane` cuts through an edge, in its coordinates. A line or a circle exactly; an arc where its circle does, on
/// the arc; any other curve between neighboring samples on either side. An end within [`reach`] of the plane is a
/// corner, not a crossing.
pub(crate) fn crossings_of(curve: &EdgeCurve, plane: &SketchPlane) -> Vec<DVec2> {
    let n = plane.normal();
    let off = |p: DVec3| (p - plane.origin).dot(n);
    let on = |p: DVec3| off(p).abs() < reach(p);
    let between = |a: DVec3, b: DVec3| {
        let (da, db) = (off(a), off(b));
        // (A point on the plane counts as above it, so a sample right on it starts one crossing, not none.)
        ((da < 0.0) != (db < 0.0)).then(|| a.lerp(b, da / (da - db)))
    };
    let (found, ends): (Vec<DVec3>, Vec<DVec3>) = match curve {
        EdgeCurve::Line { a, b } => (between(*a, *b).into_iter().collect(), vec![*a, *b]),
        EdgeCurve::Other { points } => {
            let (first, last) = (points.first().copied(), points.last().copied());
            // A closed curve has no ends, as a circle: its seam can be a crossing, also between its last sample and
            // its first when they lie a hair apart on either side.
            let closed = first.zip(last).filter(|(a, b)| a.distance(*b) < 1e-6);
            let mut found: Vec<DVec3> =
                points.windows(2).filter_map(|w| between(w[0], w[1])).chain(closed.and_then(|(a, b)| between(b, a))).collect();
            // A sample on the plane between two on one side is found from both windows: once.
            found.dedup_by(|p, q| p.distance(*q) < 1e-9);
            if found.len() > 1 && found.first().zip(found.last()).is_some_and(|(p, q)| p.distance(*q) < 1e-9) {
                found.pop();
            }
            let ends = if closed.is_some() { Vec::new() } else { first.into_iter().chain(last).collect() };
            (found, ends)
        }
        EdgeCurve::Circle { .. } | EdgeCurve::Arc { .. } => {
            let Some((center, normal, radius)) = round(curve) else { return Vec::new() };
            // The line where the circle's plane meets this one: `toward` runs square to it in the circle's plane.
            let toward = n - normal * n.dot(normal);
            let (Some(along), Some(unit)) = (normal.cross(n).try_normalize(), toward.try_normalize()) else { return Vec::new() };
            let foot = center - unit * (off(center) / toward.length());
            let half = radius * radius - foot.distance_squared(center);
            if half.is_nan() || half <= 0.0 {
                return Vec::new();
            }
            let both = [foot - along * half.sqrt(), foot + along * half.sqrt()];
            match *curve {
                // On the arc when on the side of the chord that the arc is on.
                EdgeCurve::Arc { a, mid, b } => {
                    let chord = |q: DVec3| (b - a).cross(q - a).dot(normal);
                    (both.into_iter().filter(|q| chord(*q) * chord(mid) >= 0.0).collect(), vec![a, b])
                }
                _ => (both.to_vec(), Vec::new()),
            }
        }
    };
    let corners: Vec<DVec3> = ends.into_iter().filter(|e| on(*e)).collect();
    found.into_iter().filter(|p| corners.iter().all(|c| c.distance(*p) >= reach(*c))).map(|p| plane.to_local(p)).collect()
}

/// Whether the box of an edge's polyline, grown by its own diagonal and the reach, holds the point.
fn close(line: &[[f32; 3]], (p, reach): (DVec3, f64)) -> bool {
    let v = |q: &[f32; 3]| DVec3::from(q.map(f64::from));
    let lo = line.iter().map(v).fold(DVec3::INFINITY, DVec3::min);
    let hi = line.iter().map(v).fold(DVec3::NEG_INFINITY, DVec3::max);
    let grow = (hi - lo).length() + reach;
    p.cmpge(lo - grow).all() && p.cmple(hi + grow).all()
}

/// The line that a body's edge makes on the plane: a straight edge, or a round or free-form one seen side-on, as a
/// cylinder's rim. `None` when it projects to a curve, or to next to nothing (an edge seen end-on). A bent edge's line runs
/// square to the edge's axis (see [`axis`]), whichever of its points is widest from here.
pub fn projected_edge(s: &Session, b: &Body, edge: u32, plane: &SketchPlane) -> Option<EdgeShape> {
    let curve = s.kernel.edge_curve(&b.shape, edge).ok()?;
    let along = axis(&curve).map(|(_, normal, _)| normal.cross(plane.normal()));
    let line = round_side_on(plane, &curve).or_else(|| edge_entity(plane, curve))?;
    let SketchEntity::Line { a, b } = line else { return None };
    let shape = EdgeShape::of(&line).filter(|_| a.distance(b) >= 1e-6)?;
    let back = along.is_some_and(|along| (plane.to_world(b) - plane.to_world(a)).dot(along) < 0.0);
    Some(if back { turned_round(shape) } else { shape })
}

/// The center, normal and size of an edge that isn't straight, the normal by the way the kernel runs along it.
fn axis(curve: &EdgeCurve) -> Option<(DVec3, DVec3, f64)> {
    let EdgeCurve::Other { points } = curve else { return round(curve) };
    let first = *points.first()?;
    let center = points.iter().sum::<DVec3>() / points.len() as f64;
    let size = points.iter().map(|p| p.distance(first)).fold(0.0, f64::max);
    // (The halves of an S can make up for each other: then by the first of them.)
    [points.as_slice(), &points[..=points.len() / 2]].into_iter().find_map(|part| {
        let around: DVec3 = part.windows(2).map(|w| (w[0] - first).cross(w[1] - first)).sum();
        (around.length() > 1e-6 * size * size).then(|| (center, around.normalize_or_zero(), size))
    })
}

/// The center, normal and radius of a circle or an arc.
fn round(curve: &EdgeCurve) -> Option<(DVec3, DVec3, f64)> {
    match *curve {
        EdgeCurve::Circle { center, normal, radius } => Some((center, normal.try_normalize()?, radius)),
        EdgeCurve::Arc { a, mid, b } => {
            let on = SketchPlane::from_normal(a, (mid - a).cross(b - a))?;
            let (center, radius) = circle_through(on.to_local(a), on.to_local(mid), on.to_local(b))?;
            Some((on.to_world(center), on.normal(), radius))
        }
        EdgeCurve::Line { .. } | EdgeCurve::Other { .. } => None,
    }
}

/// A circle or an arc whose plane is square to this one, as the line it makes, out to its widest points.
fn round_side_on(plane: &SketchPlane, curve: &EdgeCurve) -> Option<SketchEntity> {
    let (center, normal, radius) = round(curve)?;
    let arc = if let EdgeCurve::Arc { a, mid, b } = *curve { Some([a, mid, b]) } else { None };
    if normal.dot(plane.normal()).abs() * radius >= 1e-6 * radius.max(1.0) {
        return None;
    }
    let along = normal.cross(plane.normal()).try_normalize()?;
    // On the arc when on the side of the chord that the arc is on.
    let on_curve = |p: &DVec3| {
        arc.is_none_or(|[a, mid, b]| {
            let side = |q: DVec3| (b - a).cross(q - a).dot(normal);
            side(*p) * side(mid) >= 0.0
        })
    };
    let widest = [center - along * radius, center + along * radius].into_iter().filter(on_curve);
    let reached = widest.chain(arc.into_iter().flat_map(|[a, _, b]| [a, b])).map(|p| (p - center).dot(along));
    let (lo, hi) = reached.fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), t| (lo.min(t), hi.max(t)));
    Some(SketchEntity::Line { a: plane.to_local(center + along * lo), b: plane.to_local(center + along * hi) })
}

/// How far from a body's edge a point of the sketch still counts as on it: snapped points come from single-precision
/// meshes, so they are a little off the exact edge.
fn reach(world: DVec3) -> f64 {
    1e-3 + 1e-6 * world.length()
}

/// The point that an [`Element::Origin`] or [`Element::BodyCorner`] keeps in nanometres.
fn spot(u: i64, v: i64) -> DVec2 {
    DVec2::new(u as f64 * 1e-6, v as f64 * 1e-6)
}

/// The two ends of a line or an arc; a circle has none.
fn ends(shape: &EdgeShape) -> Vec<DVec2> {
    match shape.entity() {
        SketchEntity::Line { a, b } | SketchEntity::Arc { a, b, .. } => vec![a, b],
        _ => Vec::new(),
    }
}

/// Whether two edges are in the same place, either way round.
fn same_place(a: &EdgeShape, b: &EdgeShape) -> bool {
    let near = |p: DVec2, q: DVec2| p.distance(q) < 1e-5;
    match (a.entity(), b.entity()) {
        (SketchEntity::Circle { center: p, radius: r }, SketchEntity::Circle { center: q, radius: o }) => {
            near(p, q) && (r - o).abs() < 1e-5
        }
        (SketchEntity::Line { a, b }, SketchEntity::Line { a: p, b: q }) => (near(a, p) && near(b, q)) || (near(a, q) && near(b, p)),
        (SketchEntity::Arc { a, mid, b }, SketchEntity::Arc { a: p, mid: m, b: q }) => {
            near(mid, m) && ((near(a, p) && near(b, q)) || (near(a, q) && near(b, p)))
        }
        _ => false,
    }
}

/// What the end `a`, at `at`, links to, and exactly where that puts it: of the sketch's own body first, then of the others,
/// a corner, else a middle, a center, a crossing, a face's middle, else anywhere along an edge. While the sketch is edited
/// in the past, that's an edge or a point which the body has at the sketch's own step and still has in the same place after
/// every step.
pub(crate) fn link_at(s: &Session, sketch: ItemId, a: Element, at: DVec2) -> Option<(Constraint, DVec2)> {
    let sk = s.doc.sketch(sketch)?;
    let world = sk.plane.to_world(at);
    let reach = reach(world);
    let bodies = s.bodies_at_sketch()?;
    let near = |b: &Body| edges_of(s, b, &sk.plane, Some((world, reach)));
    let touching = |b: &Body| {
        let shown: Option<Vec<EdgeShape>> = s
            .editing_past()
            .then(|| s.doc.body(b.id).map(near).unwrap_or_default().iter().filter_map(|e| EdgeShape::of(&e.curve)).collect());
        let touching: Vec<_> = near(b)
            .into_iter()
            // (A replay finds an edge again by the faces beside it.)
            .filter(|e| refs::beside(b, e.edge).is_some())
            .filter_map(|e| {
                let shape = EdgeShape::of(&e.curve).filter(|e| shown.as_ref().is_none_or(|all| all.iter().any(|o| same_place(e, o))))?;
                let nearest = nearest_on(&shape.entity(), at)?;
                (nearest.distance(at) <= reach).then_some((e.edge, shape, nearest))
            })
            .collect();
        (b.id, touching)
    };
    let link = |bodies: &[&Body]| {
        let touching: Vec<_> = bodies.iter().map(|b| touching(b)).collect();
        let spot = |kind| bodies.iter().find_map(|b| spot_link(s, b, &sk.plane, kind, a, at, reach));
        touching
            .iter()
            .find_map(|(body, t)| key_point_on(*body, t, a, at, reach))
            .or_else(|| spot(BodySpot::Center))
            .or_else(|| spot(BodySpot::Crossing))
            .or_else(|| bodies.iter().find_map(|b| face_link(s, b, &sk.plane, a, at, reach)))
            .or_else(|| touching.iter().find_map(|(body, t)| along(*body, t, a)))
    };
    let (own, others): (Vec<&Body>, Vec<&Body>) = bodies.iter().partition(|b| Some(b.id) == sk.on_body);
    link(&own).or_else(|| link(&others))
}

/// The centers of the circles and arcs of body `b` on `plane`, or the points where it cuts through the body's edges, within
/// `reach` of `at`, by edge, in its coordinates.
fn spots_of(s: &Session, b: &Body, plane: &SketchPlane, kind: BodySpot, at: DVec2, reach: f64) -> Vec<(u32, DVec2)> {
    let found: Vec<(u32, DVec2)> = match kind {
        // (Not by the `near` of `edges_of`: an arc's center can lie far from the arc.)
        BodySpot::Center => edges_of(s, b, plane, None)
            .into_iter()
            .filter_map(|e| match e.curve {
                SketchEntity::Circle { center, .. } => Some((e.edge, center)),
                SketchEntity::Arc { a, mid, b } => Some((e.edge, circle_through(a, mid, b)?.0)),
                _ => None,
            })
            .collect(),
        // (A crossing lies on its edge, so the edge's box holds it.)
        BodySpot::Crossing => crossings_near(s, std::slice::from_ref(b), plane, Some((plane.to_world(at), reach)))
            .into_iter()
            .map(|c| (c.edge, c.at))
            .collect(),
    };
    found.into_iter().filter(|(edge, p)| p.distance(at) <= reach && refs::beside(b, *edge).is_some()).collect()
}

/// The end `a`, at `at`, held on body `b`'s center or crossing there (`kind`), and exactly where that is.
fn spot_link(s: &Session, b: &Body, plane: &SketchPlane, kind: BodySpot, a: Element, at: DVec2, reach: f64) -> Option<(Constraint, DVec2)> {
    let mut found = spots_of(s, b, plane, kind, at, reach);
    if s.editing_past() && !found.is_empty() {
        let shown = s.doc.body(b.id).map(|b| spots_of(s, b, plane, kind, at, reach + 1e-5)).unwrap_or_default();
        found.retain(|(_, p)| shown.iter().any(|(_, q)| q.distance(*p) < 1e-5));
    }
    let (edge, p) = found.into_iter().min_by(|x, y| x.1.distance(at).total_cmp(&y.1.distance(at)))?;
    let Some(Element::Origin { u, v }) = Element::origin_at(p) else { return None };
    Some((Constraint::Coincident { a, b: Element::BodyPoint { body: b.id, edge, at: kind, u, v } }, spot(u, v)))
}

/// The end `a`, at `at`, held on the middle of body `b`'s face there, and exactly where that is. Not a middle on the
/// origin: the snap there says "Origin", so an end there stays on it.
fn face_link(s: &Session, b: &Body, plane: &SketchPlane, a: Element, at: DVec2, reach: f64) -> Option<(Constraint, DVec2)> {
    if b.is_mesh() || !s.doc.item_shown(b.id) {
        return None;
    }
    let origin = plane.to_local(DVec3::ZERO);
    let reach_at = |p: DVec2| self::reach(plane.to_world(p));
    let near = |b: &Body, reach: f64| -> Vec<(u32, DVec2)> {
        let middles = face_centers_on(b, plane).into_iter().filter(|(face, p)| *face != u32::MAX && p.distance(origin) >= reach_at(*p));
        middles.filter(|(_, p)| p.distance(at) <= reach).collect()
    };
    let mut found = near(b, reach);
    if s.editing_past() && !found.is_empty() {
        let shown = s.doc.body(b.id).map(|b| near(b, reach + 1e-5)).unwrap_or_default();
        found.retain(|(_, p)| shown.iter().any(|(_, q)| q.distance(*p) < 1e-5));
    }
    let (face, p) = found.into_iter().min_by(|x, y| x.1.distance(at).total_cmp(&y.1.distance(at)))?;
    let Some(Element::Origin { u, v }) = Element::origin_at(p) else { return None };
    Some((Constraint::Coincident { a, b: Element::BodyFace { body: b.id, face, u, v } }, spot(u, v)))
}

/// The straight edge a new dimension can use at this sketch's step.
pub(crate) fn dimension_edge(s: &Session, sketch: ItemId, body: ItemId, edge: u32) -> Option<Element> {
    picked_edge(s, sketch, body, edge).filter(|e| matches!(e, Element::BodyEdge { shape: EdgeShape::Line(_), .. }))
}

/// The edge a new constraint can use at this sketch's step: one lying on its plane, straight or round.
pub(crate) fn picked_edge(s: &Session, sketch: ItemId, body: ItemId, edge: u32) -> Option<Element> {
    let shape = EdgeShape::of(body_edge_entities(s, sketch, &[(body, edge)]).ok()?.first()?)?;
    let bodies = s.bodies_at_sketch()?;
    let b = bodies.iter().find(|b| b.id == body)?;
    let (edge, shape) = if s.editing_past() {
        let plane = s.doc.sketch(sketch)?.plane;
        let mut same = edges_of(s, b, &plane, None).into_iter().filter_map(|e| {
            let past = EdgeShape::of(&e.curve)?;
            same_place(&past, &shape).then_some((e.edge, past))
        });
        let found = same.next()?;
        if same.next().is_some() {
            return None;
        }
        found
    } else {
        (edge, shape)
    };
    refs::beside(b, edge)?;
    Some(Element::BodyEdge { body, edge, shape })
}

/// Records which body edge a new dimension depends on.
pub(crate) fn record_dimension(s: &mut Session, p: &Params, a: Element, b: Element) {
    log(s, p, &CONSTRAINED, Map::from_iter([("holds".into(), json!([a, b]))]));
}

/// [`record_dimension`] for one that runs to the linked line `line`: the edge it's held on, and its number.
pub(crate) fn record_linked(s: &mut Session, p: &Params, sketch: ItemId, a: Element, line: u32) {
    let Some(side) = s.doc.sketch(sketch).and_then(|sk| linked_sides(sk).find(|(n, _)| *n == line)).map(|(_, side)| side) else { return };
    log(s, p, &CONSTRAINED, Map::from_iter([("holds".into(), json!([a, side])), ("line".into(), json!(line))]));
}

/// [`record_dimension`] or [`record_linked`], by what the new dimension from `a` runs to, with where the side is.
pub(crate) fn record_side(s: &mut Session, p: &Params, sketch: ItemId, a: Element, side: Element) {
    match side {
        Element::Segment { entity, .. } => record_linked(s, p, sketch, a, entity),
        _ => record_dimension(s, p, a, side),
    }
    record_where(s, sketch);
}

/// Records the side that a `project` with "linked" brought in as the linked line `line`, and that line's number.
pub(crate) fn record_projected(s: &mut Session, p: &Params, sketch: ItemId, line: u32) {
    let Some(side) = s.doc.sketch(sketch).and_then(|sk| linked_sides(sk).find(|(n, _)| *n == line)).map(|(_, side)| side) else { return };
    log(s, p, &CONSTRAINED, Map::from_iter([("holds".into(), json!([side])), ("line".into(), json!(line))]));
    record_where(s, sketch);
}

/// Has the step just logged with a linked line or an angle keep where its side is now (see [`follow_side`]).
fn record_where(s: &mut Session, sketch: ItemId) {
    let logged = s.log_params.as_ref().filter(|p| p["line"].is_u64() || p["kind"] == "angle");
    let now = logged.and_then(|p| recorded_edge(p.get("holds"))).and_then(|(body, edge, _)| {
        let plane = s.doc.sketch(sketch)?.plane;
        let bodies = s.bodies_at_sketch()?;
        let b = bodies.iter().find(|b| b.id == body)?;
        let curve = s.kernel.edge_curve(&b.shape, edge).ok()?;
        let ends = ends_in_space(&curve)?;
        let refs = refs::of_links(s, &bodies, logged?.get("holds")?);
        let with_faces = runs_with_faces(&refs, (body, edge), &curve, ends);
        Some(SideAt { edge, ends, with_faces, on: projected_edge(s, b, edge, &plane)? })
    });
    if let (Some(now), Some(params)) = (now, s.log_params.as_mut().and_then(Value::as_object_mut)) {
        params.insert("side".into(), json!(now));
    }
}

/// The body's edge in a recorded `holds`, and its shape there.
fn recorded_edge(holds: Option<&Value>) -> Option<(ItemId, u32, EdgeShape)> {
    let holds: Vec<Element> = parsed(holds)?;
    holds.into_iter().find_map(|el| if let Element::BodyEdge { body, edge, shape } = el { Some((body, edge, shape)) } else { None })
}

/// Where a rebuild last found the side of a recorded constraint.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct SideAt {
    /// Its number on the body.
    edge: u32,
    /// Two points in space that tell its direction (see [`ends_in_space`]), in the kernel's order.
    ends: [DVec3; 2],
    /// Whether it runs the way that a flat face beside it gives it (see [`runs_with_faces`]).
    with_faces: Option<bool>,
    /// The line it made on the sketch when the step was made, turned round when the kernel turned the edge round since:
    /// it runs the way `ends` do.
    on: EdgeShape,
}

impl SideAt {
    /// The one kept in a step, unless it isn't what it should be.
    fn kept(v: Option<&Value>) -> Option<Self> {
        let usable = |p: &DVec3| p.is_finite() && p.abs().max_element() < 1e9;
        parsed::<Self>(v).filter(|side| side.ends.iter().all(usable) && side.ends[0].distance(side.ends[1]) >= 1e-6)
    }

    /// `now`, as the edge is this time, with its ends in the order of the `recorded` shape.
    fn in_order(kept: Option<&Value>, now: EdgeShape, recorded: EdgeShape) -> EdgeShape {
        match Self::kept(kept) {
            Some(side) if turned_as(side.on, recorded) != side.on => turned_round(now),
            Some(_) => now,
            None => turned_as(now, recorded),
        }
    }

    /// Whether the kernel has turned the edge round since, from what it was to what it is `now`. (`now.on` isn't looked at.)
    /// `rim` when it's a circle or an arc.
    ///
    /// A flat face beside it turns with its body, so by that, whatever its length and how far it leans or turned:
    /// - it points less than a quarter turn away: not turned round, even when its corner was pushed in;
    /// - further, still the same way along the face, and the same number: the body was turned, not the edge;
    /// - further, still the same way along it, and another number: another edge in its place, `None`;
    /// - further, and the other way along it: turned round.
    ///
    /// Without one, going by the kernel, which keeps a turned body's numbers and which way its edges run:
    /// - the same number, and less than a quarter turn away: not turned round;
    /// - the same number, and a rim as long and not exactly opposite: not turned round (a straight edge that leans isn't
    ///   exactly opposite either when its body is extruded the other way);
    /// - another number, and the same direction: not turned round;
    /// - else there's no telling, `None`.
    fn turned_round(&self, now: &Self, rim: bool) -> Option<bool> {
        let ([a, b], [p, q]) = (self.ends, now.ends);
        let cos = (b - a).normalize_or_zero().dot((q - p).normalize_or_zero());
        if let (Some(was), Some(is)) = (self.with_faces, now.with_faces) {
            return (cos >= 0.0 || was != is || now.edge == self.edge).then_some(cos < 0.0 && was != is);
        }
        let as_long = (a.distance(b) - p.distance(q)).abs() < 1e-5;
        let kept = if now.edge == self.edge { cos >= 0.0 || (rim && as_long && cos > -1.0 + 1e-9) } else { cos > 1.0 - 1e-6 };
        kept.then_some(false)
    }
}

/// Whether an edge from `a` to `b` runs the way that the flat faces beside it, as `refs` has them, give it. A straight one:
/// square to both, or with one, square to its normal and to the way from the edge to the face's center. (Two are asked
/// first: a face that bends around the edge can have its center on the other side.) Any other: along the normal of the one
/// it lies in, which its axis is. `None` when they don't tell.
fn runs_with_faces(refs: &[TopoRef], key: (ItemId, u32), curve: &EdgeCurve, [a, b]: [DVec3; 2]) -> Option<bool> {
    let edge = refs.iter().find(|r| r.edge && r.sides.is_some() && (r.body, r.index) == key)?;
    let mut flat = edge.sides.iter().flat_map(|s| &s.faces).filter(|f| f.kind == "plane");
    let face = flat.next()?;
    let normal = DVec3::from(face.dir?);
    let way = match flat.next() {
        _ if axis(curve).is_some() => normal,
        Some(other) => normal.cross(DVec3::from(other.dir?)),
        None => normal.cross(DVec3::from(face.center) - DVec3::from(edge.center)),
    };
    let along = way.dot((b - a).normalize_or_zero());
    (along.abs() > 1e-6).then_some(along > 0.0)
}

/// Two points in space that tell which way an edge's line on a sketch runs: the ends of a straight one, and two on the
/// axis of a round or free-form one, open or closed.
fn ends_in_space(curve: &EdgeCurve) -> Option<[DVec3; 2]> {
    let ends = match (axis(curve), curve) {
        (Some((center, normal, size)), _) => [center - normal * size, center + normal * size],
        (None, EdgeCurve::Line { a, b }) => [*a, *b],
        (None, EdgeCurve::Other { points }) => [*points.first()?, *points.last()?],
        (None, _) => return None,
    };
    (ends[0].distance(ends[1]) >= 1e-6).then_some(ends)
}

/// Has a recorded constraint to a body's side, or a linked `project`, keep where the side is now. Which end is which shows
/// in space and from one rebuild to the next, not on a sketch that can turn too, nor over all that the side turned since
/// the step was made. The link lets go when it doesn't show.
pub(crate) fn follow_side(s: &mut Session, e: &mut LogEntry) {
    if !matches!(e.command.as_str(), "constrain" | "project") || !(e.params["line"].is_u64() || e.params["kind"] == "angle") {
        return;
    }
    let Some((body, edge, shape)) = recorded_edge(e.params.get("holds")) else { return };
    let Some(b) = s.doc.body(body).filter(|_| !s.lost_links.contains(&(body, edge))) else { return };
    let curve = |edge| s.kernel.edge_curve(&b.shape, edge).ok();
    let Some(now) = curve(edge) else { return };
    let Some(ends) = ends_in_space(&now) else {
        s.lost_links.insert((body, edge));
        return;
    };
    let with_faces = runs_with_faces(&e.refs, (body, edge), &now, ends);
    let kept = SideAt::kept(e.params.get("side"));
    let next = match &kept {
        Some(last) => {
            // The old number can still be an edge between the same faces: the body may have been turned and that be the one.
            let rival = last.edge != edge
                && refs::beside(b, last.edge).is_some_and(|f| Some(f) == refs::beside(b, edge))
                && curve(last.edge)
                    .and_then(|c| ends_in_space(&c))
                    .is_some_and(|[p, q]| (p.distance(q) - last.ends[0].distance(last.ends[1])).abs() < 1e-5);
            let next = SideAt { edge, ends, with_faces, on: last.on };
            let back = if rival { None } else { last.turned_round(&next, round(&now).is_some()) };
            back.map(|back| if back { SideAt { on: turned_round(last.on), ..next } } else { next })
        }
        // A step without it: by how it looks on the sketch.
        None => {
            let sketch = e.params["sketch"].as_u64().map(ItemId).or(e.active_sketch).and_then(|id| s.doc.sketch(id));
            let Some(on) = sketch.and_then(|sk| projected_edge(s, b, edge, &sk.plane)) else { return };
            Some(SideAt { edge, ends, with_faces, on: turned_as(shape, on) })
        }
    };
    let Some(next) = next else {
        s.lost_links.insert((body, edge));
        return;
    };
    if kept.as_ref() != Some(&next)
        && let Some(params) = e.params.as_object_mut()
    {
        params.insert("side".into(), json!(next));
    }
}

/// A crossing that a recorded step holds a point on: its body and edge, and its place in nanometres on the sketch as the
/// step has it (see [`Element::BodyPoint`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct HeldPoint {
    body: ItemId,
    edge: u32,
    u: i64,
    v: i64,
}

/// Where a rebuild last found a crossing that a recorded step holds a point on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PointAt {
    /// Its body and edge, renumbered with the step's `holds` (see [`refs::remap`]).
    body: ItemId,
    edge: u32,
    /// Its place as the step has it, in nanometres on the sketch.
    u: i64,
    v: i64,
    /// Where it is in space.
    at: DVec3,
    /// Where its edge is in space then (see [`anchor`]).
    from: DVec3,
}

/// The crossings that recorded `holds` (constraints or elements) hold points on.
fn held_crossings(holds: Option<&Value>) -> Vec<HeldPoint> {
    fn walk(v: &Value, out: &mut Vec<HeldPoint>) {
        match v {
            Value::Object(m) if m.get("kind").is_some_and(|k| k == "body_point") => {
                if let Some(Element::BodyPoint { body, edge, at: BodySpot::Crossing, u, v }) = parsed(Some(v)) {
                    out.push(HeldPoint { body, edge, u, v });
                }
            }
            Value::Object(m) => m.values().for_each(|c| walk(c, out)),
            Value::Array(list) => list.iter().for_each(|c| walk(c, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    if let Some(holds) = holds {
        walk(holds, &mut out);
    }
    out
}

/// A point that tells where an edge is, so that a crossing can keep its place along it: a straight edge's middle, a round
/// one's center, the middle of a free-form one's samples.
fn anchor(curve: &EdgeCurve) -> Option<DVec3> {
    match curve {
        EdgeCurve::Line { a, b } => Some((*a + *b) / 2.0),
        EdgeCurve::Circle { .. } | EdgeCurve::Arc { .. } => round(curve).map(|(center, ..)| center),
        EdgeCurve::Other { points } => (!points.is_empty()).then(|| points.iter().sum::<DVec3>() / points.len() as f64),
    }
}

/// The plane of the sketch a recorded step works in.
fn step_plane(s: &Session, params: &Value, active: Option<ItemId>) -> Option<SketchPlane> {
    let id = params["sketch"].as_u64().map(ItemId).or(active)?;
    Some(s.doc.sketch(id)?.plane)
}

/// Has the step being logged (`logged`) keep where the crossings it holds points on are in space, with `bodies` as they
/// are at its sketch's step (see [`follow_points`]).
pub(crate) fn record_points(s: &Session, bodies: &[Body], logged: &mut Value) {
    let Some(params) = logged.as_object_mut() else { return };
    params.remove("crossings");
    let Some(plane) = step_plane(s, logged, s.active_sketch) else { return };
    let points: Vec<PointAt> = held_crossings(logged.get("holds"))
        .into_iter()
        .filter_map(|h| {
            let b = bodies.iter().find(|b| b.id == h.body)?;
            let from = anchor(&s.kernel.edge_curve(&b.shape, h.edge).ok()?)?;
            Some(PointAt { body: h.body, edge: h.edge, u: h.u, v: h.v, at: plane.to_world(spot(h.u, h.v)), from })
        })
        .collect();
    if let Some(params) = logged.as_object_mut().filter(|_| !points.is_empty()) {
        params.insert("crossings".into(), json!(points));
    }
}

/// Finds again the crossings that a recorded step holds points on, for [`now`]: of where the plane cuts the edge now, the
/// place that lies from the edge as the last one did, so a point stays on its side of a round edge. Each is kept for the
/// next rebuild.
pub(crate) fn follow_points(s: &mut Session, e: &mut LogEntry) {
    s.crossings_now.clear();
    let Some(was) = parsed::<Vec<PointAt>>(e.params.get("crossings")) else { return };
    let mut kept = was.clone();
    let Some(plane) = step_plane(s, &e.params, e.active_sketch) else { return };
    for held in held_crossings(e.params.get("holds")) {
        let Some(last) = kept.iter_mut().find(|k| HeldPoint { body: k.body, edge: k.edge, u: k.u, v: k.v } == held) else { continue };
        let usable = |p: &DVec3| p.is_finite() && p.abs().max_element() < 1e9;
        let b = s.doc.body(held.body).filter(|_| !s.lost_links.contains(&(held.body, held.edge)));
        let from = b.and_then(|b| anchor(&s.kernel.edge_curve(&b.shape, held.edge).ok()?)).filter(usable);
        let now = b.zip(from).filter(|_| usable(&last.at) && usable(&last.from)).and_then(|(b, from)| {
            let was = last.at - last.from;
            let found = crossings_at(s, b, held.edge, &plane);
            let at = found.map(|at| plane.to_world(at)).min_by(|p, q| (*p - from - was).length().total_cmp(&(*q - from - was).length()))?;
            Some((at, from))
        });
        if let Some((at, from)) = now {
            (last.at, last.from) = (at, from);
        }
        s.crossings_now.push((held, now.map(|(at, _)| at)));
    }
    if kept != was
        && let Some(params) = e.params.as_object_mut()
    {
        params.insert("crossings".into(), json!(kept));
    }
}

/// A recorded angle's side and `line` as they were once it was set, and the side as it is now, its ends in the same order.
pub(crate) fn angle_left(s: &Session, p: &Params, sketch: ItemId, side_now: Element, line: Element) -> Option<[(DVec2, DVec2); 3]> {
    let holds: Vec<Element> = parsed(p.raw("holds").filter(|_| s.replaying))?;
    let side @ Element::BodyEdge { shape, .. } = holds.into_iter().find(|e| e.on_body())? else { return None };
    let to: Vec<(u32, SketchEntity)> = parsed(p.raw("to")).unwrap_or_default();
    let left = to.into_iter().find(|(k, _)| *k == line.entity()).map(|(_, e)| vec![e]);
    let entities = &s.doc.sketch(sketch)?.entities;
    // (One that didn't move isn't in there.)
    let line = left.and_then(|e| segment_of(&e, line.with_entity(0))).or_else(|| segment_of(entities, line))?;
    let now = match side_now {
        Element::BodyEdge { body, edge, shape: now } => {
            Element::BodyEdge { body, edge, shape: SideAt::in_order(p.raw("side"), now, shape) }
        }
        // (A linked line's ends are in order already.)
        _ => side_now,
    };
    Some([segment_of(entities, side)?, line, segment_of(entities, now)?])
}

/// Whether the end of a line or arc is held in place or on something: a curve, a body, the origin or a point lock.
pub(crate) fn is_held(sk: &Sketch, entity: u32, index: u32) -> bool {
    let joint = joint(&sk.entities, [entity, index]);
    !holds_at(&sk.entities, &sk.constraints, entity, index).is_empty()
        || locked_at(&sk.entities, &sk.constraints, Element::Point { entity, index }).is_some()
        || sk.constraints.iter().any(|c| on_origin(c, &joint))
}

/// The sketch's linked lines, by number, and the edges they are held on.
fn linked_sides(sk: &Sketch) -> impl Iterator<Item = (u32, Element)> + '_ {
    sk.constraints.iter().filter_map(|c| match *c {
        Constraint::Projected { a: Element::Segment { entity, .. }, b } => Some((entity, b)),
        _ => None,
    })
}

/// Whether the body has the edge and it doesn't lie on the sketch's plane.
pub(crate) fn off_plane(s: &Session, sketch: ItemId, body: ItemId, edge: u32) -> bool {
    let (Some(sk), Some(b)) = (s.doc.sketch(sketch), s.doc.body(body)) else { return false };
    b.mesh.edges.iter().zip(&b.mesh.edge_ids).any(|(line, e)| *e == edge && !sk.plane.contains_mesh_edge(line))
}

/// Whether two edges are the same curve in space, whichever way they run.
fn same_curve(a: &EdgeCurve, b: &EdgeCurve) -> bool {
    let marks = |c: &EdgeCurve| match *c {
        EdgeCurve::Line { a, b } => vec![a, b],
        EdgeCurve::Circle { center, normal, radius } => {
            let up = normal.normalize_or_zero() * radius;
            vec![center - up, center, center + up]
        }
        EdgeCurve::Arc { a, mid, b } => vec![a, mid, b],
        EdgeCurve::Other { ref points } => points.clone(),
    };
    let (p, q) = (marks(a), marks(b));
    let near = |(p, q): (&DVec3, &DVec3)| p.distance(*q) < 1e-5;
    std::mem::discriminant(a) == std::mem::discriminant(b)
        && p.len() == q.len()
        && (p.iter().zip(&q).all(near) || p.iter().zip(q.iter().rev()).all(near))
}

/// The line that the body's edge shown as `edge` makes in the sketch, with the edge's number at the sketch's step.
fn side_at_step(s: &Session, sketch: ItemId, body: ItemId, edge: u32) -> Option<Element> {
    let plane = s.doc.sketch(sketch)?.plane;
    let bodies = s.bodies_at_sketch()?;
    let b = bodies.iter().find(|b| b.id == body)?;
    let edge = if s.editing_past() {
        // By the whole curve in space: on the plane, edges behind each other look the same.
        let shown = s.doc.body(body)?;
        let curve = s.kernel.edge_curve(&shown.shape, edge).ok()?;
        let at = shown.mesh.edge_ids.iter().position(|e| *e == edge)?;
        let start = DVec3::from(shown.mesh.edges.get(at)?.first()?.map(f64::from));
        let mut same = b
            .mesh
            .edges
            .iter()
            .zip(&b.mesh.edge_ids)
            .filter(|(line, e)| {
                close(line, (start, reach(start))) && s.kernel.edge_curve(&b.shape, **e).is_ok_and(|past| same_curve(&past, &curve))
            })
            .map(|(_, e)| *e);
        let found = same.next()?;
        if same.next().is_some() {
            return None;
        }
        found
    } else {
        edge
    };
    refs::beside(b, edge)?;
    Some(Element::BodyEdge { body, edge, shape: projected_edge(s, b, edge, &plane)? })
}

/// The sketch's linked line on a body's side, made if there is none. Of several, the one that `a` has a constraint to.
/// A replay gives it the number it had (`line`), as a plain line where it was recorded when the side is gone.
pub(crate) fn linked_line(s: &mut Session, p: &Params, sketch: ItemId, body: ItemId, edge: u32, a: Option<Element>) -> Result<u32> {
    let no_sketch = || EngineError::BadParams(format!("no sketch {}", sketch.0));
    let refuse = || EngineError::NotAvailable("pick a straight body edge".into());
    let sk = s.doc.sketch(sketch).ok_or_else(no_sketch)?;
    let (side, drawn) = if s.replaying {
        let on_edge = |el: &Element| matches!(*el, Element::BodyEdge { body: b, edge: e, .. } if (b, e) == (body, edge));
        let recorded = parsed::<Vec<Element>>(p.raw("holds")).and_then(|els| els.into_iter().find(on_edge));
        let Some(Element::BodyEdge { shape: was, .. }) = recorded else { return Err(refuse()) };
        let gone = s.links_off || s.lost_links.contains(&(body, edge));
        let kept = p.raw("side");
        let now = s
            .doc
            .body(body)
            .filter(|_| !gone)
            .and_then(|b| projected_edge(s, b, edge, &sk.plane))
            .map(|now| SideAt::in_order(kept, now, was));
        (now.map(|shape| Element::BodyEdge { body, edge, shape }), now.unwrap_or(was).entity())
    } else {
        let side = side_at_step(s, sketch, body, edge).ok_or_else(refuse)?;
        let Element::BodyEdge { shape, .. } = side else { return Err(refuse()) };
        (Some(side), shape.entity())
    };
    // A replay goes by the number alone: two edges that are one now keep a line each, and one whose side is gone, or that
    // let go, is there as a plain one.
    let there = |n: &u32| matches!(sk.entities.get(*n as usize), Some(SketchEntity::Line { .. }));
    let known = if s.replaying {
        parsed::<u32>(p.raw("line")).filter(there)
    } else {
        let on_side = || linked_sides(sk).filter(|(_, on)| side.is_some_and(|side| same_edge(on, &side))).map(|(line, _)| line);
        let holds_a = |c: &Constraint| a.is_some_and(|a| c.elements().contains(&a));
        let has_a = |line: &u32| sk.constraints.iter().any(|c| holds_a(c) && c.entities().contains(line));
        on_side().find(has_a).or_else(|| on_side().next())
    };
    if let Some(line) = known {
        return Ok(line);
    }
    let line = u32::try_from(sk.entities.len()).ok().filter(|n| *n < 100_000);
    let line = line.ok_or_else(|| EngineError::BadParams("sketch is full".into()))?;
    let sk = s.doc.sketch_mut(sketch).ok_or_else(no_sketch)?;
    sk.entities.push(drawn);
    if let Some(b) = side {
        sk.constraints.push(Constraint::Projected { a: Element::Segment { entity: line, index: 0 }, b });
    }
    sk.visible = true;
    s.appended = Some(sketch);
    Ok(line)
}

/// The line `now`, its ends in the order that points the way `was` does: what is joined to them stays on the right one.
fn turned_as(now: EdgeShape, was: EdgeShape) -> EdgeShape {
    match (was.entity(), now.entity()) {
        (SketchEntity::Line { a: p, b: q }, SketchEntity::Line { a, b }) if (b - a).dot(q - p) < 0.0 => turned_round(now),
        _ => now,
    }
}

/// The same line from its other end.
fn turned_round(line: EdgeShape) -> EdgeShape {
    if let EdgeShape::Line([ax, ay, bx, by]) = line { EdgeShape::Line([bx, by, ax, ay]) } else { line }
}

/// Whether two elements are the same edge of a body, whatever shape it has.
fn same_edge(a: &Element, b: &Element) -> bool {
    matches!((a, b), (Element::BodyEdge { body, edge, .. }, Element::BodyEdge { body: b, edge: e, .. }) if (body, edge) == (b, e))
}

/// Has a replay make the linked line of a recorded constraint before the constraint itself, so that it stays when the
/// constraint doesn't fit any more.
pub(crate) fn line_again(s: &mut Session, p: &Params, sketch: ItemId) -> Result<()> {
    if s.replaying && p.has("line") {
        let holds: Vec<Element> = p.parse("holds")?;
        let on = holds.iter().find_map(|el| if let Element::BodyEdge { body, edge, .. } = *el { Some((body, edge)) } else { None });
        if let Some((body, edge)) = on {
            linked_line(s, p, sketch, body, edge, None)?;
        }
    }
    Ok(())
}

/// A constraint to a linked line that a replay left out because it doesn't fit any more.
#[derive(Clone)]
pub(crate) struct LeftOut {
    /// `None` when it couldn't be read at all.
    constraint: Option<Constraint>,
    pub(crate) why: String,
}

/// What a replayed constraint came to, `was` being the sketch before it. One to a linked line that doesn't fit is left out
/// and reported, and the line keeps its side. One that fits settles the same one left out before.
pub(crate) fn settled(s: &mut Session, p: &Params, was: Sketch, added: Result<Value>) -> Result<Value> {
    let constraint = s.adding.take();
    let to_linked = || constraint.as_ref().is_some_and(|c| !c.entities().is_disjoint(&projected_lines(&was.constraints)));
    if added.is_err() && !p.has("line") && !to_linked() {
        return added;
    }
    if let Some(c) = &constraint {
        settle(s, was.id, c);
    }
    added.or_else(|e| {
        s.left_out.push(LeftOut { constraint, why: e.to_string() });
        if let Some(sk) = s.doc.sketch_mut(was.id) {
            *sk = was;
        }
        Ok(json!({}))
    })
}

/// Forgets that `c` was left out: it was typed anew or deleted.
pub(crate) fn settle(s: &mut Session, sketch: ItemId, c: &Constraint) {
    let Some(sk) = s.doc.sketch(sketch) else { return };
    // (A side can have several lines, when edges became one.)
    let side = |el: &Element| linked_sides(sk).find(|(line, _)| matches!(el, Element::Segment { entity, .. } if entity == line));
    let same = |x: &Element, y: &Element| x == y || side(x).zip(side(y)).is_some_and(|((_, x), (_, y))| same_edge(&x, &y));
    let same_dimension = |o: &Constraint| match (&o.elements()[..], &c.elements()[..]) {
        ([a, b], [x, y]) => {
            std::mem::discriminant(o) == std::mem::discriminant(c) && ((same(a, x) && same(b, y)) || (same(a, y) && same(b, x)))
        }
        _ => false,
    };
    s.left_out.retain(|l| !l.constraint.as_ref().is_some_and(same_dimension));
}

/// The constraints left out, after curves got new numbers: those of a curve that is gone go too.
pub(crate) fn renumber(left_out: &mut Vec<LeftOut>, now: impl Fn(&Constraint) -> Option<Constraint>) {
    left_out.retain_mut(|l| {
        let Some(c) = &l.constraint else { return true };
        l.constraint = now(c);
        l.constraint.is_some()
    });
}

/// The curves with an arc moved over as it is, and the ends joined to it, so that its center `a` is `value` from the line
/// `side`, on the side of it where it is. `None` for another point, or when a locked curve would have to come along.
pub(crate) fn arc_moved(sk: &Sketch, a: Element, side: (DVec2, DVec2), value: f64) -> Option<Vec<SketchEntity>> {
    let Element::Point { entity, index: 2 } = a else { return None };
    let SketchEntity::Arc { a: start, mid, b: end } = *sk.entities.get(entity as usize)? else { return None };
    let across = (side.1 - side.0).try_normalize()?.perp();
    let gap = (circle_through(start, mid, end)?.0 - side.0).dot(across);
    let by = across * (value.copysign(gap) - gap);
    let mut entities = sk.entities.clone();
    for (index, at) in [(0, start), (1, end)] {
        entities = with_joint(&entities, &joint(&sk.entities, [entity, index]), at + by);
    }
    *entities.get_mut(entity as usize)? = SketchEntity::Arc { a: start + by, mid: mid + by, b: end + by };
    let locked = |c: &Constraint| matches!(c, Constraint::Lock { entity: k } if entities.get(*k as usize) != sk.entities.get(*k as usize));
    (!sk.constraints.iter().any(locked)).then_some(entities)
}

/// The corner or else the middle among the edges of body `body` that the point touches.
fn key_point_on(body: ItemId, touching: &[(u32, EdgeShape, DVec2)], a: Element, at: DVec2, reach: f64) -> Option<(Constraint, DVec2)> {
    for (i, (first, shape, _)) in touching.iter().enumerate() {
        let Some(corner) = ends(shape).into_iter().find(|p| p.distance(at) <= reach) else { continue };
        let second = touching[i + 1..].iter().find(|(_, other, _)| ends(other).iter().any(|p| p.distance(corner) <= reach));
        let (Some((second, ..)), Some(Element::Origin { u, v })) = (second, Element::origin_at(corner)) else { continue };
        let edges = [*first.min(second), *first.max(second)];
        // `u` and `v` are the corner in nanometres, as `Element::BodyCorner` keeps it.
        return Some((Constraint::Coincident { a, b: Element::BodyCorner { body, edges, u, v } }, spot(u, v)));
    }
    let (edge, shape, _) = touching.iter().find(|(_, shape, _)| shape.middle().is_some_and(|m| m.distance(at) <= reach))?;
    Some((Constraint::Midpoint { a, b: Element::BodyEdge { body, edge: *edge, shape: *shape } }, shape.middle()?))
}

/// The point held anywhere along the first of the edges of body `body` that it touches.
fn along(body: ItemId, touching: &[(u32, EdgeShape, DVec2)], a: Element) -> Option<(Constraint, DVec2)> {
    let (edge, shape, nearest) = touching.first()?;
    Some((Constraint::Coincident { a, b: Element::BodyEdge { body, edge: *edge, shape: *shape } }, *nearest))
}

/// The point of a line, circle or arc nearest to `p`.
fn nearest_on(e: &SketchEntity, p: DVec2) -> Option<DVec2> {
    match *e {
        SketchEntity::Line { a, b } => {
            let d = b - a;
            Some(a + d * ((p - a).dot(d) / d.length_squared()).clamp(0.0, 1.0))
        }
        SketchEntity::Circle { center, radius } => Some(center + (p - center).try_normalize()? * radius),
        SketchEntity::Arc { a, mid, b } => {
            let (center, radius) = shapecraft_doc::circle_through(a, mid, b)?;
            let q = center + (p - center).try_normalize()? * radius;
            // On the arc when on the side of the chord that the arc is on.
            let side = |x: DVec2| (b - a).perp_dot(x - a);
            if side(q) * side(mid) >= 0.0 {
                Some(q)
            } else if p.distance(a) < p.distance(b) {
                Some(a)
            } else {
                Some(b)
            }
        }
        _ => None,
    }
}

/// Whether a line or arc has a length, and an arc a circle.
pub(crate) fn sound(e: &SketchEntity) -> bool {
    match *e {
        SketchEntity::Line { a, b } => a.distance(b) >= 1e-9,
        SketchEntity::Arc { a, mid, b } => a.distance(b) >= 1e-9 && circle_through(a, mid, b).is_some(),
        _ => true,
    }
}

/// The parameters that only a replay uses (see [`record`] and [`record_points`]).
const KEYS: [&str; 4] = ["entity", "holds", "joins", "crossings"];

/// Has the History keep what the line or arc just drawn is held on, in a sketch with links: its number, its constraints
/// (those from index `before` on) and the curves' points its ends were drawn onto.
pub(crate) fn record(s: &mut Session, p: &Value, sketch: ItemId, entity: u32, before: usize) {
    let Some(sk) = s.doc.sketch(sketch).filter(|_| !s.replaying) else { return };
    let (Some(drawn), Some(earlier)) = (sk.entities.get(entity as usize), sk.entities.get(..entity as usize)) else { return };
    if !has_links(s, sketch) {
        return;
    }
    let joins: Vec<[u32; 3]> = (0..2)
        .zip(points(drawn))
        .filter_map(|(end, at)| match lies_on(earlier, usize::MAX, at)? {
            Element::Point { entity, index } => Some([end, entity, index]),
            _ => None,
        })
        .collect();
    let holds = sk.constraints.get(before..).unwrap_or_default();
    let mut params = p.clone();
    let Some(params_map) = params.as_object_mut() else { return };
    params_map.insert("entity".into(), json!(entity));
    params_map.insert("holds".into(), json!(holds));
    params_map.insert("joins".into(), json!(joins));
    s.log_params = Some(params);
}

/// Has the History keep a live call's params without the `keys` that only a replay uses, and with the `new` ones.
fn log(s: &mut Session, p: &Params, keys: &[&str], new: Map<String, Value>) {
    let Some(given) = p.all().as_object() else { return };
    if new.is_empty() && !keys.iter().any(|k| given.contains_key(*k)) {
        return;
    }
    let mut params = given.clone();
    params.retain(|k, _| !keys.contains(&k.as_str()));
    params.extend(new);
    s.log_params = Some(Value::Object(params));
}

/// What [`record`] kept about the curve being drawn again, if it fits the sketch as it is now: the curve gets the same
/// number and its constraints point at curves that are there. A live call ignores the keys, and they aren't logged.
pub(crate) fn recorded(s: &mut Session, p: &Params, sketch: ItemId, drawn: &SketchEntity) -> Option<(Vec<Constraint>, Vec<[u32; 3]>)> {
    let [entity, holds, joins, _] = KEYS.map(|k| p.raw(k));
    if !s.replaying {
        log(s, p, &KEYS, Map::new());
        return None;
    }
    if s.links_off {
        return None;
    }
    let holds: Vec<Constraint> = serde_json::from_value(holds?.clone()).ok()?;
    let joins: Vec<[u32; 3]> = serde_json::from_value(joins?.clone()).ok()?;
    let mut entities = s.doc.sketch(sketch)?.entities.clone();
    let new = u32::try_from(entities.len()).ok().filter(|n| entity.and_then(Value::as_u64) == Some(u64::from(*n)))?;
    entities.push(drawn.clone());
    let fits = |c: &Constraint| {
        let on = c.entities();
        on.contains(&new) && on.iter().all(|e| *e <= new) && residuals(&entities, c).is_some()
    };
    let there =
        |[end, e, index]: &[u32; 3]| *end < 2 && *e < new && entities.get(*e as usize).is_some_and(|e| (*index as usize) < points(e).len());
    (holds.iter().all(fits) && joins.iter().all(there)).then_some((holds, joins))
}

/// What the recorded element `el` is now: a body's edge, a point of one or a face's middle, or the origin, where it lies in
/// the sketch as the model is at this point of the replay. `None` when the link has to let go.
pub(crate) fn now(s: &Session, sketch: ItemId, el: Element) -> Option<Element> {
    let plane = s.doc.sketch(sketch)?.plane;
    let shape = |body, edge| {
        if s.lost_links.contains(&(body, edge)) {
            return None;
        }
        EdgeShape::of(body_edge_entities(s, sketch, &[(body, edge)]).ok()?.first()?)
    };
    match el {
        Element::Origin { .. } => Element::origin_at(plane.to_local(DVec3::ZERO)),
        Element::BodyEdge { body, edge, .. } => Some(Element::BodyEdge { body, edge, shape: shape(body, edge)? }),
        Element::BodyCorner { body, edges, u, v } => {
            let (first, second) = (ends(&shape(body, edges[0])?), ends(&shape(body, edges[1])?));
            let shared = |p: &DVec2| second.iter().any(|q| q.distance(*p) <= reach(plane.to_world(*p)));
            let corners: Vec<DVec2> = first.into_iter().filter(shared).collect();
            let looped = edges.iter().all(|e| s.looped_links.contains(&(body, *e)));
            let corner = match corners[..] {
                [corner] if !looped => corner,
                // Edges that meet at both ends, or did (a half disc's): nothing tells which one it was, so only one still
                // in place will do.
                _ => corners.into_iter().find(|p| p.distance(spot(u, v)) < 1e-5)?,
            };
            let Some(Element::Origin { u, v }) = Element::origin_at(corner) else { return None };
            Some(Element::BodyCorner { body, edges, u, v })
        }
        Element::BodyPoint { body, edge, at, u, v } => {
            if s.lost_links.contains(&(body, edge)) {
                return None;
            }
            let b = s.doc.body(body)?;
            let p = match at {
                BodySpot::Center => {
                    let (center, normal, _) = round(&s.kernel.edge_curve(&b.shape, edge).ok()?)?;
                    let n = plane.normal();
                    let on = normal.cross(n).length() < 1e-6 && (center - plane.origin).dot(n).abs() < reach(center);
                    plane.to_local(on.then_some(center)?)
                }
                BodySpot::Crossing => match s.crossings_now.iter().find(|(held, _)| *held == HeldPoint { body, edge, u, v }) {
                    Some((_, now)) => plane.to_local((*now)?),
                    // A step recorded without where its crossings were: the one nearest its place.
                    None => crossings_at(s, b, edge, &plane).min_by(|p, q| p.distance(spot(u, v)).total_cmp(&q.distance(spot(u, v))))?,
                },
            };
            let Some(Element::Origin { u, v }) = Element::origin_at(p) else { return None };
            Some(Element::BodyPoint { body, edge, at, u, v })
        }
        Element::BodyFace { body, face, .. } => {
            if s.lost_faces.contains(&(body, face)) {
                return None;
            }
            let p = face_center_on(s.doc.body(body)?, face, &plane)?;
            let Some(Element::Origin { u, v }) = Element::origin_at(p) else { return None };
            Some(Element::BodyFace { body, face, u, v })
        }
        Element::Point { .. } | Element::Segment { .. } | Element::Curve { .. } | Element::Center { .. } => Some(el),
    }
}

/// The line or arc with its ends at `a` and `b`; an arc's middle point turns, grows and moves with them.
fn with_ends(e: &SketchEntity, [p, q]: [DVec2; 2]) -> SketchEntity {
    match *e {
        SketchEntity::Arc { a, mid, b } => {
            // The turn and growth as one complex number, the new chord over the old one.
            let (old, new) = (b - a, q - p);
            // (One that was folded up tells no turn.)
            let turn = if old.length() > 1e-6 { DVec2::new(old.dot(new), old.perp_dot(new)) / old.length_squared() } else { DVec2::X };
            SketchEntity::Arc { a: p, mid: p + turn.rotate(mid - a), b: q }
        }
        _ => SketchEntity::Line { a: p, b: q },
    }
}

/// The end of curve `entity` that a constraint holds on the origin or a body, and which of the two.
fn held_end(c: &Constraint, entity: u32) -> Option<(usize, Element)> {
    match *c {
        Constraint::Coincident { a: Element::Point { entity: e, index }, b }
        | Constraint::Midpoint { a: Element::Point { entity: e, index }, b }
            if e == entity && index < 2 && b.is_fixed() =>
        {
            Some((index as usize, b))
        }
        _ => None,
    }
}

/// Where a recorded line or arc goes in a replay.
struct Placed {
    /// As it was drawn.
    was: SketchEntity,
    /// With its ends where the edges and points they were drawn onto are now.
    moved: SketchEntity,
    /// Its constraints as they are now, without the links that let go.
    holds: Vec<Constraint>,
}

/// Places the recorded curve `drawn`, which gets number `entity`.
fn place(s: &Session, sketch: ItemId, entity: u32, drawn: SketchEntity, holds: &[Constraint], joins: &[[u32; 3]]) -> Option<Placed> {
    // A linked end was put exactly where its link has it.
    let mut was = drawn;
    for c in holds {
        if let Some((end, b)) = held_end(c, entity)
            && let Some(to) = points(&was).get(end).and_then(|p| placed(c, *p, b))
        {
            was = with_point(&was, end, to).unwrap_or(was);
        }
    }
    let [a, b, ..] = points(&was)[..] else { return None };
    let (from, mut to) = ([a, b], [a, b]);
    let mut kept = Vec::new();
    for c in holds {
        let els: Option<Vec<Element>> = c.elements().into_iter().map(|el| now(s, sketch, el)).collect();
        let Some(c_now) = els.and_then(|els| c.with_elements(&els)) else { continue };
        if let Some((end, b)) = held_end(&c_now, entity) {
            let at = match b {
                Element::Origin { u, v } => Some(spot(u, v)),
                _ => placed(c, from[end], b),
            };
            let Some(at) = at else { continue };
            to[end] = at;
        }
        kept.push(c_now);
    }
    let entities = &s.doc.sketch(sketch)?.entities;
    for &[end, e, index] in joins {
        if let (Some(to), Some(e)) = (to.get_mut(end as usize), entities.get(e as usize)) {
            *to = points(e).get(index as usize).copied().unwrap_or(*to);
        }
    }
    let moved = with_ends(&was, to);
    Some(Placed { was, moved, holds: kept })
}

/// The sketch's curves with the placed one added and moved as little as its constraints need. `None` when they can't
/// all hold.
fn fitted(sk: &Sketch, entity: u32, at: &Placed) -> Option<Vec<SketchEntity>> {
    let entities: Vec<SketchEntity> = sk.entities.iter().chain([&at.moved]).cloned().collect();
    let size = entities.iter().flat_map(points).fold(1.0f64, |m, p| m.max(p.length()));
    if !sound(&at.moved) {
        return None;
    }
    // Where it was drawn it only has to hold as well as it did then: nothing solves what's drawn.
    if error(&entities, &at.holds) <= size * if at.moved == at.was { 1e-7 } else { 1e-9 } {
        return Some(entities);
    }
    let all: Vec<Constraint> = sk.constraints.iter().chain(&at.holds).cloned().collect();
    let earlier: BTreeSet<u32> = (0..entity).collect();
    // A linked end may slide along its edge, but first it's held where it was placed and the rest of the curve follows.
    let with_ends_held = || {
        let mut held = all.clone();
        for (end, _) in at.holds.iter().filter_map(|c| held_end(c, entity)).filter(|(_, b)| b.on_body()) {
            let a = Element::Point { entity, index: end as u32 };
            held.push(Constraint::Coincident { a, b: Element::origin_at(*points(&at.moved).get(end)?)? });
        }
        solve(&entities, &held, &earlier)
    };
    with_ends_held()
        .or_else(|| solve(&entities, &all, &earlier))
        .or_else(|| solve(&entities, &all, &BTreeSet::new()))
        .filter(|es| es.last().is_some_and(sound))
}

/// Draws a recorded line or arc again: its ends go where the edges and points they were drawn onto are now. A link that
/// can't be sure of its edge lets go of its end, and all of them do when they can't hold together with the rest: an end
/// let go stays at its place in the sketch.
pub(crate) fn redraw(s: &mut Session, sketch: ItemId, drawn: SketchEntity, holds: &[Constraint], joins: &[[u32; 3]]) -> Result<Value> {
    let no_sketch = || EngineError::BadParams(format!("no sketch {}", sketch.0));
    let sk = s.doc.sketch(sketch).ok_or_else(no_sketch)?;
    let entity = u32::try_from(sk.entities.len()).ok().filter(|n| *n < 100_000);
    let entity = entity.ok_or_else(|| EngineError::BadParams("sketch is full".into()))?;
    let at =
        place(s, sketch, entity, drawn, holds, joins).ok_or_else(|| EngineError::BadParams("only lines and arcs have two ends".into()))?;
    let fitted = fitted(sk, entity, &at);
    let sk = s.doc.sketch_mut(sketch).ok_or_else(no_sketch)?;
    match fitted {
        Some(entities) => {
            sk.entities = entities;
            sk.constraints.extend(at.holds);
        }
        None => {
            sk.entities.push(at.was);
            // Of its other constraints, those that hold where it was drawn stay.
            let size = sk.entities.iter().flat_map(points).fold(1.0f64, |m, p| m.max(p.length()));
            let holds = |c: &Constraint| !c.on_body() && error(&sk.entities, std::slice::from_ref(c)) <= size * 1e-7;
            sk.constraints.extend(at.holds.into_iter().filter(holds));
        }
    }
    sk.visible = true;
    Ok(json!({ "sketch": sketch.0, "entity": entity }))
}

/// A recorded parameter, unless it isn't what it should be.
fn parsed<T: DeserializeOwned>(v: Option<&Value>) -> Option<T> {
    serde_json::from_value(v?.clone()).ok()
}

/// Whether the sketch has links to bodies, or had some that let go and may come back when an earlier step changes.
fn has_links(s: &Session, sketch: ItemId) -> bool {
    let recorded = || s.doc.history.iter().filter(|h| h.sketch == Some(sketch)).flat_map(|h| &h.entries);
    s.doc.sketch(sketch).is_some_and(|k| k.constraints.iter().any(Constraint::on_body))
        || recorded().any(|e| e.params.get("holds").is_some())
}

/// The point that a constraint holds on a body, and what on.
fn body_link(c: &Constraint) -> Option<([u32; 2], Element)> {
    match *c {
        Constraint::Coincident { a: Element::Point { entity, index }, b }
        | Constraint::Midpoint { a: Element::Point { entity, index }, b }
            if b.on_body() =>
        {
            Some(([entity, index], b))
        }
        _ => None,
    }
}

/// The curve with its point `index` at `to`; an arc's middle point follows its ends.
fn with_end(e: &SketchEntity, index: u32, to: DVec2) -> SketchEntity {
    match (e, index) {
        (SketchEntity::Arc { b, .. }, 0) => with_ends(e, [to, *b]),
        (SketchEntity::Arc { a, .. }, 1) => with_ends(e, [*a, to]),
        _ => with_point(e, index as usize, to).unwrap_or_else(|| e.clone()),
    }
}

/// The curve a recorded edit (`was` → `to`) makes of `now`: ends the edit left alone stay where they are now.
pub(crate) fn carried(was: &SketchEntity, to: &SketchEntity, now: &SketchEntity) -> SketchEntity {
    use SketchEntity::{Arc, Line};
    if !matches!((was, to, now), (Line { .. }, Line { .. }, Line { .. }) | (Arc { .. }, Arc { .. }, Arc { .. })) {
        return to.clone();
    }
    let (was, given, now) = (points(was), points(to), points(now));
    let mut ends = [given[0], given[1]];
    for (k, end) in ends.iter_mut().enumerate() {
        if was[k].distance(*end) < 1e-6 {
            *end = now[k];
        }
    }
    with_ends(to, ends)
}

/// How close two points of these curves are to be at one spot, as for the solver.
fn near(entities: &[SketchEntity]) -> f64 {
    // (Without the centers: a nearly straight arc's is far away.)
    entities.iter().flat_map(|e| points(e).into_iter().take(2)).fold(1.0f64, |m, p| m.max(p.length())) * 1e-7
}

/// The points at the spot of the end `hold`, itself among them. None when it isn't the end of a line or arc.
fn joint(entities: &[SketchEntity], [entity, index]: [u32; 2]) -> Vec<[u32; 2]> {
    let is_end = |e: &&SketchEntity| matches!(e, SketchEntity::Line { .. } | SketchEntity::Arc { .. }) && index < 2;
    let Some(spot) = entities.get(entity as usize).filter(is_end).and_then(|e| points(e).get(index as usize).copied()) else {
        return Vec::new();
    };
    let near = near(entities);
    let there = |(k, e): (u32, &SketchEntity)| {
        (0..).zip(points(e)).filter(|(_, p)| p.distance(spot) <= near).map(|(i, _)| [k, i]).collect::<Vec<_>>()
    };
    (0..).zip(entities).filter(|(_, e)| !matches!(e, SketchEntity::Text { .. })).flat_map(there).collect()
}

/// What the end `hold` links to where it was dropped with the rest of its `joint`, and exactly where that is. Nothing
/// when something holds it already, or when another curve is there.
fn dropped(s: &Session, sketch: ItemId, entities: &[SketchEntity], joint: &[[u32; 2]], hold: [u32; 2]) -> Option<(Constraint, DVec2)> {
    let sk = s.doc.sketch(sketch)?;
    let [entity, index] = hold;
    let at = points(entities.get(entity as usize)?).get(index as usize).copied()?;
    if !holds_at(entities, &sk.constraints, entity, index).is_empty() {
        return None;
    }
    let others = (0..).zip(entities).filter(|(k, _)| !joint.iter().any(|[e, _]| e == k));
    if others.into_iter().any(|(_, e)| lies_on(std::slice::from_ref(e), usize::MAX, at).is_some()) {
        return None;
    }
    let (link, to) = link_at(s, sketch, Element::Point { entity, index }, at)?;
    let origin = sk.plane.to_local(DVec3::ZERO);
    let held = sk.constraints.iter().any(|c| on_origin(c, joint));
    // The origin is a key point: along an edge the end stays on it. Held on it, the end can't go anywhere else.
    let along = matches!(link, Constraint::Coincident { b: Element::BodyEdge { .. }, .. });
    let stays = if along { held || at.distance(origin) < 1e-9 } else { held && origin.distance(to) > reach(sk.plane.to_world(to)) };
    (!stays).then_some((link, to))
}

/// Whether the constraint holds one of these points on the origin.
fn on_origin(c: &Constraint, joint: &[[u32; 2]]) -> bool {
    matches!(*c, Constraint::Coincident { a: Element::Point { entity, index }, b: Element::Origin { .. } } if joint.contains(&[entity, index]))
}

/// The links that were recorded for an end left at `spot` and those it meets, as they are now, and where they take it.
/// `None` when all of them let go, or there were none.
fn placed_again(s: &Session, sketch: ItemId, recorded: &[Constraint], joint: &[[u32; 2]], spot: DVec2) -> Option<(DVec2, Vec<Constraint>)> {
    let (mut at, mut links) = (None, Vec::new());
    let ours = recorded.iter().filter_map(|c| Some((c, body_link(c)?))).filter(|(_, (a, _))| joint.contains(a));
    // (A point has one link at most.)
    for (c, ([entity, index], was)) in ours.take(joint.len()) {
        // As far as the edge went there: an end can have slid past the end of its edge.
        if let Some(b) = now(s, sketch, was)
            && let (Some(from), Some(to)) = (placed(c, spot, was), placed(c, spot, b))
            && let Some(link) = c.with_elements(&[Element::Point { entity, index }, b])
        {
            at = at.or(Some(spot + (to - from)));
            links.push(link);
        }
    }
    Some((at?, links))
}

/// The curves with the points of `joint` at `to`.
fn with_joint(entities: &[SketchEntity], joint: &[[u32; 2]], to: DVec2) -> Vec<SketchEntity> {
    let mut entities = entities.to_vec();
    for &[k, index] in joint {
        if let Some(e) = entities.get_mut(k as usize) {
            *e = with_end(e, index, to);
        }
    }
    entities
}

/// The curves with these in place of the ones that have their numbers.
fn with_curves(entities: &[SketchEntity], values: &[(u32, SketchEntity)]) -> Vec<SketchEntity> {
    let mut entities = entities.to_vec();
    for (k, e) in values {
        if let Some(slot) = entities.get_mut(*k as usize) {
            *slot = e.clone();
        }
    }
    entities
}

/// Whether the curves edited all have a length.
fn whole(entities: &[SketchEntity], edits: &[(u32, SketchEntity)]) -> bool {
    edits.iter().all(|(k, _)| entities.get(*k as usize).is_some_and(sound))
}

/// Whether all constraints can hold after an edit of the sketch, with the curves edited keeping a length.
fn can_hold(sk: &Sketch, entities: &[SketchEntity], constraints: &[Constraint], edits: &[(u32, SketchEntity)]) -> bool {
    whole(entities, edits) && follow(&sk.entities, entities, constraints).is_some_and(|es| whole(&es, edits))
}

/// The parameters of an edit that only a replay uses: the curves as they were before it, the links that the dropped end
/// and those it meets had after it, the sizes it changed, the ends it put on points that stayed where they were, and where
/// the crossings it holds points on are (see [`record_points`]).
const EDITED: [&str; 5] = ["was", "holds", "sizes", "joins", "crossings"];

/// The parameters of a constraint that only a replay uses: the curves it moved as they were before and after it, what it
/// was given when that is a sketch element and a body's edge, the number of the linked line on that edge, and where the last
/// rebuild found the edge (see [`follow_side`]), and where the crossings it holds a point on are (see [`record_points`]).
const CONSTRAINED: [&str; 6] = ["was", "to", "holds", "line", "side", "crossings"];

/// The sketch's curves and constraints after a command, not solved yet.
type Edited = (Vec<SketchEntity>, Vec<Constraint>);

/// Puts the curves `edits` (by number, all there) in the sketch; with "hold", the end dropped links to the body's edge
/// it's on, and with "keep_sizes" (as drags send it) their dimensions keep their values. A replay moves only what the
/// edit moved, by what [`record_solved`] kept.
pub(crate) fn edit(s: &mut Session, p: &Params, sketch: ItemId, edits: &[(u32, SketchEntity)]) -> Result<()> {
    let no_sketch = || EngineError::BadParams(format!("no sketch {}", sketch.0));
    let ([was, holds, sizes, joins, _], hold) = (EDITED.map(|k| p.raw(k)), p.raw("hold").filter(|v| !v.is_null()));
    let end: Option<[u32; 2]> = parsed(hold);
    let keep = p.bool_or("keep_sizes", false);
    let sk = s.doc.sketch(sketch).ok_or_else(no_sketch)?;
    let given = with_curves(&sk.entities, edits);
    let edited = if s.links_off {
        None
    } else if s.replaying {
        let joins = parsed(joins).unwrap_or_default();
        carried_on(&sk.entities, was, edits)
            .map(|carried| edited_again(s, sk, edits, carried, joins, parsed(sizes), end.zip(parsed(holds)), keep))
    } else if hold.is_some() {
        let joint = end.map(|end| joint(&given, end)).unwrap_or_default();
        let Some(end) = end.filter(|_| !joint.is_empty()) else {
            return Err(EngineError::BadParams("'hold' must be an end of a line or arc: [element, 0 or 1]".into()));
        };
        dropped_on(s, sk, edits, &given, &joint, end, keep)
    } else {
        None
    };
    let (entities, constraints) = edited.unwrap_or_else(|| {
        let mut constraints = sk.constraints.clone();
        if !keep {
            keep_sizes(&mut constraints, &given, edits);
        }
        (given, constraints)
    });
    let sk = s.doc.sketch_mut(sketch).ok_or_else(no_sketch)?;
    (sk.entities, sk.constraints) = (entities, constraints);
    if !s.replaying {
        log(s, p, &EDITED, Map::new());
    }
    Ok(())
}

/// The sketch with the end `hold`, dropped with the rest of its joint, linked to what's there, if everything can hold
/// with that. `at_spot` are the points where it was dropped; `keep` leaves the dimensions' values as they are.
fn dropped_on(
    s: &Session,
    sk: &Sketch,
    edits: &[(u32, SketchEntity)],
    given: &[SketchEntity],
    at_spot: &[[u32; 2]],
    hold: [u32; 2],
    keep: bool,
) -> Option<Edited> {
    let before = joint(&sk.entities, hold);
    let joint: Vec<[u32; 2]> = at_spot.iter().copied().filter(|a| before.contains(a)).collect();
    let (link, to) = dropped(s, sk.id, given, &joint, hold)?;
    let (entities, mut constraints) = (with_joint(given, &joint, to), sk.constraints.clone());
    constraints.retain(|c| !on_origin(c, &joint));
    if !keep {
        keep_sizes(&mut constraints, &entities, edits);
    }
    constraints.push(link);
    can_hold(sk, &entities, &constraints, edits).then_some((entities, constraints))
}

/// The curves with what a recorded command made of some of them, which were as `was` has them before it. `None` when the
/// two don't go together.
fn carried_on(entities: &[SketchEntity], was: Option<&Value>, to: &[(u32, SketchEntity)]) -> Option<Vec<SketchEntity>> {
    let was = parsed(was).filter(|was: &Vec<(u32, SketchEntity)>| was.iter().map(|w| w.0).eq(to.iter().map(|e| e.0)))?;
    let mut entities = entities.to_vec();
    for ((k, was), (_, to)) in was.iter().zip(to) {
        let slot = entities.get_mut(*k as usize)?;
        *slot = Some(carried(was, to, slot)).filter(sound).unwrap_or_else(|| to.clone());
    }
    Some(entities)
}

/// Has a recorded constraint start from where it left the curves it moved (see [`record_solved`]): they stay there when
/// their links let go. Gives the curves as they were until then. A live call ignores the keys, and they aren't logged.
pub(crate) fn start_where_left(s: &mut Session, p: &Params, sketch: ItemId) -> Option<Vec<SketchEntity>> {
    let [was, to, ..] = CONSTRAINED.map(|k| p.raw(k));
    if !s.replaying {
        log(s, p, &CONSTRAINED, Map::new());
        return None;
    }
    let to: Vec<(u32, SketchEntity)> = parsed(to)?;
    let links_off = s.links_off;
    let sk = s.doc.sketch_mut(sketch)?;
    // (Without any links the curves are where they were drawn, so these are too.)
    let carried = if links_off { Some(with_curves(&sk.entities, &to)) } else { carried_on(&sk.entities, was, &to) };
    let carried = carried.filter(|es| whole(es, &to))?;
    Some(std::mem::replace(&mut sk.entities, carried))
}

/// A recorded edit made again: `edits` are the curves as it left them and `entities` what they make of the sketch's
/// curves now. `joins` are the ends it put on other curves' points, and `held` the end that was dropped and the links it
/// had then. `keep` leaves the dimensions' values as they are, as the edit did.
#[allow(clippy::too_many_arguments)]
fn edited_again(
    s: &Session,
    sk: &Sketch,
    edits: &[(u32, SketchEntity)],
    mut entities: Vec<SketchEntity>,
    joins: Vec<[u32; 4]>,
    sizes: Option<Vec<Constraint>>,
    held: Option<([u32; 2], Vec<Constraint>)>,
    keep: bool,
) -> Edited {
    let given = with_curves(&sk.entities, edits);
    let at = |es: &[SketchEntity], k: u32, index: u32| es.get(k as usize).and_then(|e| points(e).get(index as usize).copied());
    for &[k, index, other, point] in joins.iter().filter(|j| j[1] < 2 && j[0] != j[2]) {
        if let (Some(e), Some(to)) = (entities.get(k as usize), at(&entities, other, point)) {
            let joined = with_end(e, index, to);
            if let Some(slot) = entities.get_mut(k as usize).filter(|_| sound(&joined)) {
                *slot = joined;
            }
        }
    }
    let mut constraints = sk.constraints.clone();
    match sizes {
        Some(sizes) => {
            for c in &mut constraints {
                // (On a body's edge, that is where the body is now.)
                if let Some(size) = sizes.iter().find(|z| alike(z, c) || same_link(z, c)) {
                    *c = size.with_elements(&c.elements()).unwrap_or_else(|| size.clone());
                }
            }
        }
        None if !keep => keep_sizes(&mut constraints, &given, edits),
        None => {}
    }
    let Some((end, mut links)) = held else { return (entities, constraints) };
    let Some(spot) = at(&given, end[0], end[1]) else { return (entities, constraints) };
    // What the end was dropped on keeps its own links and place, and the end goes there.
    let mut joint = joint(&given, end);
    let met = joins.iter().find(|[k, index, ..]| joint.contains(&[*k, *index])).and_then(|j| at(&entities, j[2], j[3]));
    joint.retain(|a| !joins.iter().any(|[.., other, point]| a == &[*other, *point]));
    // (A curve that the edit left without a length has none to keep.)
    let near = near(&given);
    let has_length = |e: &SketchEntity| sound(e) && !matches!(points(e)[..], [a, b, ..] if a.distance(b) <= near);
    let edits: Vec<_> = edits.iter().filter(|(_, e)| has_length(e)).cloned().collect();
    let ours = |c: &Constraint| body_link(c).map(|(a, _)| a).filter(|a| joint.contains(a));
    links.retain(|c| ours(c).is_some());
    if !links.is_empty() {
        // A corner or middle took the place of the origin.
        constraints.retain(|c| !on_origin(c, &joint));
    }
    if let Some((to, links)) = placed_again(s, sk.id, &links, &joint, spot) {
        let (entities, mut constraints) = (with_joint(&entities, &joint, met.unwrap_or(to)), constraints.clone());
        let linked: Vec<[u32; 2]> = links.iter().filter_map(ours).collect();
        constraints.retain(|c| ours(c).is_none_or(|a| linked.contains(&a)));
        // (A link that was there already keeps its place in the list.)
        for (link, a) in links.into_iter().zip(linked) {
            match constraints.iter_mut().find(|c| ours(c) == Some(a)) {
                Some(slot) => *slot = link,
                None => constraints.push(link),
            }
        }
        if can_hold(sk, &entities, &constraints, &edits) {
            return (entities, constraints);
        }
    }
    constraints.retain(|c| ours(c).is_none());
    if !links.is_empty() {
        entities = with_joint(&entities, &joint, met.unwrap_or(spot));
    }
    (if whole(&entities, &edits) { entities } else { given }, constraints)
}

/// Has the History keep what the edit or constraint that just ran came to, in a sketch with links: every curve it
/// changed, solved, so that a replay starts from what was on screen, and what only a replay uses (see [`EDITED`] and
/// [`CONSTRAINED`]). `before` is the document until then.
pub(crate) fn record_solved(s: &mut Session, command: &str, p: &Value, before: &Document) {
    let edit = command == "set_entity";
    let id = p.get("sketch").and_then(Value::as_u64).map(ItemId).or(s.active_sketch);
    let Some(id) = id.filter(|id| !s.replaying && (edit || command == "constrain") && has_links(s, *id)) else { return };
    let (Some(old), Some(sk), Some(given)) = (before.sketch(id), s.doc.sketch(id), p.as_object()) else { return };
    let named = |k: u32| match given.get("entities").and_then(Value::as_array) {
        Some(list) => list.iter().any(|e| e.get(0).and_then(Value::as_f64).is_some_and(|n| n as u32 == k)),
        None => given.get("entity").and_then(Value::as_f64).is_some_and(|n| n as u32 == k),
    };
    let curves = || (0..).zip(old.entities.iter().zip(&sk.entities));
    let (was, now): (Vec<_>, Vec<_>) = curves().filter(|(k, (a, b))| a != b || named(*k)).map(|(k, (a, b))| ((k, a), (k, b))).unzip();
    // (What `set_entity` takes: not too many, and no line that the solver left without a length.)
    if now.is_empty() || now.len() > 10_000 || !now.iter().all(|(_, e)| sound(e)) {
        return;
    }
    let kept = |k: &str| Some((k.to_string(), s.log_params.as_ref().filter(|_| !edit)?.get(k)?.clone()));
    let linked: Vec<(String, Value)> = ["holds", "line", "side"].into_iter().filter_map(kept).collect();
    let mut params = given.clone();
    params.retain(|k, _| !EDITED.contains(&k.as_str()) && !CONSTRAINED.contains(&k.as_str()));
    params.insert("was".into(), json!(was));
    if !edit {
        params.insert("to".into(), json!(now));
        params.extend(linked);
        s.log_params = Some(Value::Object(params));
        return;
    }
    let near = near(&sk.entities);
    let mut joins: Vec<[u32; 4]> = Vec::new();
    for ((k, was), (_, now)) in was.iter().zip(&now).filter(|(_, (_, e))| matches!(e, SketchEntity::Line { .. } | SketchEntity::Arc { .. }))
    {
        for (index, (_, to)) in (0..2).zip(points(was).into_iter().zip(points(now))).filter(|(_, (a, b))| a.distance(*b) >= 1e-6) {
            let met =
                curves().filter(|(other, (_, e))| other != k && !matches!(e, SketchEntity::Text { .. })).find_map(|(other, (a, b))| {
                    let stayed = |(p, q): (DVec2, DVec2)| p.distance(q) < 1e-6 && q.distance(to) <= near;
                    Some([*k, index, other, points(a).into_iter().zip(points(b)).position(stayed)? as u32])
                });
            joins.extend(met);
        }
    }
    let sizes: Vec<&Constraint> = sk.constraints.iter().filter(|c| old.constraints.iter().any(|o| alike(o, c) && o != *c)).collect();
    params.retain(|k, _| !["entity", "value"].contains(&k.as_str()));
    params.insert("entities".into(), json!(now));
    params.insert("sizes".into(), json!(sizes));
    if !joins.is_empty() {
        params.insert("joins".into(), json!(joins));
    }
    if let Some(end) = parsed(given.get("hold")) {
        let joint = joint(&sk.entities, end);
        let ours = |c: &&Constraint| body_link(c).is_some_and(|(a, _)| joint.contains(&a));
        params.insert("holds".into(), json!(sk.constraints.iter().filter(ours).collect::<Vec<_>>()));
    }
    s.log_params = Some(Value::Object(params));
}

/// The parameters of a deletion that only a replay uses: the point whose link was deleted, or the place of the deleted
/// constraint among those that aren't links to a body, and that constraint.
const DELETED: [&str; 4] = ["link", "plain", "was", "holds"];

/// Whether two constraints are the same kind on the same elements, whatever their sizes and wherever the origin lies.
fn alike(a: &Constraint, b: &Constraint) -> bool {
    let same = |(a, b): (&Element, &Element)| a == b || matches!((a, b), (Element::Origin { .. }, Element::Origin { .. }));
    std::mem::discriminant(a) == std::mem::discriminant(b) && a.elements().iter().zip(&b.elements()).all(same)
}

/// The same constraint as `was` on the same body edges and points of them, wherever they are now.
fn same_link(c: &Constraint, was: &Constraint) -> bool {
    let same = |(x, y): (&Element, &Element)| match (x, y) {
        (Element::BodyEdge { body, edge, .. }, Element::BodyEdge { body: b, edge: e, .. }) => (body, edge) == (b, e),
        (Element::BodyPoint { body, edge, at, .. }, Element::BodyPoint { body: b, edge: e, at: a, .. }) => (body, edge, at) == (b, e, a),
        (Element::BodyFace { body, face, .. }, Element::BodyFace { body: b, face: f, .. }) => (body, face) == (b, f),
        _ => x == y,
    };
    let (ours, theirs) = (c.elements(), was.elements());
    std::mem::discriminant(c) == std::mem::discriminant(was) && ours.len() == theirs.len() && ours.iter().zip(&theirs).all(same)
}

/// Which of the sketch's constraints to delete: the one at `index`, and in a replay the one that was there when the links
/// before it may have let go meanwhile (`None` when it's gone itself).
pub(crate) fn to_delete(s: &mut Session, p: &Params, sketch: ItemId, index: f64) -> Result<Option<usize>> {
    let [link, plain, was, holds] = DELETED.map(|k| p.raw(k));
    let no_sketch = || EngineError::BadParams(format!("no sketch {}", sketch.0));
    let constraints = &s.doc.sketch(sketch).ok_or_else(no_sketch)?.constraints;
    let mut plain_ones = constraints.iter().enumerate().filter(|(_, c)| !c.on_body());
    if s.replaying {
        if let Some([a, b]) = parsed::<[Element; 2]>(holds) {
            let Some(b) = now(s, sketch, b) else { return Ok(None) };
            return Ok(constraints.iter().position(|c| matches!(*c, Constraint::PointDistance { a: x, b: y, .. } if (x, y) == (a, b))));
        }
        if let Some(end) = parsed::<[u32; 2]>(link) {
            return Ok(constraints.iter().position(|c| body_link(c).is_some_and(|(a, _)| a == end)));
        }
        // A constraint to a body edge made with the chips: the same kind, between the same elements, wherever the edge is now.
        if plain.is_none()
            && let Some(was) = parsed::<Constraint>(was)
        {
            return Ok(constraints.iter().position(|c| same_link(c, &was)));
        }
        if let Some(place) = parsed::<usize>(plain) {
            let there = plain_ones.clone().nth(place);
            match parsed::<Constraint>(was) {
                // A curve whose links let go can have lost other constraints too.
                Some(was) => {
                    let found = there.filter(|(_, c)| alike(c, &was)).or_else(|| plain_ones.find(|(_, c)| alike(c, &was)));
                    return Ok(found.map(|(i, _)| i));
                }
                None if there.is_some() => return Ok(there.map(|(i, _)| i)),
                None => {}
            }
        }
    }
    let at = (index >= 0.0).then_some(index as usize);
    let Some((at, deleted)) = at.and_then(|at| Some((at, constraints.get(at)?))) else {
        return Err(EngineError::BadParams(format!("no constraint {index}")));
    };
    if !s.replaying {
        let mut new = Map::new();
        if has_links(s, sketch) {
            if let Some((end, _)) = body_link(deleted) {
                new.insert("link".into(), json!(end));
            } else if let Constraint::PointDistance { a, b: b @ Element::BodyEdge { .. }, .. } = *deleted {
                new.insert("holds".into(), json!([a, b]));
            } else if deleted.on_body() {
                new.insert("was".into(), json!(deleted));
            } else {
                new.insert("plain".into(), json!(plain_ones.filter(|(i, _)| *i < at).count()));
                new.insert("was".into(), json!(deleted));
            }
        }
        log(s, p, &DELETED, new);
    }
    Ok(Some(at))
}
