//! Where a point drawn on a sketch links to the bodies around it: an end drawn on an edge slides along it, on its middle
//! stays there; on a corner, a round edge's center, a plane crossing or a face's middle it's held there. A replay draws
//! the curve again from what was recorded about its links, at the edges as they are then.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use glam::{DVec2, DVec3};
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};
use shapecraft_doc::constraints::{
    MAX_JOINED_POINTS, curve, error, holds_at, is_rectangle, placed, point_of, points, residuals, segment_of, solve, unknowns, with_point,
};
use shapecraft_doc::sketch_ops::lies_on;
use shapecraft_doc::{Body, BodySpot, Constraint, Document, EdgeShape, Element, ItemId, Sketch, SketchEntity, SketchPlane, circle_through};
use shapecraft_kernel::EdgeCurve;

use crate::cmd::{body_edge_entities, edge_entity, keep_sizes};
use crate::keep::follow;
use crate::shape_links::{self, Shape, Shapes};
use crate::{EngineError, Params, Result, Session, refs};

/// A body's edge that lies on a sketch's plane, as a curve of the sketch.
pub struct BodyEdgeOn {
    pub body: ItemId,
    pub edge: u32,
    pub curve: SketchEntity,
}

/// The edges of the shown `bodies` that lie on `plane`, as curves in its coordinates.
pub fn body_edges_on(s: &Session, bodies: &[Body], plane: &SketchPlane) -> Vec<BodyEdgeOn> {
    bodies.iter().flat_map(|b| edges_of(s, b, plane, None, false)).collect()
}

/// Edge `edge` of `body` as an element of a sketch on `plane`: where it lies on it, or where it is straight onto it.
/// `None` for an edge that isn't a line, circle or arc there (one square to the plane is only a point).
pub fn edge_onto(s: &Session, body: &Body, edge: u32, plane: &SketchPlane) -> Option<Element> {
    let k = body.mesh.edge_ids.iter().position(|e| *e == edge)?;
    let far = !plane.contains_mesh_edge(body.mesh.edges.get(k)?);
    let curve = edge_entity(plane, s.kernel.edge_curve(&body.shape, edge).ok()?).filter(sound)?;
    Some(Element::BodyEdge { body: body.id, edge, shape: EdgeShape::of(&curve)?, far })
}

/// The edges of one body on the plane; with `near` (a world point and a reach), only those whose polyline's box, grown
/// by its own diagonal and the reach, holds the point, so the kernel isn't asked for the others' curves. With `far`, the
/// edges off the plane instead, straight onto it.
fn edges_of(s: &Session, b: &Body, plane: &SketchPlane, near: Option<(DVec3, f64)>, far: bool) -> Vec<BodyEdgeOn> {
    if b.is_mesh() || !s.doc.item_shown(b.id) {
        return Vec::new();
    }
    let onto = |q: DVec3| if far { plane.to_world(plane.to_local(q)) } else { q };
    let edges: Vec<u32> = b
        .mesh
        .edges
        .iter()
        .zip(&b.mesh.edge_ids)
        .filter(|(line, _)| !line.is_empty() && plane.contains_mesh_edge(line) != far && near.is_none_or(|n| close(line, onto, n)))
        .map(|(_, e)| *e)
        .collect();
    edges
        .iter()
        .zip(s.kernel.edge_curves(&b.shape, &edges, None))
        .filter_map(|(&edge, curve)| {
            let curve = edge_entity(plane, curve.ok()?).filter(|e| !far || sound(e))?;
            Some(BodyEdgeOn { body: b.id, edge, curve })
        })
        .collect()
}

/// Whether the box of an edge's polyline, its points taken `onto` where they count, holds the point `p` once grown by its
/// own diagonal and `reach`.
fn close(line: &[[f32; 3]], onto: impl Fn(DVec3) -> DVec3, (p, reach): (DVec3, f64)) -> bool {
    let v = |q: &[f32; 3]| onto(DVec3::from(q.map(f64::from)));
    let lo = line.iter().map(v).fold(DVec3::INFINITY, DVec3::min);
    let hi = line.iter().map(v).fold(DVec3::NEG_INFINITY, DVec3::max);
    let grow = (hi - lo).length() + reach;
    p.cmpge(lo - grow).all() && p.cmple(hi + grow).all()
}

/// Points of a body in a sketch plane's coordinates, each with the number of its edge or face.
type Spots = Vec<(u32, DVec2)>;

/// Whether a body's mesh point `p` lies on `plane`, to within what single-precision mesh points carry. Not further: a
/// board's silkscreen and pads 0.002 mm above its face show no points while the parts standing on the face do.
pub fn mesh_point_on(plane: &SketchPlane, p: DVec3) -> bool {
    (p - plane.origin).dot(plane.normal()).abs() < 5e-4 + 1e-6 * p.length()
}

/// The area-weighted middles of a body's faces that lie flat on `plane`, by face, in its coordinates. Triangles the mesh
/// gives no face count as one, numbered `u32::MAX`.
pub fn face_centers_on(b: &Body, plane: &SketchPlane) -> Spots {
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
        let area = (b - a).cross(c - a).length() / 2.0;
        let face = m.triangle_faces.get(t).copied().unwrap_or(u32::MAX);
        let (sum, middles, flat) = faces.entry(face).or_insert((0.0, DVec3::ZERO, true));
        *sum += area;
        *middles += (a + b + c) / 3.0 * area;
        *flat &= on(a) && on(b) && on(c);
    }
    let flat = faces.into_iter().filter(|(_, (area, _, flat))| *flat && *area > 1e-12);
    flat.map(|(face, (area, sum, _))| (face, plane.to_local(sum / area))).collect()
}

/// The area-weighted middle of a body's face, in `plane`'s coordinates; `None` unless the face lies flat on it.
fn face_center_on(b: &Body, face: u32, plane: &SketchPlane) -> Option<DVec2> {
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
    bodies.iter().filter(|b| s.doc.item_shown(b.id)).flat_map(|b| crossings_in(s, b, plane, |_, _| true)).collect()
}

/// Where `plane` cuts through the edges of body `b`, shown or not, that `wanted` takes by number and mesh points.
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
    let edges = b.mesh.edges.iter().zip(&b.mesh.edge_ids).filter(|(line, edge)| wanted(**edge, line) && cut(line));
    let edges: Vec<u32> = edges.map(|(_, e)| *e).collect();
    for (&edge, curve) in edges.iter().zip(s.kernel.edge_curves(&b.shape, &edges, Some((plane.origin, n)))) {
        let Ok(curve) = curve else { continue };
        out.extend(crossings_of(&curve, plane).into_iter().map(|at| CrossingOn { body: b.id, edge, at }));
    }
    out
}

/// Where `plane` cuts through an edge, in its coordinates. A line or a circle exactly; an arc where its circle does, on
/// the arc; any other curve between neighboring samples on either side, so exactly where a sample lies on the plane
/// ([`crossings_on`] asks the kernel for those). An end within [`reach`] of the plane is a corner, not a crossing.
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

/// A circle's or an arc's center, unit normal and radius.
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

/// The center of a circle or arc that is round as seen on `plane`, in its coordinates, and how far off the plane it is.
fn center_onto(curve: &EdgeCurve, plane: &SketchPlane) -> Option<(DVec2, f64)> {
    let (center, normal, _) = round(curve)?;
    let n = plane.normal();
    (normal.cross(n).length() < 1e-6).then(|| (plane.to_local(center), (center - plane.origin).dot(n)))
}

/// The centers within `reach` of `at` of a body's round edges on `plane`, or with `far` of those off it, by edge: of the
/// ones at different heights, those nearest the plane. A center can lie far from its edge, so the kernel is only asked for
/// the edges whose mesh points are all as far from `at`.
fn centers_at(s: &Session, b: &Body, plane: &SketchPlane, at: DVec2, reach: f64, far: bool) -> Spots {
    let around = |line: &[[f32; 3]]| {
        let away = line.iter().map(|p| plane.to_local(DVec3::from(p.map(f64::from))).distance(at));
        let (lo, hi) = away.fold((f64::INFINITY, 0.0f64), |(lo, hi), d| (lo.min(d), hi.max(d)));
        hi - lo <= 2.0 * reach
    };
    let edges = b.mesh.edges.iter().zip(&b.mesh.edge_ids);
    let edges = edges.filter(|(line, _)| !line.is_empty() && plane.contains_mesh_edge(line) != far && around(line));
    let edges: Vec<u32> = edges.map(|(_, e)| *e).filter(|e| refs::beside(b, *e).is_some()).collect();
    let curves = edges.iter().zip(s.kernel.edge_curves(&b.shape, &edges, None));
    let centers = curves.filter_map(|(&edge, curve)| Some((edge, center_onto(&curve.ok()?, plane)?)));
    let centers: Vec<(u32, (DVec2, f64))> = centers.filter(|(_, (p, _))| p.distance(at) <= reach).collect();
    let nearest = centers.iter().map(|(_, (_, depth))| depth.abs()).fold(f64::INFINITY, f64::min);
    centers.into_iter().filter(|(_, (_, depth))| depth.abs() <= nearest + reach).map(|(edge, (p, _))| (edge, p)).collect()
}

/// How far from a body's edge a point of the sketch still counts as on it: snapped points come from single-precision
/// meshes, so they are a little off the exact edge.
pub(crate) fn reach(world: DVec3) -> f64 {
    1e-3 + 1e-6 * world.length()
}

/// The point that an [`Element::Origin`] or a body's point keeps in nanometres.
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

/// What the point `a`, at `at`, links to, and exactly where that puts it: a corner of a body, else an edge's middle, a round
/// edge's center, a crossing, a face's middle, else anywhere along an edge; of the sketch's own body first, then of the
/// others in turn. While the sketch is edited in the past, that's something which the body has at the sketch's own step and
/// still has in the same place after every step. With `far`, edges off the plane count too when there's nothing on it.
pub(crate) fn link_at(s: &Session, sketch: ItemId, a: Element, at: DVec2, far: bool) -> Option<(Constraint, DVec2)> {
    touched_at(s, sketch, a, at, false).or_else(|| touched_at(s, sketch, a, at, true).filter(|_| far))
}

/// How far from the plane the edge is where it passes nearest to `at`, seen square to the plane.
fn depth_at(b: &Body, edge: u32, plane: &SketchPlane, at: DVec2) -> Option<f64> {
    let k = b.mesh.edge_ids.iter().position(|e| *e == edge)?;
    let v = |q: &[f32; 3]| DVec3::new(q[0].into(), q[1].into(), q[2].into());
    let line = b.mesh.edges.get(k)?;
    let near = line.windows(2).map(|w| {
        let (p, q) = (v(&w[0]), v(&w[1]));
        let (a, d) = (plane.to_local(p), plane.to_local(q) - plane.to_local(p));
        let t = if d.length_squared() > 0.0 { ((at - a).dot(d) / d.length_squared()).clamp(0.0, 1.0) } else { 0.0 };
        ((a + d * t).distance(at), (p.lerp(q, t) - plane.origin).dot(plane.normal()))
    });
    near.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, depth)| depth)
}

fn touched_at(s: &Session, sketch: ItemId, a: Element, at: DVec2, far: bool) -> Option<(Constraint, DVec2)> {
    let sk = s.doc.sketch(sketch)?;
    let world = sk.plane.to_world(at);
    let reach = reach(world);
    let bodies = s.bodies_at_sketch()?;
    let own = bodies.iter().find(|b| Some(b.id) == sk.on_body);
    let others = bodies.iter().filter(|b| Some(b.id) != sk.on_body);
    let near = |b: &Body| edges_of(s, b, &sk.plane, Some((world, reach)), far);
    own.into_iter().chain(others).find_map(|b| {
        let shown: Option<Vec<EdgeShape>> = s
            .editing_past()
            .then(|| s.doc.body(b.id).map(near).unwrap_or_default().iter().filter_map(|e| EdgeShape::of(&e.curve)).collect());
        let mut touching: Vec<_> = near(b)
            .into_iter()
            // (A replay finds an edge again by the faces beside it.)
            .filter(|e| refs::beside(b, e.edge).is_some())
            .filter_map(|e| {
                let shape = EdgeShape::of(&e.curve).filter(|e| shown.as_ref().is_none_or(|all| all.iter().any(|o| same_place(e, o))))?;
                let nearest = nearest_on(&shape.entity(), at)?;
                (nearest.distance(at) <= reach).then_some((e.edge, shape, nearest))
            })
            .collect();
        if far {
            // Edges at different heights meet only on paper: those nearest the plane are the ones meant.
            let depths: Vec<f64> = touching.iter().map(|t| depth_at(b, t.0, &sk.plane, at).unwrap_or(f64::INFINITY)).collect();
            let nearest = depths.iter().copied().min_by(|a, b| a.abs().total_cmp(&b.abs())).unwrap_or_default();
            let mut depths = depths.into_iter();
            touching.retain(|_| depths.next().is_some_and(|d| (d - nearest).abs() <= reach));
        }
        key_point_on(b.id, &touching, a, at, reach, far)
            .or_else(|| point_on(s, b, &sk.plane, a, at, reach, far))
            .or_else(|| along(b.id, &touching, a, far))
    })
}

/// The link of the point `a`, at `at`, to a round edge's center of body `b` there, else to a crossing or a face's middle on
/// the plane, and exactly where that is.
fn point_on(s: &Session, b: &Body, plane: &SketchPlane, a: Element, at: DVec2, reach: f64, far: bool) -> Option<(Constraint, DVec2)> {
    if !s.doc.item_shown(b.id) {
        return None;
    }
    // The nearest of the points that `find` gives for the body, and has in the same place after every step.
    let nearest = |find: &dyn Fn(&Body, f64) -> Spots| {
        let find = |b: &Body, reach: f64| if b.is_mesh() { Vec::new() } else { find(b, reach) };
        let mut found = find(b, reach);
        if s.editing_past() && !found.is_empty() {
            let shown = s.doc.body(b.id).map(|b| find(b, reach + 1e-5)).unwrap_or_default();
            found.retain(|(_, p)| shown.iter().any(|(_, q)| q.distance(*p) < 1e-5));
        }
        let (n, p) = found.into_iter().min_by(|x, y| x.1.distance(at).total_cmp(&y.1.distance(at)))?;
        let Some(Element::Origin { u, v }) = Element::origin_at(p) else { return None };
        Some((n, u, v))
    };
    let body = b.id;
    let edge_point = |kind, (edge, u, v)| Element::BodyPoint { body, edge, at: kind, u, v, far };
    let center = || nearest(&|b, reach| centers_at(s, b, plane, at, reach, far)).map(|p| edge_point(BodySpot::Center, p));
    let crossing = || {
        let near = |b: &Body, reach: f64| {
            let here = (plane.to_world(at), reach);
            let found = crossings_in(s, b, plane, |edge, line| close(line, |q| q, here) && refs::beside(b, edge).is_some());
            found.into_iter().map(|c| (c.edge, c.at)).filter(|(_, p)| p.distance(at) <= reach).collect()
        };
        nearest(&near).map(|p| edge_point(BodySpot::Crossing, p))
    };
    let face = || {
        let here = |(face, p): &(u32, DVec2), reach: f64| *face != u32::MAX && p.distance(at) <= reach;
        let near = |b: &Body, reach: f64| face_centers_on(b, plane).into_iter().filter(|f| here(f, reach)).collect();
        nearest(&near).map(|(face, u, v)| Element::BodyFace { body, face, u, v })
    };
    let on = if far { center() } else { center().or_else(crossing).or_else(face) }?;
    let (Element::BodyPoint { u, v, .. } | Element::BodyFace { u, v, .. }) = on else { return None };
    Some((Constraint::Coincident { a, b: on }, spot(u, v)))
}

/// Whether a point that is held on the origin stays there rather than take this link: the origin is a key point, so it
/// wins over sliding along an edge and over a face's middle.
pub(crate) fn yields_to_origin(link: &Constraint) -> bool {
    matches!(link, Constraint::Coincident { b: Element::BodyEdge { .. } | Element::BodyFace { .. }, .. })
}

/// The straight edge a new dimension can use at this sketch's step.
pub(crate) fn dimension_edge(s: &Session, sketch: ItemId, body: ItemId, edge: u32) -> Option<Element> {
    picked_edge(s, sketch, body, edge).filter(|e| matches!(e, Element::BodyEdge { shape: EdgeShape::Line(_), .. }))
}

/// The edge a new constraint can use at this sketch's step, straight or round: one on its plane, or off it and taken
/// straight onto it.
pub(crate) fn picked_edge(s: &Session, sketch: ItemId, body: ItemId, edge: u32) -> Option<Element> {
    let plane = s.doc.sketch(sketch)?.plane;
    let Element::BodyEdge { shape, far, .. } = edge_onto(s, s.doc.body(body)?, edge, &plane)? else { return None };
    let bodies = s.bodies_at_sketch()?;
    let b = bodies.iter().find(|b| b.id == body)?;
    let (edge, shape) = if s.editing_past() {
        let mut same = edges_of(s, b, &plane, None, far).into_iter().filter_map(|e| {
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
    Some(Element::BodyEdge { body, edge, shape, far })
}

/// Records which body edge a new dimension depends on, and the value an angle was typed at.
pub(crate) fn record_dimension(s: &mut Session, p: &Params, a: Element, b: Element) {
    let mut new = Map::from_iter([("holds".into(), json!([a, b]))]);
    if let (Some("angle"), Ok(value)) = (p.raw("kind").and_then(Value::as_str), p.f64("value")) {
        new.insert("left".into(), json!(value));
    }
    log(s, p, &CONSTRAINED, new);
}

/// The two ends of a side and of a line.
type SideAndLine = [(DVec2, DVec2); 2];

/// The side and the line of a recorded angle, as they were once it was typed, and its value then (its step may name a
/// variable that has changed since).
pub(crate) fn angle_left(s: &Session, p: &Params, sketch: ItemId, line: Element) -> Option<(SideAndLine, Option<f64>)> {
    let holds: Vec<Element> = parsed(p.raw("holds").filter(|_| s.replaying))?;
    let side = holds.into_iter().find(|e| e.on_body())?;
    let to: Vec<(u32, SketchEntity)> = parsed(p.raw("to")).unwrap_or_default();
    let entities = &s.doc.sketch(sketch)?.entities;
    // (A line that didn't move isn't in there.)
    let line = match to.into_iter().find(|(k, _)| *k == line.entity()) {
        Some((_, SketchEntity::Line { a, b })) => (a, b),
        _ => segment_of(entities, line)?,
    };
    Some(([segment_of(entities, side)?, line], parsed(p.raw("left"))))
}

/// The elements that a command on a kept dimension names, `None` when a replay finds one of them gone. The History keeps
/// which body edges they are, so that the dimension is found again wherever the body puts them. An edge that the sketch
/// has is taken as it has it: a later step of the body can have changed its shape.
pub(crate) fn dimension_elements(s: &mut Session, p: &Params, sketch: ItemId) -> Result<Option<Vec<Element>>> {
    let key = if s.replaying && p.has("holds") { "holds" } else { "elements" };
    let elements: Vec<Element> = p.parse(key)?;
    let on_body = elements.iter().any(|e| e.on_body());
    if s.replaying {
        if on_body && s.links_off {
            return Ok(None);
        }
        let kept: Vec<Element> = s.doc.sketch(sketch).into_iter().flat_map(|sk| &sk.constraints).flat_map(Constraint::elements).collect();
        let as_kept = |el: Element| kept.iter().copied().find(|k| same_element(*k, el)).or_else(|| now(s, sketch, el));
        return Ok(elements.into_iter().map(as_kept).collect());
    }
    log(s, p, &["holds"], if on_body { Map::from_iter([("holds".into(), json!(elements))]) } else { Map::new() });
    Ok(Some(elements))
}

/// The corner, or else the middle, among the edges of body `body` that the point touches.
fn key_point_on(
    body: ItemId,
    touching: &[(u32, EdgeShape, DVec2)],
    a: Element,
    at: DVec2,
    reach: f64,
    far: bool,
) -> Option<(Constraint, DVec2)> {
    for (i, (first, shape, _)) in touching.iter().enumerate() {
        let Some(corner) = ends(shape).into_iter().find(|p| p.distance(at) <= reach) else { continue };
        let second = touching[i + 1..].iter().find(|(_, other, _)| ends(other).iter().any(|p| p.distance(corner) <= reach));
        let (Some((second, ..)), Some(Element::Origin { u, v })) = (second, Element::origin_at(corner)) else { continue };
        let edges = [*first.min(second), *first.max(second)];
        // `u` and `v` are the corner in nanometres, as `Element::BodyCorner` keeps it.
        return Some((Constraint::Coincident { a, b: Element::BodyCorner { body, edges, u, v, far } }, spot(u, v)));
    }
    let (edge, shape, _) = touching.iter().find(|(_, shape, _)| shape.middle().is_some_and(|m| m.distance(at) <= reach))?;
    Some((Constraint::Midpoint { a, b: Element::BodyEdge { body, edge: *edge, shape: *shape, far } }, shape.middle()?))
}

/// The point held anywhere along the first of the edges of body `body` that it touches.
fn along(body: ItemId, touching: &[(u32, EdgeShape, DVec2)], a: Element, far: bool) -> Option<(Constraint, DVec2)> {
    let (edge, shape, nearest) = touching.first()?;
    Some((Constraint::Coincident { a, b: Element::BodyEdge { body, edge: *edge, shape: *shape, far } }, *nearest))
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

/// The parameters that only a replay uses (see [`record`]).
pub(crate) const KEYS: [&str; 3] = ["entity", "holds", "joins"];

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
pub(crate) fn log(s: &mut Session, p: &Params, keys: &[&str], new: Map<String, Value>) {
    let none = Map::new();
    let Some(given) = (if p.all().is_null() { Some(&none) } else { p.all().as_object() }) else { return };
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
    let [entity, holds, joins] = KEYS.map(|k| p.raw(k));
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
    let shape = |body, edge, far: bool| {
        if s.lost_links.contains(&(body, edge)) {
            return None;
        }
        if far {
            let Element::BodyEdge { shape, .. } = edge_onto(s, s.doc.body(body)?, edge, &plane)? else { return None };
            return Some(shape);
        }
        EdgeShape::of(body_edge_entities(s, sketch, &[(body, edge)]).ok()?.first()?)
    };
    match el {
        Element::Origin { .. } => Element::origin_at(plane.to_local(DVec3::ZERO)),
        Element::BodyEdge { body, edge, far, .. } => Some(Element::BodyEdge { body, edge, shape: shape(body, edge, far)?, far }),
        Element::BodyCorner { body, edges, u, v, far } => {
            let (first, second) = (ends(&shape(body, edges[0], far)?), ends(&shape(body, edges[1], far)?));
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
            Some(Element::BodyCorner { body, edges, u, v, far })
        }
        Element::BodyPoint { body, edge, at, u, v, far } => {
            let b = s.doc.body(body).filter(|_| !s.lost_links.contains(&(body, edge)))?;
            let p = match at {
                BodySpot::Center => {
                    let (center, depth) = center_onto(&s.kernel.edge_curve(&b.shape, edge).ok()?, &plane)?;
                    (far || depth.abs() <= reach(plane.to_world(center))).then_some(center)?
                }
                // The one nearest its place: a plane cuts a round edge twice.
                BodySpot::Crossing => {
                    let away = |c: &CrossingOn| c.at.distance(spot(u, v));
                    crossings_in(s, b, &plane, |e, _| e == edge).into_iter().min_by(|c, d| away(c).total_cmp(&away(d)))?.at
                }
            };
            let Some(Element::Origin { u, v }) = Element::origin_at(p) else { return None };
            Some(Element::BodyPoint { body, edge, at, u, v, far })
        }
        Element::BodyFace { body, face, .. } => {
            let b = s.doc.body(body).filter(|_| !s.lost_faces.contains(&(body, face)))?;
            let Some(Element::Origin { u, v }) = Element::origin_at(face_center_on(b, face, &plane)?) else { return None };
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

/// What on a body a constraint holds the center of arc `entity` on.
fn held_center(c: &Constraint, entity: u32) -> Option<Element> {
    body_link(c).filter(|(a, _)| *a == Element::Point { entity, index: 2 }).map(|(_, b)| b)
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
    // With both ends free, the center's link takes the whole arc along.
    let free = |holds: &[Constraint]| joins.is_empty() && !holds.iter().any(|c| held_end(c, entity).is_some());
    let center = |c: &Constraint, e: &SketchEntity, b: Element| placed(c, *points(e).get(2)?, b);
    if free(holds)
        && let Some(to) = holds.iter().find_map(|c| center(c, &was, held_center(c, entity)?))
    {
        was = with_point(&was, 2, to).unwrap_or(was);
    }
    let [a, b, ..] = points(&was)[..] else { return None };
    let (from, mut to) = ([a, b], [a, b]);
    let (mut kept, mut center_to) = (Vec::new(), None);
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
        } else if let Some(b) = held_center(&c_now, entity) {
            let Some(at) = center(c, &was, b) else { continue };
            center_to = Some(at);
        }
        kept.push(c_now);
    }
    if free(&kept)
        && let Some((at, was)) = center_to.zip(points(&was).get(2))
    {
        to = from.map(|end| end + (at - *was));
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
    sk.visible |= s.active_sketch != Some(sketch);
    Ok(json!({ "sketch": sketch.0, "entity": entity }))
}

/// Links the center of the arc just drawn, the sketch's last curve, to what it's on: the arc moves there as a whole, or
/// about the ends that are held. A center partway along an edge isn't linked, and neither is one that can't be held
/// together with the rest.
pub(crate) fn hold_center(s: &mut Session, sketch: ItemId, far: bool) {
    let Some((entity, arc, constraints)) = with_center(s, sketch, far) else { return };
    let Some(sk) = s.doc.sketch_mut(sketch) else { return };
    if let Some(slot) = sk.entities.get_mut(entity as usize) {
        *slot = arc;
        sk.constraints = constraints;
    }
}

/// The arc [`hold_center`] is about, by number, with its center linked, and the sketch's constraints then.
fn with_center(s: &Session, sketch: ItemId, far: bool) -> Option<(u32, SketchEntity, Vec<Constraint>)> {
    let sk = s.doc.sketch(sketch)?;
    let (arc @ SketchEntity::Arc { .. }, before) = sk.entities.split_last()? else { return None };
    let entity = u32::try_from(before.len()).ok()?;
    let a = Element::Point { entity, index: 2 };
    let [p, q, at] = points(arc)[..] else { return None };
    let (link, to) = link_at(s, sketch, a, at, far)?;
    let on_origin = |c: &Constraint| on_origin(c, &[a]);
    if matches!(link, Constraint::Coincident { b: Element::BodyEdge { .. }, .. })
        || (yields_to_origin(&link) && sk.constraints.iter().any(on_origin))
    {
        return None;
    }
    let mut earlier = sk.clone();
    earlier.entities.pop();
    let (mut holds, others) =
        std::mem::take(&mut earlier.constraints).into_iter().partition::<Vec<_>, _>(|c| c.entities().contains(&entity));
    earlier.constraints = others;
    holds.retain(|c| !on_origin(c));
    let held = holds.iter().any(|c| held_end(c, entity).is_some())
        || [p, q].iter().any(|end| matches!(lies_on(before, usize::MAX, *end), Some(Element::Point { .. })));
    holds.push(link);
    let moved = if held { arc.clone() } else { with_point(arc, 2, to)? };
    let mut entities = fitted(&earlier, entity, &Placed { was: moved.clone(), moved, holds: holds.clone() })?;
    let arc = entities.pop().filter(|_| entities == before)?;
    earlier.constraints.extend(holds);
    Some((entity, arc, earlier.constraints))
}

/// A recorded parameter, unless it isn't what it should be.
pub(crate) fn parsed<T: DeserializeOwned>(v: Option<&Value>) -> Option<T> {
    serde_json::from_value(v?.clone()).ok()
}

/// Curves that a recorded command keeps by number, unless one is a polygon with a number of sides that none can have: its corners
/// alone could fill the memory. (Only that is checked: a solved line may have no length, and an imported spline any number of
/// points.)
pub(crate) fn recorded_curves(v: Option<&Value>) -> Option<Vec<(u32, SketchEntity)>> {
    let fits = |e: &SketchEntity| !matches!(e, SketchEntity::Polygon { sides, .. } if !(3..=SketchEntity::MAX_SIDES).contains(sides));
    parsed(v).filter(|curves: &Vec<(u32, SketchEntity)>| curves.iter().all(|(_, e)| fits(e)))
}

/// Whether the sketch has links to bodies, or had some that let go and may come back when an earlier step changes.
pub(crate) fn has_links(s: &Session, sketch: ItemId) -> bool {
    let recorded = || s.doc.history.iter().filter(|h| h.sketch == Some(sketch)).flat_map(|h| &h.entries);
    s.doc.sketch(sketch).is_some_and(|k| k.constraints.iter().any(Constraint::on_body))
        || recorded().any(|e| e.params.get("holds").is_some())
}

/// The point that a constraint holds on a body, and what on.
pub(crate) fn body_link(c: &Constraint) -> Option<(Element, Element)> {
    match *c {
        Constraint::Coincident { a, b } | Constraint::Midpoint { a, b }
            if b.on_body() && matches!(a, Element::Point { .. } | Element::Center { .. } | Element::Segment { .. }) =>
        {
            Some((a, b))
        }
        _ => None,
    }
}

/// The point nearest to `p` on the line or circle that a body's edge is a part of. (That's where a link lets it slide.)
fn beyond_ends(edge: Element, p: DVec2) -> Option<DVec2> {
    let Element::BodyEdge { shape, .. } = edge else { return None };
    match shape.entity() {
        SketchEntity::Line { a, b } => Some(a + (p - a).project_onto_normalized((b - a).try_normalize()?)),
        round => {
            let (center, radius) = curve(&round)?;
            Some(center + (p - center).try_normalize()? * radius)
        }
    }
}

/// The point that this constraint has slide along a body's edge, when it's past the edge's end.
fn past_end(entities: &[SketchEntity], c: &Constraint) -> Option<Element> {
    let (a, edge) = body_link(c).filter(|_| matches!(c, Constraint::Coincident { .. }))?;
    let p = point_of(entities, a)?;
    (beyond_ends(edge, p)?.distance(placed(c, p, edge)?) > 1e-6).then_some(a)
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

/// The line that a recorded step (`was` → `to`) makes of `now`, turned as `now` has been since, for a step that left its
/// direction alone or reversed it. Its length changes by as much, in proportion. An end the step left alone stays where it
/// is now, else the middle moves as it did in the step.
fn turned_since(was: &SketchEntity, to: &SketchEntity, now: &SketchEntity) -> Option<SketchEntity> {
    use SketchEntity::Line;
    let (&Line { a: was_a, b: was_b }, &Line { a: to_a, b: to_b }, &Line { a, b }) = (was, to, now) else { return None };
    let (from, along, dir) = ((was_b - was_a).try_normalize()?, to_b - to_a, b - a);
    if from.perp_dot(along.try_normalize()?).abs() > 1e-6 {
        return None;
    }
    let along = dir * (from.dot(along) / was_a.distance(was_b));
    let start = if was_a.distance(to_a) < 1e-6 {
        a
    } else if was_b.distance(to_b) < 1e-6 {
        b - along
    } else {
        a.midpoint(b) + to_a.midpoint(to_b) - was_a.midpoint(was_b) - along / 2.0
    };
    Some(Line { a: start, b: start + along })
}

/// How close two points of these curves are to be at one spot, as for the solver.
fn near(entities: &[SketchEntity]) -> f64 {
    // (Without the centers: a nearly straight arc's is far away.)
    entities.iter().flat_map(|e| points(e).into_iter().take(2)).fold(1.0f64, |m, p| m.max(p.length())) * 1e-7
}

/// The point that "hold" names: `[curve, point]`, or `{"center": [its four sides]}` for a rectangle's middle.
pub(crate) fn held_point(v: &Value) -> Option<Element> {
    if let Some(sides) = v.get("center") {
        let mut lines: [u32; 4] = parsed(Some(sides))?;
        lines.sort_unstable();
        return Some(Element::Center { lines });
    }
    let [entity, index] = parsed(Some(v))?;
    Some(Element::Point { entity, index })
}

/// Whether the element is the end of a line or arc.
fn is_end(entities: &[SketchEntity], el: Element) -> bool {
    let Element::Point { entity, index: 0 | 1 } = el else { return false };
    matches!(entities.get(entity as usize), Some(SketchEntity::Line { .. } | SketchEntity::Arc { .. }))
}

/// The points at the spot of `hold`, itself among them; a rectangle's middle is only itself. None when there's no such
/// point, and for text.
fn joint(entities: &[SketchEntity], hold: Element) -> Vec<Element> {
    let no_text = |e: &SketchEntity| !matches!(e, SketchEntity::Text { .. });
    let spot = match hold {
        Element::Center { lines } if is_rectangle(entities, lines) => return vec![hold],
        Element::Point { entity, .. } if entities.get(entity as usize).is_some_and(no_text) => point_of(entities, hold),
        _ => None,
    };
    let Some(spot) = spot else { return Vec::new() };
    let near = near(entities);
    let there = |(entity, e): (u32, &SketchEntity)| {
        let at_spot = (0..).zip(points(e)).filter(|(_, p)| p.distance(spot) <= near);
        at_spot.map(|(index, _)| Element::Point { entity, index }).collect::<Vec<_>>()
    };
    (0..).zip(entities).filter(|(_, e)| no_text(e)).flat_map(there).collect()
}

/// Whether the end, or one it meets, is held at the origin.
pub(crate) fn at_origin(entities: &[SketchEntity], constraints: &[Constraint], end: Element) -> bool {
    let joint = joint(entities, end);
    constraints.iter().any(|c| on_origin(c, &joint))
}

/// What the point `hold` links to where it was dropped with the rest of its `joint`, and exactly where that is. Nothing
/// when something holds it already, or when another curve's point is there (for the end of a line or arc: another curve).
fn dropped(
    s: &Session,
    sketch: ItemId,
    entities: &[SketchEntity],
    joint: &[Element],
    hold: Element,
    far: bool,
) -> Option<(Constraint, DVec2)> {
    let sk = s.doc.sketch(sketch)?;
    let at = point_of(entities, hold)?;
    let held = match hold {
        Element::Point { entity, index } => !holds_at(entities, &sk.constraints, entity, index).is_empty(),
        _ => sk.constraints.iter().any(|c| match *c {
            Constraint::Coincident { a, b } | Constraint::Midpoint { a, b } => {
                b == hold || (a == hold && !matches!(b, Element::Origin { .. }))
            }
            _ => false,
        }),
    };
    if held {
        return None;
    }
    let is_end = is_end(entities, hold);
    let there = |e: &SketchEntity| {
        let e = std::slice::from_ref(e);
        if is_end { lies_on(e, usize::MAX, at).is_some() } else { shape_links::point_at(e, at).is_some() }
    };
    if (0..).zip(entities).any(|(k, e)| !joint.iter().any(|a| a.curves().contains(&k)) && there(e)) {
        return None;
    }
    let (link, to) = link_at(s, sketch, hold, at, far)?;
    let origin = sk.plane.to_local(DVec3::ZERO);
    let held = sk.constraints.iter().any(|c| on_origin(c, joint));
    // Held on the origin, the point can't go anywhere else.
    let stays = if yields_to_origin(&link) {
        held || at.distance(origin) < 1e-9
    } else {
        held && origin.distance(to) > reach(sk.plane.to_world(to))
    };
    (!stays).then_some((link, to))
}

/// Whether the constraint holds one of these points on the origin.
fn on_origin(c: &Constraint, joint: &[Element]) -> bool {
    matches!(c, Constraint::Coincident { a, b: Element::Origin { .. } } if joint.contains(a))
}

/// The links that were recorded for a point left at `spot` and those it meets, as they are now, and where they take it.
/// `None` when all of them let go, or there were none.
fn placed_again(s: &Session, sketch: ItemId, recorded: &[Constraint], joint: &[Element], spot: DVec2) -> Option<(DVec2, Vec<Constraint>)> {
    let (mut at, mut links) = (None, Vec::new());
    let ours = recorded.iter().filter_map(|c| Some((c, body_link(c)?))).filter(|(_, (a, _))| joint.contains(a));
    // (A point has one link at most.)
    for (c, (a, was)) in ours.take(joint.len()) {
        // As far as the edge went there: an end can have slid past the end of its edge.
        if let Some(b) = now(s, sketch, was)
            && let (Some(from), Some(to)) = (placed(c, spot, was), placed(c, spot, b))
            && let Some(link) = c.with_elements(&[a, b])
        {
            at = at.or(Some(spot + (to - from)));
            links.push(link);
        }
    }
    Some((at?, links))
}

/// The curves with the points of `joint` at `to`.
fn with_joint(entities: &[SketchEntity], joint: &[Element], to: DVec2) -> Vec<SketchEntity> {
    let mut entities = entities.to_vec();
    for &el in joint {
        match el {
            Element::Point { entity, index } => {
                if let Some(e) = entities.get_mut(entity as usize) {
                    *e = with_end(e, index, to);
                }
            }
            Element::Center { lines } => {
                if let Some(sides) = shape_links::moved(&entities, &Shape::Rectangle(lines), &[(el, to)]) {
                    entities = with_curves(&entities, &sides);
                }
            }
            _ => {}
        }
    }
    entities
}

/// The curves with these in place of the ones that have their numbers.
pub(crate) fn with_curves(entities: &[SketchEntity], values: &[(u32, SketchEntity)]) -> Vec<SketchEntity> {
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
    settled(sk, entities, constraints, edits).is_some()
}

/// The curves once all constraints hold after an edit of the sketch; `None` when they can't, or a curve edited loses its
/// length.
fn settled(sk: &Sketch, entities: &[SketchEntity], constraints: &[Constraint], edits: &[(u32, SketchEntity)]) -> Option<Vec<SketchEntity>> {
    if !whole(entities, edits) {
        return None;
    }
    follow(&sk.entities, entities, constraints).filter(|es| whole(es, edits))
}

/// The parameters of an edit that only a replay uses: the curves as they were before it, the links that the dropped point
/// and those it meets had after it (and the sizes to a body's edge that it changed), the sizes it changed, the points it put on ones that stayed where they were, and
/// whether it has curves of a shape that moves as a whole: a rectangle or slot, or another one that is linked to a body or on
/// another curve's point. (Of such a shape "joins" has all points that are on another curve's, moved or not, "still" the sides
/// that didn't move as a rectangle or slot that wasn't edited has them too, and "past" the linked points that were past the
/// end of their edge.)
///
/// "joins" has three forms: `[end, other curve, its point]` for a line or arc drawn (see [`record`]), `[point, other point]`,
/// both an [`Element`], for any other shape drawn (see [`shape_links::draw`]), and here, for edits and constraints,
/// `[curve, point, other curve, its point]`.
const EDITED: [&str; 7] = ["was", "holds", "sizes", "joins", "whole", "still", "past"];

/// The parameters of a constraint that only a replay uses: the curves it moved as they were before and after it, the elements
/// of a dimension to a body's edge, the value an angle was left at, and "joins", "whole", "still" and "past" as in
/// [`EDITED`], for shapes only. One that moved nothing has just "whole".
const CONSTRAINED: [&str; 8] = ["was", "to", "holds", "joins", "whole", "still", "past", "left"];

/// The sketch's curves and constraints after a command, not solved yet.
type Edited = (Vec<SketchEntity>, Vec<Constraint>);

/// Puts the curves `edits` (by number, all there) in the sketch; with "hold", the point dropped links to what it's on of a
/// body, and with "keep_sizes" (as drags send it) their dimensions keep their values. A replay moves only what the
/// edit moved, by what [`record_solved`] kept.
pub(crate) fn edit(s: &mut Session, p: &Params, sketch: ItemId, edits: &[(u32, SketchEntity)]) -> Result<()> {
    let no_sketch = || EngineError::BadParams(format!("no sketch {}", sketch.0));
    let ([was, holds, sizes, joins, mark, still, past], hold) = (EDITED.map(|k| p.raw(k)), p.raw("hold").filter(|v| !v.is_null()));
    let end = hold.and_then(held_point);
    let keep = p.bool_or("keep_sizes", false);
    let sk = s.doc.sketch(sketch).ok_or_else(no_sketch)?;
    let given = with_curves(&sk.entities, edits);
    let edited = if s.links_off {
        None
    } else if s.replaying {
        let links: Option<Vec<Constraint>> = parsed(holds);
        // (The sizes to a body's edge are taken from the links, which name the edges as they are numbered now.)
        let on_edges: Vec<Constraint> = links.iter().flatten().filter(|c| body_link(c).is_none()).cloned().collect();
        let sizes = parsed(sizes).map(|mut sizes: Vec<Constraint>| {
            sizes.retain(|c| on_edges.is_empty() || !c.on_body());
            sizes.extend(on_edges);
            sizes
        });
        let held = end.zip(links);
        // (Any other point than the end of a line or arc was dropped with its whole shape.)
        let dropped = held.as_ref().filter(|(end, _): &&(Element, Vec<Constraint>)| is_whole(mark) || !is_end(&given, *end));
        let dropped = dropped.map(|(end, links)| (*end, &links[..]));
        let joins = joins_in(&sk.entities, joins);
        Left::new(sk, edits, &joins, is_whole(mark), [was, still, past], dropped)
            .and_then(|left| Some(edited_again(s, sk, left.carried()?, &left, joins, sizes, held, keep)))
            .map(|(es, cs)| (if is_whole(mark) { only_moved(&es, &cs) } else { None }.unwrap_or(es), cs))
    } else if hold.is_some() {
        // (A rectangle's middle may be one only until this edit: then it can't link.)
        let there = |end: &Element| !joint(&given, *end).is_empty() || !joint(&sk.entities, *end).is_empty();
        let Some(end) = end.filter(there) else {
            let what = "'hold' must be a point of a curve: [element, point], or a rectangle's middle: {\"center\": [its four lines]}";
            return Err(EngineError::BadParams(what.into()));
        };
        dropped_on(s, sk, edits, &given, end, [keep, p.bool_or("far", false)])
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

/// The sketch with the point `hold`, dropped with the rest of its joint, linked to what's there, if everything can hold
/// with that and its shape is the same as without. `keep` leaves the dimensions' values as they are and `far` lets it link
/// to edges off the plane.
fn dropped_on(
    s: &Session,
    sk: &Sketch,
    edits: &[(u32, SketchEntity)],
    given: &[SketchEntity],
    hold: Element,
    [keep, far]: [bool; 2],
) -> Option<Edited> {
    let before = joint(&sk.entities, hold);
    let joint: Vec<Element> = joint(given, hold).into_iter().filter(|a| before.contains(a)).collect();
    if !joint.contains(&hold) {
        return None;
    }
    let (link, to) = dropped(s, sk.id, given, &joint, hold, far)?;
    let (entities, mut constraints) = (with_joint(given, &joint, to), sk.constraints.clone());
    constraints.retain(|c| !on_origin(c, &joint));
    if !keep {
        keep_sizes(&mut constraints, &entities, edits);
    }
    let shape = Shapes::new(given, &constraints).at(hold);
    let without = shape.and_then(|shape| Some((shape, follow(&sk.entities, given, &constraints)?)));
    constraints.push(link);
    let with = settled(sk, &entities, &constraints, edits)?;
    if let Some((shape, without)) = without {
        // (A corner that wasn't dropped goes as far as the others together.)
        let near = |(p, q): (DVec2, DVec2)| p.distance(q) <= 3.0 * reach(sk.plane.to_world(p));
        let both = |k: &u32| without.get(*k as usize).zip(with.get(*k as usize));
        if !shape.curves().iter().filter_map(both).all(|(a, b)| points(a).into_iter().zip(points(b)).all(near)) {
            return None;
        }
    }
    Some((entities, constraints))
}

/// Whether a recorded command is marked "whole" (see [`EDITED`]).
fn is_whole(mark: Option<&Value>) -> bool {
    mark == Some(&Value::Bool(true))
}

/// The shapes that these elements are of, each once. Where rectangles touch, their middles tell best whose side a line is,
/// so these count first.
fn shapes_of(entities: &[SketchEntity], constraints: &[Constraint], mut els: Vec<Element>) -> Vec<Shape> {
    els.sort_by_key(|el| !matches!(el, Element::Center { .. }));
    let (all, mut seen, mut shapes) = (Shapes::new(entities, constraints), HashSet::new(), Vec::new());
    for el in els {
        if !el.curves().iter().any(|k| seen.contains(k))
            && let Some(shape) = all.at(el)
        {
            seen.extend(shape.curves().iter().copied());
            shapes.push(shape);
        }
    }
    shapes
}

/// These shapes, each with whether one of the `linked` points can move it. (A point that can't move any shape, like the end of
/// a slot's side, counts for those that have its curve.)
fn with_links(shapes: Vec<Shape>, linked: impl Iterator<Item = Element>) -> Vec<(Shape, bool)> {
    let mut having: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, shape) in shapes.iter().enumerate() {
        shape.curves().iter().for_each(|k| having.entry(*k).or_default().push(i));
    }
    let mut is_linked = vec![false; shapes.len()];
    for el in linked {
        let with_curve = || el.curves().into_iter().filter_map(|k| having.get(&k)).flatten().copied();
        let moved: Vec<usize> = with_curve().filter(|i| shapes[*i].has(el)).collect();
        let any = !moved.is_empty() || matches!(el, Element::Center { .. });
        moved.into_iter().chain(with_curve().filter(|_| !any)).for_each(|i| is_linked[i] = true);
    }
    shapes.into_iter().zip(is_linked).collect()
}

/// Of these shapes (and whether each is linked to a body) those that are moved whole, by turn (see [`turns_of`]): all
/// rectangles and slots, which would come apart otherwise, and of the others the linked ones and those that are `on` something.
/// Each with whether a replay looks for its place: when it's linked, `on` something, or has a curve of one of these before it.
fn whole_shapes(shapes: &[(Shape, bool)], turns: &[usize], on: impl Fn(&Shape) -> bool) -> Vec<(Shape, bool)> {
    let mut by_turn: Vec<_> = turns.iter().zip(shapes).collect();
    by_turn.sort_unstable_by_key(|(turn, _)| **turn);
    let (mut whole, mut curves) = (Vec::new(), HashSet::new());
    for (_, (shape, linked)) in by_turn {
        let goes = *linked || on(shape) || shape.curves().iter().any(|k| curves.contains(k));
        if goes {
            curves.extend(shape.curves().iter().copied());
        }
        if goes || !matches!(shape, Shape::One(_)) {
            whole.push((*shape, goes));
        }
    }
    whole
}

/// The groups of shapes with each after those that `joins` have it on and after the first one that has a curve of its own
/// too (but for those that are `still`), and at the end those on each other in a loop or on one of these, whose curves are given
/// too: nothing tells where such a join would take them.
fn in_order(shapes: Vec<Vec<Shape>>, joins: &[[u32; 4]], still: &HashSet<u32>) -> (Vec<Vec<Shape>>, HashSet<u32>) {
    let curves = |i: usize| shapes[i].iter().flat_map(Shape::curves);
    let mut of: HashMap<u32, usize> = HashMap::new();
    for i in 0..shapes.len() {
        for k in curves(i).filter(|k| !still.contains(k)) {
            of.entry(*k).or_insert(i);
        }
    }
    let on_others = joins.iter().filter_map(|[k, _, other, _]| {
        let i = *of.get(k)?;
        Some((i, *of.get(other).filter(|_| !curves(i).any(|k| k == other))?))
    });
    let sharing = (0..shapes.len()).flat_map(|i| curves(i).filter_map(|k| of.get(k)).map(move |on| (i, *on)));
    let (mut waits, mut on_it) = (vec![0usize; shapes.len()], vec![Vec::new(); shapes.len()]);
    for (i, on) in on_others.chain(sharing).filter(|(i, on)| i != on) {
        waits[i] += 1;
        on_it[on].push(i);
    }
    let mut order: Vec<usize> = (0..shapes.len()).filter(|i| waits[*i] == 0).collect();
    let mut next = 0;
    while let Some(&on) = order.get(next) {
        for &i in &on_it[on] {
            waits[i] -= 1;
            if waits[i] == 0 {
                order.push(i);
            }
        }
        next += 1;
    }
    let looped: Vec<usize> = (0..shapes.len()).filter(|i| waits[*i] > 0).collect();
    let curves = looped.iter().flat_map(|i| curves(*i)).copied().collect();
    (order.into_iter().chain(looped).map(|i| shapes[i].clone()).collect(), curves)
}

/// The recorded "joins", as `[curve, point, other curve, its point]`: one for each point at most, and only between points
/// that are there.
fn joins_in(entities: &[SketchEntity], recorded: Option<&Value>) -> Vec<[u32; 4]> {
    let count: Vec<usize> = entities.iter().map(|e| points(e).len()).collect();
    let there = |k: u32, index: u32| count.get(k as usize).is_some_and(|n| (index as usize) < *n);
    // (A middle counts as a line's third point: see [`Shape::key`].)
    let middle = |k: u32, index: u32| index == 2 && matches!(entities.get(k as usize), Some(SketchEntity::Line { .. }));
    let mut joins: Vec<[u32; 4]> = parsed(recorded).unwrap_or_default();
    let mut seen = HashSet::new();
    joins.retain(|&[k, index, other, point]| (there(k, index) || middle(k, index)) && there(other, point) && seen.insert([k, index]));
    joins
}

/// The points that these constraints hold on a body.
fn linked_points(constraints: &[Constraint]) -> impl Iterator<Item = Element> + '_ {
    constraints.iter().filter_map(|c| Some(body_link(c)?.0))
}

/// The dropped joint and its place.
type Dropped<'a> = Option<(&'a [Element], DVec2)>;

/// Where points of a shape go, and how many there are up to the end of the first and second kind (see [`Left::goes`]).
type Goes = (Vec<(Element, DVec2)>, [usize; 2]);

/// Whether this constraint is there and holds.
fn has_hold((entities, constraints): &Edited, c: &Constraint) -> bool {
    let size = c.elements().iter().filter_map(|el| point_of(entities, *el)).fold(1.0, |m: f64, p| m.max(p.length()));
    constraints.contains(c) && error(entities, std::slice::from_ref(c)) <= size * 1e-6
}

/// What a recorded command did to some of a sketch's curves, which may be elsewhere now.
struct Left<'a> {
    now: &'a [SketchEntity],
    /// The sketch's curves with those the command changed as they were before it, and as it left them.
    was: Vec<SketchEntity>,
    given: Vec<SketchEntity>,
    /// The curves it changed, as it left them.
    edits: &'a [(u32, SketchEntity)],
    /// The shapes among these that go to their places whole, keeping the size it left them with, and all their curves.
    shapes: Vec<Shape>,
    whole: BTreeSet<u32>,
    /// The curves of the other rectangles and slots among these: nothing takes them anywhere, so they stay as it left them.
    as_left: HashSet<u32>,
    /// The sides of these that stayed, and the rectangles and slots it left alone that have them too.
    still: HashSet<u32>,
    beside: Vec<Shape>,
    /// Its linked points that were past the end of their edge.
    past: HashSet<Element>,
    /// The points it had on others, by curve: which point, and the other curve and its point.
    joins: HashMap<u32, Vec<[u32; 3]>>,
    /// The lines with an angle.
    angled: HashSet<u32>,
}

impl<'a> Left<'a> {
    /// `None` when the recorded curves before and after it don't go together. With `whole`, its shapes move whole as
    /// [`whole_shapes`] has it, and the one of the point `dropped` (with the links it had then) always does.
    fn new(
        sk: &'a Sketch,
        edits: &'a [(u32, SketchEntity)],
        joins: &[[u32; 4]],
        whole: bool,
        [was, still, past]: [Option<&Value>; 3],
        dropped: Option<(Element, &[Constraint])>,
    ) -> Option<Self> {
        let was = recorded_curves(was).filter(|was| was.iter().map(|w| w.0).eq(edits.iter().map(|e| e.0)))?;
        let given = with_curves(&sk.entities, edits);
        let edited: BTreeSet<u32> = edits.iter().map(|(k, _)| *k).collect();
        let mut els: Vec<Element> = dropped.iter().map(|(el, _)| *el).collect();
        let joint: HashSet<Element> = els.iter().flat_map(|el| joint(&given, *el)).collect();
        let links = || linked_points(&sk.constraints).chain(linked_points(dropped.map_or(&[][..], |(_, links)| links)));
        if whole {
            els.extend(links());
            els.extend(edited.iter().map(|&entity| Element::Curve { entity }));
        }
        let was = with_curves(&sk.entities, &was);
        let mut still: HashSet<u32> = parsed(still).unwrap_or_default();
        still.retain(|k| edited.contains(k) && was.get(*k as usize) == given.get(*k as usize));
        els.retain(|el| el.curves().iter().all(|k| edited.contains(k)) && el.curves().iter().any(|k| !still.contains(k)));
        let shapes = with_links(shapes_of(&given, &sk.constraints, els), links());
        let joined: HashSet<u32> = joins.iter().map(|j| j[0]).collect();
        let met = |shape: &Shape| shape.keys(&given).iter().any(|(key, _)| shape.key(*key).is_some_and(|el| joint.contains(&el)));
        let turns = recorded_turns(&was, &given, &shapes, joins, &still);
        let mut shapes =
            whole_shapes(&shapes, &turns, |shape| shape.curves().iter().any(|k| joined.contains(k) || still.contains(k)) || met(shape));
        shapes.retain(|(shape, _)| shape.curves().iter().all(|k| edited.contains(k)));
        let (shapes, others): (Vec<_>, Vec<_>) = shapes.into_iter().partition(|(_, goes)| *goes);
        let as_left = others.iter().flat_map(|(shape, _)| shape.curves()).copied().collect();
        let (shapes, looped) = in_order(shapes.into_iter().map(|(shape, _)| vec![shape]).collect(), joins, &still);
        let shapes = shapes.concat();
        let whole: BTreeSet<u32> = shapes.iter().flat_map(Shape::curves).copied().collect();
        still.retain(|k| whole.contains(k));
        let beside = beside(&sk.entities, &sk.constraints, &shapes, |k| !edited.contains(&k) || still.contains(&k), &edited);
        let mut by_curve: HashMap<u32, Vec<[u32; 3]>> = HashMap::new();
        for &[k, index, other, point] in joins.iter().filter(|j| !(looped.contains(&j[0]) && looped.contains(&j[2]))) {
            by_curve.entry(k).or_default().push([index, other, point]);
        }
        let past = parsed(past).unwrap_or_default();
        let angles = sk.constraints.iter().filter(|c| matches!(c, Constraint::Angle { .. }));
        let angled = angles.flat_map(Constraint::entities).collect();
        Some(Left { now: &sk.entities, was, given, edits, shapes, whole, as_left, still, beside, past, joins: by_curve, angled })
    }

    /// The sketch's curves with what the command made of them: whole shapes just as it left them (but for the sides of shapes
    /// it left alone), and of the others only what it moved. `None` when one isn't there. A line with an angle turns with it,
    /// and what the command left joined to its ends comes along: from a line put askew, the solver could find the other angle
    /// that the two sides make.
    fn carried(&self) -> Option<Vec<SketchEntity>> {
        let near = near(self.now);
        let mut entities = self.now.to_vec();
        let alone = |k: &u32| !self.whole.contains(k) && !self.as_left.contains(k);
        let mut moved: Vec<(DVec2, DVec2)> = Vec::new();
        for (k, to) in self.edits.iter().filter(|(k, _)| !self.still.contains(k)) {
            let slot = entities.get_mut(*k as usize)?;
            let was = self.was.get(*k as usize)?;
            let turned = if alone(k) && self.angled.contains(k) { turned_since(was, to, slot).filter(sound) } else { None };
            if let Some(line) = &turned {
                moved.extend(points(to).into_iter().zip(points(line)));
            }
            let part = turned.or_else(|| alone(k).then(|| carried(was, to, slot)));
            *slot = part.filter(sound).unwrap_or_else(|| to.clone());
        }
        if moved.is_empty() {
            return Some(entities);
        }
        let others = self.edits.iter().filter(|(k, e)| alone(k) && !self.still.contains(k) && !matches!(e, SketchEntity::Text { .. }));
        for (k, to) in others {
            let slot = entities.get_mut(*k as usize)?;
            for (index, at) in (0..).zip(points(to)) {
                if let Some((_, spot)) = moved.iter().find(|(from, _)| from.distance(at) <= near) {
                    *slot = Some(with_end(slot, index, *spot)).filter(sound).unwrap_or_else(|| slot.clone());
                }
            }
        }
        Some(entities)
    }

    /// The points of the shape that the constraints hold on a body or the origin, and where that puts them: one that can slide
    /// goes to the nearest place on its edge, from where it is now when the command didn't move it. One that was `past` the
    /// edge's end stays so.
    fn held(&self, constraints: &[Constraint], shape: &Shape) -> Vec<(Element, DVec2)> {
        let left_at = |el: Element| {
            let (was, to) = (point_of(&self.was, el)?, point_of(&self.given, el)?);
            if was.distance(to) < 1e-6 { point_of(self.now, el) } else { Some(to) }
        };
        let links = constraints.iter().filter_map(|c| {
            let (a, b) = body_link(c).filter(|(a, _)| shape.has(*a))?;
            let at = left_at(a)?;
            let beyond = if self.past.contains(&a) { beyond_ends(b, at) } else { None };
            Some((a, beyond.or_else(|| placed(c, at, b))?))
        });
        links.chain(shape_links::on_the_origin(constraints, shape)).collect()
    }

    /// Where the points of the shape go: those of its curves that are `settled`, as another shape has them too and went to its
    /// place before; those [`Left::held`]; and the one of the `dropped` joint, which goes to its place, and those that were on
    /// another curve's point, where `entities` have it. Also how many there are up to the end of the first and second kind.
    fn goes(&self, entities: &[SketchEntity], constraints: &[Constraint], shape: &Shape, settled: &HashSet<u32>, dropped: Dropped) -> Goes {
        let is_settled = |el: &Element| matches!(el, Element::Point { entity, .. } if settled.contains(entity));
        let mut to = Vec::new();
        for &entity in shape.curves().iter().filter(|k| settled.contains(k)) {
            for (index, p) in (0..).zip(entities.get(entity as usize).map(points).unwrap_or_default()) {
                let el = Element::Point { entity, index };
                if shape.has(el) {
                    to.push((el, p));
                } else if let Some(center) = shape.center_beside(el)
                    && let (Some(from), Some(center_from)) = (point_of(&self.given, el), point_of(&self.given, center))
                {
                    to.push((center, center_from + (p - from)));
                }
            }
        }
        let shared = to.len();
        to.extend(self.held(constraints, shape).into_iter().filter(|(el, _)| !is_settled(el)));
        let count = to.len();
        if let Some((joint, at)) = dropped {
            let mut ours = to[shared..].iter_mut().filter(|(el, _)| joint.contains(el)).peekable();
            if ours.peek().is_some() {
                ours.for_each(|(_, p)| *p = at);
            } else {
                to.extend(joint.iter().find(|el| shape.has(**el) && !is_settled(el)).map(|el| (*el, at)));
            }
        }
        let known: HashSet<Element> = to.iter().map(|(el, _)| *el).collect();
        // (Not on a shape that isn't at its place yet.)
        let there = |k: &u32| !shape.curves().contains(k) && (!self.whole.contains(k) || settled.contains(k));
        for &k in shape.curves().iter().filter(|k| !settled.contains(k)) {
            for &[index, other, point] in self.joins.get(&k).into_iter().flatten().filter(|j| there(&j[1])) {
                if let Some(el) = shape.key([k, index]).filter(|el| !known.contains(el))
                    && let Some(p) = point_of(entities, Element::Point { entity: other, index: point })
                {
                    to.push((el, p));
                }
            }
        }
        (to, [shared, count])
    }

    /// Whether the shape, if it's a rectangle, is one still in `entities`, and not turned: what lies in line along its sides does
    /// so still.
    fn is_kept(&self, entities: &[SketchEntity], shape: &Shape) -> bool {
        let Shape::Rectangle(lines) = shape else { return true };
        // (The sides of one that the command left alone may be elsewhere in `given`.)
        let was = if self.shapes.contains(shape) { &self.given } else { self.now };
        let ends = |es: &[SketchEntity]| -> Vec<DVec2> { lines.iter().filter_map(|k| es.get(*k as usize)).flat_map(points).collect() };
        let (was, now, near) = (ends(was), ends(entities), near(was));
        let Some(u) = was.first().zip(was.get(1)).and_then(|(a, b)| (*b - *a).try_normalize()) else { return false };
        let in_line = |es: &[DVec2], [i, j]: [usize; 2], axis: DVec2, by: f64| (es[i] - es[j]).dot(axis).abs() <= by;
        let kept =
            |i: usize, j: usize, axis: DVec2| !in_line(&was, [i, j], axis, near) || in_line(&now, [i, j], axis, reach(now[i].extend(0.0)));
        was.len() == now.len() && (0..was.len()).all(|i| (0..i).all(|j| kept(i, j, u) && kept(i, j, u.perp())))
    }

    /// The curves with each shape where `place` puts it, in turn. It gets the curves with the shape as the command left it, the
    /// shape, where its points go (see [`Left::goes`]) and the curves that are at their places, and gives none when the shape
    /// can't go there: then it stays as it was left, and when it shares a curve with one before it, none of them can go to
    /// their places. The constraints are those it has left then.
    ///
    /// When that costs a link, shapes that share sides are fitted together instead, if that `holds` and keeps more of them.
    fn each_placed(
        &self,
        entities: &[SketchEntity],
        constraints: &[Constraint],
        dropped: Dropped,
        place: impl Fn(&[SketchEntity], &mut Vec<Constraint>, &Shape, &Goes, &HashSet<u32>) -> Option<Vec<SketchEntity>>,
        holds: impl Fn(&Edited) -> bool,
    ) -> Option<Edited> {
        let mut settled = self.still.clone();
        let start = (entities.to_vec(), constraints.to_vec());
        let in_turn = self.in_turn(start.clone(), &self.shapes, &mut settled, dropped, &place).filter(&holds);
        let all: Vec<Constraint> = constraints.iter().filter(|c| body_link(c).is_some()).cloned().collect();
        let kept = |edited: &Edited| all.iter().filter(|c| has_hold(edited, c)).count();
        let count = in_turn.as_ref().map(&kept);
        if count == Some(all.len())
            || (self.still.is_empty() && self.whole.len() == self.shapes.iter().map(|shape| shape.curves().len()).sum::<usize>())
        {
            return in_turn;
        }
        // The other rectangles and slots: those that share a side with these may have to go along.
        let rest = without(self.now, |k| self.whole.contains(&k) && !self.still.contains(&k));
        let mut others = shapes_of(&rest, constraints, (0..rest.len() as u32).map(|entity| Element::Curve { entity }).collect());
        others.retain(|shape| !matches!(shape, Shape::One(_)));
        let (mut edited, mut settled) = (Some(start), self.still.clone());
        for group in self.groups(&others) {
            let Some(before) = edited.take() else { break };
            let ours = |c: &Constraint| body_link(c).is_some_and(|(a, _)| group.iter().any(|shape| shape.has(a)));
            let links: Vec<Constraint> = before.1.iter().filter(|c| ours(c)).cloned().collect();
            let mut after = settled.clone();
            let in_turn = self.in_turn(before.clone(), &group, &mut after, dropped, &place);
            edited = match in_turn {
                Some(edited) if links.iter().all(|c| has_hold(&edited, c)) => Some(edited),
                in_turn => self.together(&before, &group, &others, &settled, dropped).map(|es| (es, before.1)).or(in_turn),
            };
            settled.extend(group.iter().flat_map(Shape::curves));
        }
        let together = edited.filter(|edited| Some(kept(edited)) > count && holds(edited));
        together.or(in_turn)
    }

    /// These shapes placed one after the other (see [`Left::each_placed`]), which are `settled` then.
    fn in_turn(
        &self,
        (mut entities, mut constraints): Edited,
        shapes: &[Shape],
        settled: &mut HashSet<u32>,
        dropped: Dropped,
        place: impl Fn(&[SketchEntity], &mut Vec<Constraint>, &Shape, &Goes, &HashSet<u32>) -> Option<Vec<SketchEntity>>,
    ) -> Option<Edited> {
        for (i, shape) in shapes.iter().enumerate() {
            let shares = |other: &Shape| other.curves().iter().any(|k| shape.curves().contains(k));
            let to = self.goes(&entities, &constraints, shape, settled, dropped);
            if shape.curves().iter().any(|k| settled.contains(k)) {
                let as_left: Vec<_> = self.edits.iter().filter(|(k, _)| shape.curves().contains(k)).cloned().collect();
                let start = with_curves(&entities, &as_left);
                let mut sharing = self.beside.iter().chain(&shapes[..i]).filter(|other| shares(other)).chain([shape]);
                entities =
                    place(&start, &mut constraints, shape, &to, settled).filter(|es| sharing.all(|shape| self.is_kept(es, shape)))?;
            } else if let Some(placed) = place(&entities, &mut constraints, shape, &to, settled) {
                entities = placed;
            }
            settled.extend(shape.curves());
        }
        Some((entities, constraints))
    }

    /// The shapes by those that share sides, also by way of `others` that the command left alone, in the order they're placed.
    fn groups(&self, others: &[Shape]) -> Vec<Vec<Shape>> {
        let all: Vec<&Shape> = self.shapes.iter().chain(others).collect();
        let mut having: HashMap<u32, Vec<usize>> = HashMap::new();
        for (i, shape) in all.iter().enumerate() {
            shape.curves().iter().for_each(|k| having.entry(*k).or_default().push(i));
        }
        let (mut seen, mut groups) = (vec![false; all.len()], Vec::new());
        for first in 0..self.shapes.len() {
            if std::mem::replace(&mut seen[first], true) {
                continue;
            }
            let (mut group, mut next) = (vec![first], 0);
            while let Some(&on) = group.get(next) {
                let sharing = all[on].curves().iter().filter_map(|k| having.remove(k)).flatten();
                group.extend(sharing.filter(|i| !std::mem::replace(&mut seen[*i], true)));
                next += 1;
            }
            group.retain(|i| *i < self.shapes.len());
            group.sort_unstable();
            groups.push(group.into_iter().map(|i| self.shapes[i]).collect());
        }
        let joins: Vec<[u32; 4]> =
            self.joins.iter().flat_map(|(k, on)| on.iter().map(|[i, other, point]| [*k, *i, *other, *point])).collect();
        in_order(groups, &joins, &self.still).0
    }

    /// The curves with these shapes, which share sides, fitted to all their places at once: stretched along their sides, and
    /// what that doesn't settle solved, also by moving `others` that the command left alone. None when a rectangle would come
    /// apart or turn, or a line turn around.
    fn together(
        &self,
        (entities, constraints): &Edited,
        group: &[Shape],
        others: &[Shape],
        settled: &HashSet<u32>,
        dropped: Dropped,
    ) -> Option<Vec<SketchEntity>> {
        let curves: BTreeSet<u32> = group.iter().flat_map(Shape::curves).copied().collect();
        if group.len() < 2 && curves.iter().all(|k| !self.still.contains(k)) {
            return None;
        }
        let at_place = |k: &u32| !self.whole.contains(k) || settled.contains(k) || curves.contains(k);
        let constraints: Vec<Constraint> = constraints.iter().filter(|c| c.entities().iter().all(at_place)).cloned().collect();
        let rectangles = || self.shapes.iter().chain(others).filter(|shape| matches!(shape, Shape::Rectangle(_)));
        // Only what hangs together with these by sides, constraints and points at one spot, as the solver starts from `start`: a
        // sketch can have thousands of other curves.
        let tied = |start: &[SketchEntity]| {
            let sharing = self.shapes.iter().chain(others).map(|shape| shape.curves().iter().copied().collect());
            let reached = tied_to(&curves, sharing.chain(constraints.iter().map(Constraint::entities)).chain(touching(start)));
            let mut tied: Vec<Constraint> = constraints.iter().filter(|c| !c.entities().is_disjoint(&reached)).cloned().collect();
            // Rectangles stay level: only their sides along the axes of the sketch can be held so.
            for &entity in rectangles().flat_map(Shape::curves).filter(|k| reached.contains(k)).collect::<BTreeSet<_>>() {
                let a = Element::Segment { entity, index: 0 };
                let Some((p, q)) = segment_of(if curves.contains(&entity) { &self.given } else { entities }, a) else { continue };
                let turned = (q - p).normalize_or_zero().abs();
                if turned.y < 1e-9 {
                    tied.push(Constraint::Horizontal { a });
                } else if turned.x < 1e-9 {
                    tied.push(Constraint::Vertical { a });
                }
            }
            tied
        };
        let left: Vec<(u32, SketchEntity)> = self.edits.iter().filter(|(k, _)| curves.contains(k)).cloned().collect();
        let left = with_curves(entities, &left);
        let goes: Vec<Goes> = group.iter().map(|shape| self.goes(entities, &constraints, shape, settled, dropped)).collect();
        // (Off the points they were put on rather than off their links.)
        [true, false].into_iter().find_map(|on_others| {
            let (mut to, mut locks) = (Vec::new(), Vec::new());
            for (all, [_, held]) in &goes {
                let (linked, on) = all.split_at(*held);
                to.extend_from_slice(linked);
                if on_others {
                    to.extend_from_slice(on);
                    locks.extend(on.iter().map(|&(a, at)| Constraint::LockPoint { a, at }));
                }
            }
            let shared = || goes.iter().flat_map(|(to, [shared, _])| to[..*shared].to_vec()).collect::<Vec<_>>();
            let start = shape_links::stretched(&left, group, &to).or_else(|| shape_links::stretched(&left, group, &shared()))?;
            let start = self.taken_along(start, &curves);
            let mut constraints = tied(&start);
            constraints.extend(locks);
            if unknowns(&start, &constraints) > MAX_UNKNOWNS {
                return None;
            }
            let now = solve(&start, &constraints, &BTreeSet::new())?;
            let same_way = |k: &u32| {
                let of = |es: &[SketchEntity]| segment_of(es, Element::Segment { entity: *k, index: 0 }).map(|(p, q)| q - p);
                of(&start).zip(of(&now)).is_some_and(|(was, now)| was.dot(now) > 0.0)
            };
            rectangles().all(|shape| self.is_kept(&now, shape) && shape.curves().iter().all(same_way)).then_some(now)
        })
    }

    /// The curves with the shape moved to where these points of it are given. What the command left at one of its points
    /// goes along. `None` when it can't be fitted to them.
    fn with_shape(
        &self,
        entities: &[SketchEntity],
        constraints: &[Constraint],
        shape: &Shape,
        to: &[(Element, DVec2)],
    ) -> Option<Vec<SketchEntity>> {
        Some(self.taken_along(shape_links::placed(entities, constraints, shape, to)?, shape.curves()))
    }

    /// The curves with what the command left at a point of these `whole` ones where that is now.
    fn taken_along<'k>(&self, mut entities: Vec<SketchEntity>, whole: impl IntoIterator<Item = &'k u32> + Copy) -> Vec<SketchEntity> {
        let near = near(&self.given);
        let of = |es: &[SketchEntity]| -> Vec<DVec2> { whole.into_iter().filter_map(|k| es.get(*k as usize)).flat_map(points).collect() };
        let places: Vec<(DVec2, DVec2)> = of(&self.given).into_iter().zip(of(&entities)).collect();
        for (k, e) in self.edits.iter().filter(|(k, e)| !self.whole.contains(k) && !matches!(e, SketchEntity::Text { .. })) {
            let met = |p: DVec2| places.iter().find(|(q, _)| q.distance(p) <= near).map(|(_, to)| *to);
            let mut ends: Vec<(u32, DVec2)> = (0..).zip(points(e)).filter_map(|(i, p)| Some((i, met(p)?))).collect();
            if matches!(e, SketchEntity::Arc { .. }) && ends.len() > 1 {
                // (Its ends take its center along.)
                ends.retain(|(i, _)| *i < 2);
            }
            let Some(slot) = entities.get_mut(*k as usize) else { continue };
            let along = ends.into_iter().fold(slot.clone(), |e, (i, to)| with_end(&e, i, to));
            if sound(&along) {
                *slot = along;
            }
        }
        entities
    }
}

/// The curves moved to where these constraints hold without a new size or direction for any rectangle or slot, if there's such a
/// place: just the linked ones when that's enough. `None` also when all hold already.
pub(crate) fn only_moved(entities: &[SketchEntity], constraints: &[Constraint]) -> Option<Vec<SketchEntity>> {
    let size = entities.iter().flat_map(points).fold(1.0f64, |m, p| m.max(p.length()));
    let off = constraints.iter().filter(|c| error(entities, std::slice::from_ref(*c)) > size * 1e-9);
    let off: BTreeSet<u32> = off.flat_map(Constraint::entities).collect();
    if off.is_empty() {
        return None;
    }
    let all = (0..entities.len() as u32).map(|entity| Element::Curve { entity }).collect();
    let shapes = with_links(shapes_of(entities, constraints, all), linked_points(constraints));
    let ties = shapes.iter().map(|(shape, _)| shape.curves().iter().copied().collect());
    let reached = tied_to(&off, ties.chain(constraints.iter().map(Constraint::entities)).chain(touching(entities)));
    let shapes = || shapes.iter().filter(|(shape, _)| shape.curves().iter().any(|k| reached.contains(k)));
    let rigid: Vec<Constraint> = shapes().flat_map(|(shape, _)| shape_links::rigid(entities, shape)).collect();
    if rigid.is_empty() {
        return None;
    }
    let ours = constraints.iter().filter(|c| !c.entities().is_disjoint(&reached)).cloned();
    let constraints: Vec<Constraint> = ours.chain(rigid).collect();
    if unknowns(entities, &constraints) > MAX_UNKNOWNS {
        return None;
    }
    let mut linked: BTreeSet<u32> = linked_points(&constraints).flat_map(Element::curves).collect();
    linked.extend(shapes().filter(|(_, linked)| *linked).flat_map(|(shape, _)| shape.curves()));
    let others = (0..entities.len() as u32).filter(|k| !linked.contains(k)).collect();
    solve(entities, &constraints, &others).or_else(|| solve(entities, &constraints, &BTreeSet::new()))
}

/// Has a recorded constraint, now in the sketch, only move shapes from where the curves `start`ed when that's possible (see
/// [`only_moved`]), as its own solve may resize them.
pub(crate) fn only_move(s: &mut Session, p: &Params, sketch: ItemId, start: &[SketchEntity]) {
    if s.replaying
        && !s.links_off
        && is_whole(p.raw("whole"))
        && let Some(sk) = s.doc.sketch_mut(sketch)
        && let Some(moved) = only_moved(start, &sk.constraints)
    {
        sk.entities = moved;
    }
}

/// The most numbers that [`Left::together`] and [`only_moved`] solve for: 128 rectangles on their own, or a grid of 15 by 15
/// cells (1920). The solver's two tables of them take 64 MB then.
const MAX_UNKNOWNS: usize = 2048;

/// These curves and those tied to them, also by way of others: each of the `ties` has curves that go together.
fn tied_to(curves: &BTreeSet<u32>, ties: impl Iterator<Item = BTreeSet<u32>>) -> BTreeSet<u32> {
    let mut having: HashMap<u32, Vec<usize>> = HashMap::new();
    let mut ties: Vec<BTreeSet<u32>> = ties.collect();
    for (i, tie) in ties.iter().enumerate() {
        tie.iter().for_each(|k| having.entry(*k).or_default().push(i));
    }
    let (mut reached, mut next) = (curves.clone(), curves.iter().copied().collect::<Vec<_>>());
    while let Some(k) = next.pop() {
        // (Each once: many curves can go together in one.)
        let tied = having.remove(&k).into_iter().flatten().flat_map(|i| std::mem::take(&mut ties[i]));
        next.extend(tied.filter(|k| reached.insert(*k)));
    }
    reached
}

/// The curves with a point at each spot, which [`solve`] keeps together there.
fn touching(entities: &[SketchEntity]) -> Vec<BTreeSet<u32>> {
    let mut spots = Places { near: near(entities), all: Vec::new(), squares: HashMap::new() };
    let curves = (0..).zip(entities).filter(|(_, e)| !matches!(e, SketchEntity::Text { .. }));
    let ends: Vec<([u32; 2], DVec2)> = curves.flat_map(|(k, e)| (0..).zip(points(e)).map(move |(i, p)| ([k, i], p))).collect();
    if ends.len() <= MAX_JOINED_POINTS {
        ends.into_iter().for_each(|(key, p)| spots.add(p, key, 0));
    }
    spots.all.iter().map(|spot| spot.keys.iter().map(|([k, _], _)| *k).collect()).collect()
}

/// The curves without those that are `gone`, by number.
fn without(entities: &[SketchEntity], gone: impl Fn(u32) -> bool) -> Vec<SketchEntity> {
    (0..).zip(entities).map(|(k, e)| if gone(k) { NO_CURVE } else { e.clone() }).collect()
}

const NO_CURVE: SketchEntity = SketchEntity::Circle { center: DVec2::ZERO, radius: 0.0 };

/// The rectangles and slots on the other side of the sides that these `shapes` have among the curves that `stay`, if they stay
/// too and not all of their curves were `edited`.
fn beside(
    entities: &[SketchEntity],
    constraints: &[Constraint],
    shapes: &[Shape],
    stay: impl Fn(u32) -> bool,
    edited: &BTreeSet<u32>,
) -> Vec<Shape> {
    let shapes = shapes.iter().filter(|shape| !matches!(shape, Shape::One(_)));
    let sides: Vec<_> = shapes.flat_map(|shape| shape.curves().iter().map(move |k| (shape, *k))).filter(|(_, k)| stay(*k)).collect();
    if sides.is_empty() {
        return Vec::new();
    }
    let (mut rest, mut seen, mut beside) = (without(entities, |k| !stay(k)), HashSet::new(), Vec::new());
    for (shape, side) in sides {
        if seen.contains(&side) {
            continue;
        }
        let own: Vec<usize> = shape.curves().iter().filter(|k| **k != side).map(|k| *k as usize).collect();
        let kept: Vec<_> = own.iter().filter_map(|k| Some((*k, std::mem::replace(rest.get_mut(*k)?, NO_CURVE)))).collect();
        let other = Shapes::new(&rest, constraints).at(Element::Curve { entity: side });
        if let Some(other) = other.filter(|other| other.curves().iter().any(|k| !edited.contains(k))) {
            seen.extend(other.curves().iter().copied());
            beside.push(other);
        }
        for (k, e) in kept {
            if let Some(slot) = rest.get_mut(k) {
                *slot = e;
            }
        }
    }
    beside
}

/// Has a recorded constraint start from where it left the curves it moved (see [`record_solved`]): they stay there when
/// their links let go. Gives the curves as they were until then. A live call ignores the keys, and they aren't logged.
pub(crate) fn start_where_left(s: &mut Session, p: &Params, sketch: ItemId) -> Option<Vec<SketchEntity>> {
    let [was, to, _, joins, mark, still, past, _] = CONSTRAINED.map(|k| p.raw(k));
    if !s.replaying {
        log(s, p, &CONSTRAINED, Map::new());
        return None;
    }
    let to = recorded_curves(to)?;
    let links_off = s.links_off;
    let sk = s.doc.sketch_mut(sketch)?;
    // (Without any links the curves are where they were drawn, so these are too.)
    let carried = if links_off {
        Some(with_curves(&sk.entities, &to))
    } else {
        Left::new(sk, &to, &joins_in(&sk.entities, joins), is_whole(mark), [was, still, past], None).and_then(|left| {
            let carried = left.carried()?;
            let place = |es: &[SketchEntity], constraints: &mut Vec<Constraint>, shape: &Shape, (to, [shared, held]): &Goes, _: &_| {
                let fitted = |count: usize| left.with_shape(es, constraints, shape, &to[..count]);
                fitted(to.len()).or_else(|| fitted(*held)).or_else(|| fitted(*shared))
            };
            let placed = left.each_placed(&carried, &sk.constraints, None, place, |_| true);
            Some(placed.map_or(carried, |(es, _)| es))
        })
    };
    let carried = carried.filter(|es| whole(es, &to))?;
    Some(std::mem::replace(&mut sk.entities, carried))
}

/// A recorded edit made again: `left` is what it did and `entities` what that makes of the sketch's curves now. `joins` are
/// the points it put on other curves' points, and `held` the point that was dropped and the links it had then. `keep` leaves
/// the dimensions' values as they are, as the edit did.
#[allow(clippy::too_many_arguments)]
fn edited_again(
    s: &Session,
    sk: &Sketch,
    mut entities: Vec<SketchEntity>,
    left: &Left,
    joins: Vec<[u32; 4]>,
    sizes: Option<Vec<Constraint>>,
    held: Option<(Element, Vec<Constraint>)>,
    keep: bool,
) -> Edited {
    let (given, edits) = (&left.given, left.edits);
    let at = |es: &[SketchEntity], k: u32, index: u32| es.get(k as usize).and_then(|e| points(e).get(index as usize).copied());
    let mut constraints = sk.constraints.clone();
    match sizes {
        Some(sizes) => {
            for c in &mut constraints {
                // (A body's edge keeps the shape it has now.)
                if let Some(size) = sizes.iter().find(|z| alike(z, c) || same_link(z, c)) {
                    *c = size.with_elements(&c.elements()).unwrap_or_else(|| size.clone());
                }
            }
        }
        None if !keep => keep_sizes(&mut constraints, given, edits),
        None => {}
    }
    // What the dropped point was dropped on keeps its own links and place, and the point goes there.
    let drop = held.and_then(|(end, mut links)| {
        let spot = point_of(given, end)?;
        let mut joint = joint(given, end);
        let met: HashSet<Element> = joins.iter().map(|&[.., entity, index]| Element::Point { entity, index }).collect();
        joint.retain(|a| !met.contains(a));
        links.retain(|c| body_link(c).is_some_and(|(a, _)| joint.contains(&a)));
        Some((end, spot, joint, links))
    });
    if let Some((_, _, joint, links)) = &drop
        && !links.is_empty()
    {
        // A corner or middle took the place of the origin.
        constraints.retain(|c| !on_origin(c, joint));
    }
    // (A curve that the edit left without a length has none to keep.)
    let near = near(given);
    let has_length = |e: &SketchEntity| sound(e) && !matches!(points(e)[..], [a, b, ..] if a.distance(b) <= near);
    let edits: Vec<_> = edits.iter().filter(|(_, e)| has_length(e)).cloned().collect();
    let mut done = false;
    if !left.shapes.is_empty() {
        // (The dropped point's own shape, or one that the dropped line's end took along.)
        let ours = drop.as_ref().filter(|(_, _, joint, _)| left.shapes.iter().any(|shape| joint.iter().any(|a| shape.has(*a))));
        // (What holds shapes together with others mustn't turn one.)
        let kept = |es: Vec<SketchEntity>| left.shapes.iter().chain(&left.beside).all(|shape| left.is_kept(&es, shape));
        let holds = |(es, cs): &Edited| settled(sk, es, cs, &edits).is_some_and(kept);
        let dropped = ours.map(|(_, spot, joint, links)| (*spot, &joint[..], &links[..]));
        let mut again = shapes_again(s, sk, left, &entities, &constraints, dropped, holds);
        let linked = again.is_some();
        if again.is_none() {
            unlink(&mut constraints, |a| {
                a.curves().iter().all(|k| left.whole.contains(k)) && a.curves().iter().any(|k| !left.still.contains(k))
            });
            // (They stay on those that it left alone, wherever these are.)
            if !left.still.is_empty() {
                again = shapes_again(s, sk, left, &entities, &constraints, None, holds);
            }
        }
        if let Some(again) = again {
            (entities, constraints) = again;
        }
        done = ours.is_some_and(|(end, ..)| linked || left.shapes.iter().any(|shape| shape.has(*end)));
    }
    let end = drop.as_ref().map(|(end, ..)| *end);
    // (Of the centers only the one dropped goes onto a point.)
    let joins: Vec<[u32; 4]> =
        joins.into_iter().filter(|[k, index, ..]| *index < 2 || end == Some(Element::Point { entity: *k, index: *index })).collect();
    for &[k, index, other, point] in joins.iter().filter(|j| j[0] != j[2] && !left.whole.contains(&j[0])) {
        if let (Some(e), Some(to)) = (entities.get(k as usize), at(&entities, other, point)) {
            let joined = with_end(e, index, to);
            if let Some(slot) = entities.get_mut(k as usize).filter(|_| sound(&joined)) {
                *slot = joined;
            }
        }
    }
    let Some((_, spot, joint, links)) = drop.filter(|_| !done) else { return (entities, constraints) };
    let met =
        joins.iter().find(|[k, i, ..]| joint.contains(&Element::Point { entity: *k, index: *i })).and_then(|j| at(&entities, j[2], j[3]));
    if let Some((to, links)) = placed_again(s, sk.id, &links, &joint, spot) {
        let entities = with_joint(&entities, &joint, met.unwrap_or(to));
        let constraints = relinked(&constraints, &joint, links);
        if can_hold(sk, &entities, &constraints, &edits) {
            return (entities, constraints);
        }
    }
    constraints = relinked(&constraints, &joint, Vec::new());
    if !links.is_empty() {
        entities = with_joint(&entities, &joint, met.unwrap_or(spot));
    }
    (if whole(&entities, &edits) { entities } else { left.given.clone() }, constraints)
}

/// Takes the links to bodies off these points.
fn unlink(constraints: &mut Vec<Constraint>, of: impl Fn(Element) -> bool) {
    constraints.retain(|c| body_link(c).is_none_or(|(a, _)| !of(a)));
}

/// The constraints with these `links` as the only ones that the points of `joint` have to a body.
fn relinked(constraints: &[Constraint], joint: &[Element], links: Vec<Constraint>) -> Vec<Constraint> {
    let ours = |c: &Constraint| body_link(c).map(|(a, _)| a).filter(|a| joint.contains(a));
    let linked: Vec<Element> = links.iter().filter_map(ours).collect();
    let mut constraints: Vec<Constraint> = constraints.iter().filter(|c| ours(c).is_none_or(|a| linked.contains(&a))).cloned().collect();
    // (A link that was there already keeps its place in the list.)
    for (link, a) in links.into_iter().zip(linked) {
        match constraints.iter_mut().find(|c| ours(c) == Some(a)) {
            Some(slot) => *slot = link,
            None => constraints.push(link),
        }
    }
    constraints
}

/// The sketch with the whole shapes of a recorded edit where their links, the origin and the points they were put on have
/// them now. `dropped` is the place of the point that was dropped, the points it met and the links those got. A shape whose
/// links can't hold together goes without them: it stays as the edit left it, or on the side it shares with one before it.
/// `None` when that takes the side from the other shape.
fn shapes_again(
    s: &Session,
    sk: &Sketch,
    left: &Left,
    entities: &[SketchEntity],
    constraints: &[Constraint],
    dropped: Option<(DVec2, &[Element], &[Constraint])>,
    holds: impl Fn(&Edited) -> bool,
) -> Option<Edited> {
    let (mut constraints, mut at) = (constraints.to_vec(), None);
    if let Some((spot, joint, links)) = dropped {
        let (to, links) = placed_again(s, sk.id, links, joint, spot).unzip();
        at = to.map(|to| (joint, to));
        constraints = relinked(&constraints, joint, links.unwrap_or_default());
    }
    let place =
        |es: &[SketchEntity], constraints: &mut Vec<Constraint>, shape: &Shape, (to, [shared, held]): &Goes, settled: &HashSet<u32>| {
            let (shared, held) = (*shared, *held);
            let waiting = |k: &u32| left.whole.contains(k) && !settled.contains(k) && !shape.curves().contains(k);
            let fitted = |constraints: &[Constraint], to: &[(Element, DVec2)]| {
                // (What holds it together with a shape that isn't at its place yet counts when that one goes there.)
                let constraints: Vec<_> = constraints.iter().filter(|c| !c.entities().iter().any(waiting)).cloned().collect();
                let start = left.with_shape(es, &constraints, shape, to)?;
                shape_links::fitted(&start, &constraints, shape, to, true)
            };
            // (Off the points it was put on rather than off its links.)
            let linked = fitted(constraints, to).or_else(|| if to.len() > held { fitted(constraints, &to[..held]) } else { None });
            linked.or_else(|| {
                // (Not off those of another shape that has a curve of it, though.)
                let others = |a: Element| left.shapes.iter().chain(&left.beside).any(|shape| shape.has(a));
                unlink(constraints, |a| {
                    let on = a.curves().iter().any(|k| shape.curves().contains(k) && !settled.contains(k));
                    on && (shape.has(a) || !others(a))
                });
                if shared > 0 { fitted(constraints, &to[..shared]) } else { None }
            })
        };
    left.each_placed(entities, &constraints, at, place, holds)
}

/// A place in the sketch with points of edited shapes, as [`joins_of`] looks at it.
struct Place {
    at: DVec2,
    /// The shapes' points that can be put somewhere (as [`Shape::key`] takes them) and whose they are.
    keys: Vec<([u32; 2], usize)>,
    /// All points of the shapes, and whether they stayed. (Without those that moved with the dropped point.)
    points: Vec<([u32; 2], bool)>,
    /// The first point of a curve outside these shapes that stayed, and the first that moved.
    stayed: Option<[u32; 2]>,
    moved: Option<[u32; 2]>,
}

/// The [`Place`]s, each found without a look at the others. A point within `near` of one's place is at it.
struct Places {
    near: f64,
    all: Vec<Place>,
    /// Their numbers, by the square of a grid they're in: only a few fit in one.
    squares: HashMap<[u64; 2], Vec<usize>>,
}

impl Places {
    /// Those of the points of these shapes that can be put somewhere.
    fn of(shapes: &[(Shape, bool)], entities: &[SketchEntity]) -> Places {
        let mut places = Places { near: near(entities), all: Vec::new(), squares: HashMap::new() };
        for (i, (shape, _)) in shapes.iter().enumerate() {
            for (key, p) in shape.keys(entities) {
                places.add(p, key, i);
            }
        }
        places
    }

    fn square(&self, p: DVec2) -> [u64; 2] {
        // (Kept as floats: the center of a nearly straight arc is further off than an integer goes. Adding 0 turns -0 into 0.)
        (p / (self.near * 4.0)).floor().to_array().map(|x| (x + 0.0).to_bits())
    }

    fn find(&self, p: DVec2) -> Option<usize> {
        let ([left, low], [right, high]) = (self.square(p - self.near), self.square(p + self.near));
        let across = [Some(left), (right != left).then_some(right)].into_iter().flatten();
        let up = [Some(low), (high != low).then_some(high)];
        let squares = across.flat_map(|x| up.into_iter().flatten().map(move |y| [x, y]));
        squares.filter_map(|at| self.squares.get(&at)).flatten().copied().find(|i| self.all[*i].at.distance(p) <= self.near)
    }

    fn add(&mut self, at: DVec2, key: [u32; 2], shape: usize) {
        if !at.is_finite() {
            return;
        }
        let i = self.find(at).unwrap_or_else(|| {
            self.squares.entry(self.square(at)).or_default().push(self.all.len());
            self.all.push(Place { at, keys: Vec::new(), points: Vec::new(), stayed: None, moved: None });
            self.all.len() - 1
        });
        self.all[i].keys.push((key, shape));
    }
}

/// The [`joins_by_turn`] only.
#[cfg(test)]
pub(crate) fn joins_of(
    old: &[SketchEntity],
    now: &[SketchEntity],
    shapes: &[(Shape, bool)],
    joint: &HashSet<Element>,
) -> BTreeMap<usize, Vec<[u32; 4]>> {
    joins_by_turn(old, now, shapes, joint, &HashSet::new()).1
}

/// The turns of these `shapes`, given with whether each is linked to a body (see [`turns_of`]), and by turn their points that
/// are on another curve's point, as recorded in "joins". Best is a point of a curve that isn't of these shapes, which stayed where
/// it was from `old` to `now`. Of these shapes only an earlier one counts, and the earliest is best, so that none are on each
/// other in a loop. A shape without links may also have gone along with an earlier curve (but not at the `joint` that was
/// dropped, which has its own place). The sides that are `still`, as another shape has them, count as not of these. A curve
/// that several shapes have is the earliest one's: the others have no joins by it.
///
/// Any number of points can be at one place, so they're looked at place by place and never each with each.
fn joins_by_turn(
    old: &[SketchEntity],
    now: &[SketchEntity],
    shapes: &[(Shape, bool)],
    joint: &HashSet<Element>,
    still: &HashSet<u32>,
) -> (Vec<usize>, BTreeMap<usize, Vec<[u32; 4]>>) {
    if shapes.is_empty() {
        return Default::default();
    }
    let ours: HashSet<u32> = shapes.iter().flat_map(|(shape, _)| shape.curves()).filter(|k| !still.contains(k)).copied().collect();
    let mut places = Places::of(shapes, now);
    let others = (0..).zip(old.iter().zip(now)).filter(|(_, (_, e))| !matches!(e, SketchEntity::Text { .. }));
    for (entity, (was, e)) in others {
        for (index, (from, to)) in (0..).zip(points(was).into_iter().zip(points(e))) {
            let Some(i) = places.find(to) else { continue };
            let (place, point) = (&mut places.all[i], [entity, index]);
            let stayed = from.distance(to) < 1e-6;
            if !stayed && joint.contains(&Element::Point { entity, index }) {
                continue;
            }
            if ours.contains(&entity) {
                place.points.push((point, stayed));
            } else if stayed {
                place.stayed = place.stayed.or(Some(point));
            } else {
                place.moved = place.moved.or(Some(point));
            }
        }
    }
    let turns = turns_of(shapes, now, &places);
    let mut of: HashMap<u32, usize> = HashMap::new();
    for ((shape, _), turn) in shapes.iter().zip(&turns) {
        for k in shape.curves().iter().filter(|k| !still.contains(k)) {
            of.entry(*k).and_modify(|first| *first = *turn.min(first)).or_insert(*turn);
        }
    }
    let turn_of = |k: u32| of.get(&k).copied().unwrap_or(usize::MAX);
    let mut joins: BTreeMap<usize, Vec<[u32; 4]>> = BTreeMap::new();
    for Place { keys, mut points, stayed, moved, .. } in places.all {
        points.sort_unstable_by_key(|(point, stayed)| (!stayed, turn_of(point[0]), *point));
        let (on_stayed, on_moved) = points.split_at(points.partition_point(|(_, stayed)| *stayed));
        for ([k, index], i) in keys {
            let ((shape, linked), turn) = (&shapes[i], turns[i]);
            // (Any of a rectangle's sides can name its middle.)
            let is_middle = matches!(shape, Shape::Rectangle(_)) && index == 2;
            let named = |k: &u32| turn_of(*k) == turn;
            let Some(k) = Some(k).filter(named).or_else(|| shape.curves().iter().copied().filter(|_| is_middle).find(named)) else {
                continue;
            };
            // (Of the earlier points only those of a shared side are skipped, so it doesn't look at many.)
            let first = |points: &[([u32; 2], bool)]| {
                let mut earlier = points.iter().map(|(point, _)| *point).take_while(|point| turn_of(point[0]) < turn);
                earlier.find(|point| !shape.curves().contains(&point[0]))
            };
            // (At the end of its own side that stayed, that is its place.)
            if stayed.is_some_and(|[other, _]| shape.curves().contains(&other)) {
                continue;
            }
            let moved = moved.filter(|[other, _]| shape.curves().iter().all(|k| other < k));
            let along = || moved.or_else(|| first(on_moved)).filter(|_| !linked);
            if let Some([other, point]) = stayed.or_else(|| first(on_stayed)).or_else(along) {
                joins.entry(turn).or_default().push([k, index, other, point]);
            }
        }
    }
    joins.values_mut().for_each(|joins| joins.sort_unstable());
    (turns, joins)
}

/// When each of these shapes goes to its place, from 0 on: first those held by a body or by another curve that stayed, then
/// those that meet them or have a curve of theirs, and so on; for the rest, and between equals, by link and number.
fn turns_of(shapes: &[(Shape, bool)], now: &[SketchEntity], places: &Places) -> Vec<usize> {
    let mut steps: Vec<usize> = shapes.iter().map(|(_, linked)| if *linked { 0 } else { usize::MAX }).collect();
    for place in places.all.iter().filter(|place| place.stayed.is_some()) {
        place.keys.iter().for_each(|(_, i)| steps[*i] = 0);
    }
    let mut order: Vec<usize> = (0..shapes.len()).filter(|i| steps[*i] == 0).collect();
    let mut having: HashMap<u32, Vec<usize>> = HashMap::new();
    for (i, (shape, _)) in shapes.iter().enumerate() {
        shape.curves().iter().for_each(|k| having.entry(*k).or_default().push(i));
    }
    let (mut next, mut seen) = (0, vec![false; places.all.len()]);
    while let Some(&on) = order.get(next) {
        let curves = shapes[on].0.curves();
        // (The first shape at a place, or with a curve, takes all the others along.)
        let sharing: Vec<usize> = curves.iter().filter_map(|k| having.remove(k)).flatten().collect();
        let ends = curves.iter().filter_map(|k| now.get(*k as usize)).flat_map(points);
        let found = ends.filter_map(|p| places.find(p)).filter(|k| !std::mem::replace(&mut seen[*k], true));
        let meeting = found.flat_map(|k| &places.all[k].keys).map(|(_, i)| *i);
        for i in sharing.into_iter().chain(meeting) {
            if steps[i] == usize::MAX {
                steps[i] = steps[on] + 1;
                order.push(i);
            }
        }
        next += 1;
    }
    let mut order: Vec<usize> = (0..shapes.len()).collect();
    order.sort_by_cached_key(|i| (steps[*i], !shapes[*i].1, shapes[*i].0.numbers()));
    let mut turns = vec![0; shapes.len()];
    order.into_iter().enumerate().for_each(|(turn, i)| turns[i] = turn);
    turns
}

/// The turns that the shapes of a recorded command had (see [`turns_of`]), by its `joins` and `still` sides: from `was` it left
/// them as `given`.
fn recorded_turns(
    was: &[SketchEntity],
    given: &[SketchEntity],
    shapes: &[(Shape, bool)],
    joins: &[[u32; 4]],
    still: &HashSet<u32>,
) -> Vec<usize> {
    let ours: HashSet<u32> = shapes.iter().flat_map(|(shape, _)| shape.curves()).copied().collect();
    let stayed = |[entity, index]: [u32; 2]| {
        let el = Element::Point { entity, index };
        point_of(was, el).zip(point_of(given, el)).is_some_and(|(from, to)| from.distance(to) < 1e-6)
    };
    let mut held: HashMap<u32, Vec<(u32, [u32; 2])>> = HashMap::new();
    for &[k, index, other, point] in joins.iter().filter(|j| !ours.contains(&j[2]) && stayed([j[2], j[3]])) {
        held.entry(k).or_default().push((index, [other, point]));
    }
    let mut places = Places::of(shapes, given);
    for (&entity, e) in still.iter().filter_map(|k| Some((k, given.get(*k as usize)?))) {
        for (index, p) in (0..).zip(points(e)) {
            if let Some(at) = places.find(p) {
                places.all[at].stayed = Some([entity, index]);
            }
        }
    }
    for (shape, _) in shapes {
        for k in shape.curves() {
            for (index, other) in held.get(k).into_iter().flatten() {
                let at = shape.key([*k, *index]).and_then(|el| point_of(given, el)).and_then(|p| places.find(p));
                if let Some(at) = at {
                    places.all[at].stayed = Some(*other);
                }
            }
        }
    }
    turns_of(shapes, given, &places)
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
    let changed: BTreeSet<u32> = curves().filter(|(k, (a, b))| a != b || named(*k)).map(|(k, _)| k).collect();
    let end = given.get("hold").and_then(held_point).filter(|_| edit);
    let joint: HashSet<Element> = end.map(|end| joint(&sk.entities, end)).unwrap_or_default().into_iter().collect();
    let holds_now = || sk.constraints.iter().filter(|c| body_link(c).is_some_and(|(a, _)| joint.contains(&a)));
    // Of a shape that moves whole (see [`whole_shapes`]), all curves. (This runs on every move of a drag, so it looks only at
    // the shapes of the curves that changed, and once at the rest of the sketch.)
    let mut els: Vec<Element> = end.into_iter().chain(linked_points(&sk.constraints)).collect();
    els.retain(|el| el.curves().iter().any(|k| changed.contains(k)));
    els.extend(changed.iter().map(|&entity| Element::Curve { entity }));
    let shapes = with_links(shapes_of(&sk.entities, &sk.constraints, els), linked_points(&sk.constraints));
    // Of these, the sides that stayed as a rectangle or slot has them that wasn't changed.
    let all: Vec<Shape> = shapes.iter().map(|(shape, _)| *shape).collect();
    let stays = |k: u32| old.entities.get(k as usize) == sk.entities.get(k as usize);
    let beside = beside(&sk.entities, &sk.constraints, &all, stays, &changed);
    let theirs: HashSet<u32> = beside.iter().flat_map(Shape::curves).copied().collect();
    let still: HashSet<u32> = all.iter().flat_map(Shape::curves).filter(|k| theirs.contains(k)).copied().collect();
    let (turns, shape_joins) = joins_by_turn(&old.entities, &sk.entities, &shapes, &joint, &still);
    let joined: HashSet<u32> = shape_joins.values().flatten().map(|j| j[0]).collect();
    let dropped = holds_now().next().is_some();
    let shapes = whole_shapes(&shapes, &turns, |shape| {
        shape.curves().iter().any(|k| joined.contains(k) || still.contains(k))
            || (dropped && shape.keys(&sk.entities).iter().any(|(key, _)| shape.key(*key).is_some_and(|el| joint.contains(&el))))
    });
    let whole: BTreeSet<u32> = shapes.iter().flat_map(|(shape, _)| shape.curves()).copied().collect();
    let ours = |k: &u32| changed.contains(k) || whole.contains(k);
    let (was, now): (Vec<_>, Vec<_>) = curves().filter(|(k, _)| ours(k)).map(|(k, (a, b))| ((k, a), (k, b))).unzip();
    if now.is_empty() && !edit {
        // It moved nothing, but a rebuild may have to: then shapes only move too (see [`only_move`]).
        let of = |c: &Constraint| c.entities().into_iter().map(|entity| Element::Curve { entity }).collect();
        if sk.constraints.last().is_some_and(|c| !shapes_of(&sk.entities, &sk.constraints, of(c)).is_empty()) {
            let mut params = s.log_params.as_ref().and_then(Value::as_object).unwrap_or(given).clone();
            params.insert("whole".into(), json!(true));
            s.log_params = Some(Value::Object(params));
        }
        return;
    }
    // (What `set_entity` takes: not too many, and no line that the solver left without a length.)
    if now.is_empty() || now.len() > 10_000 || !now.iter().all(|(_, e)| sound(e)) {
        return;
    }
    let logged = |key: &str| s.log_params.as_ref().and_then(|p| p.get(key)).filter(|_| !edit).cloned();
    let (holds, left) = (logged("holds"), logged("left"));
    let mut params = given.clone();
    params.retain(|k, _| !EDITED.contains(&k.as_str()) && !CONSTRAINED.contains(&k.as_str()));
    params.insert("was".into(), json!(was));
    if !whole.is_empty() {
        params.insert("whole".into(), json!(true));
        let still: Vec<&u32> = whole.iter().filter(|k| still.contains(k)).collect();
        if !still.is_empty() {
            params.insert("still".into(), json!(still));
        }
        let ours = |el: &Element| el.curves().iter().all(|k| whole.contains(k));
        let past: Vec<Element> = sk.constraints.iter().filter_map(|c| past_end(&sk.entities, c)).filter(ours).collect();
        if !past.is_empty() {
            params.insert("past".into(), json!(past));
        }
    }
    let mut joins: Vec<[u32; 4]> = shape_joins.into_values().flatten().collect();
    if !edit {
        params.insert("to".into(), json!(now));
        if !joins.is_empty() {
            params.insert("joins".into(), json!(joins));
        }
        if let Some(holds) = holds {
            params.insert("holds".into(), holds);
        }
        if let Some(left) = left {
            params.insert("left".into(), left);
        }
        s.log_params = Some(Value::Object(params));
        return;
    }
    let near = near(&sk.entities);
    // The point of a curve that stayed where it was, and where a point is now.
    let met = |to: DVec2, k: u32| {
        curves().filter(|(other, (_, e))| *other != k && !matches!(e, SketchEntity::Text { .. })).find_map(|(other, (a, b))| {
            let stayed = |(p, q): (DVec2, DVec2)| p.distance(q) < 1e-6 && q.distance(to) <= near;
            Some([other, points(a).into_iter().zip(points(b)).position(stayed)? as u32])
        })
    };
    let alone = |k: &u32, e: &SketchEntity| !whole.contains(k) && matches!(e, SketchEntity::Line { .. } | SketchEntity::Arc { .. });
    for ((k, was), (_, now)) in was.iter().zip(&now).filter(|(_, (k, e))| alone(k, e)) {
        for (index, (_, to)) in (0..2).zip(points(was).into_iter().zip(points(now))).filter(|(_, (a, b))| a.distance(*b) >= 1e-6) {
            joins.extend(met(to, *k).map(|[other, point]| [*k, index, other, point]));
        }
    }
    let sizes: Vec<&Constraint> = sk.constraints.iter().filter(|c| old.constraints.iter().any(|o| alike(o, c) && o != *c)).collect();
    // The center of an arc on its own that was dropped.
    if let Some(end @ Element::Point { entity, index }) = end.filter(|end| !is_end(&sk.entities, *end))
        && !whole.contains(&entity)
        && let (Some(from), Some(to)) = (point_of(&old.entities, end), point_of(&sk.entities, end))
        && from.distance(to) >= 1e-6
    {
        joins.extend(met(to, entity).map(|[other, point]| [entity, index, other, point]));
    }
    // (Those to a body's edge go with the links too: a replay may find the edge under another number.)
    let mut holds: Vec<&Constraint> = sizes.iter().copied().filter(|c| c.on_body()).collect();
    params.retain(|k, _| !["entity", "value"].contains(&k.as_str()));
    params.insert("entities".into(), json!(now));
    params.insert("sizes".into(), json!(sizes));
    if !joins.is_empty() {
        params.insert("joins".into(), json!(joins));
    }
    holds.extend(holds_now());
    if end.is_some() || !holds.is_empty() {
        params.insert("holds".into(), json!(holds));
    }
    s.log_params = Some(Value::Object(params));
}

/// The parameters of a deletion that only a replay uses: the point whose link was deleted, or the place of the deleted
/// constraint among those that aren't links to a body, and that constraint. "holds" has what a replay has to find again on the
/// body: a dimension's two elements, or the constraint as the only one of a list.
const DELETED: [&str; 4] = ["link", "plain", "was", "holds"];

/// Whether two constraints are the same kind on the same elements, whatever their sizes and wherever the origin lies.
fn alike(a: &Constraint, b: &Constraint) -> bool {
    let same = |(a, b): (&Element, &Element)| a == b || matches!((a, b), (Element::Origin { .. }, Element::Origin { .. }));
    std::mem::discriminant(a) == std::mem::discriminant(b) && a.elements().iter().zip(&b.elements()).all(same)
}

/// Whether two body edges are in the same place, whatever their numbers: the steps after a sketch opened again can have
/// numbered the edges afresh.
pub fn edge_in_place(x: Element, y: Element) -> bool {
    match (x, y) {
        (Element::BodyEdge { body, shape, far, .. }, Element::BodyEdge { body: b, shape: s, far: f, .. }) => {
            (body, far) == (b, f) && same_place(&shape, &s)
        }
        _ => false,
    }
}

/// Whether two elements are the same, a body's edge, point or face whatever shape or place it has now. (Two crossings of one
/// edge count as the same here.)
pub(crate) fn same_element(x: Element, y: Element) -> bool {
    match (x, y) {
        (Element::BodyEdge { body, edge, .. }, Element::BodyEdge { body: b, edge: e, .. }) => (body, edge) == (b, e),
        (Element::BodyCorner { body, edges, far, .. }, Element::BodyCorner { body: b, edges: e, far: f, .. }) => {
            (body, edges, far) == (b, e, f)
        }
        (Element::BodyPoint { body, edge, at, far, .. }, Element::BodyPoint { body: b, edge: e, at: a, far: f, .. }) => {
            (body, edge, at, far) == (b, e, a, f)
        }
        (Element::BodyFace { body, face, .. }, Element::BodyFace { body: b, face: f, .. }) => (body, face) == (b, f),
        _ => x == y,
    }
}

/// The same constraint as `was` on the same body edges, whatever shape they have now.
fn same_link(c: &Constraint, was: &Constraint) -> bool {
    let same = |(x, y): (&Element, &Element)| same_element(*x, *y);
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
            let same = |x, y| x == a && same_element(y, b);
            return Ok(constraints.iter().position(|c| matches!(*c, Constraint::PointDistance { a: x, b: y, .. } if same(x, y))));
        }
        if let Some(end) = parsed::<[u32; 2]>(link) {
            let end = Element::Point { entity: end[0], index: end[1] };
            return Ok(constraints.iter().position(|c| body_link(c).is_some_and(|(a, _)| a == end)));
        }
        // A constraint to a body edge made with the chips, or the link of a rectangle's or slot's middle: the same kind, between the
        // same elements, wherever what it's on is now. When that can't be found, the constraint let go too, and one that's there is
        // another. (Older steps have only "was", with the numbers of then.)
        let followed = parsed::<[Constraint; 1]>(holds).map(|[c]| c);
        // (Only a link lets go: a size or an angle can stay when its edge was cut short, and is to be deleted then too.)
        if let Some(c) = followed.as_ref().filter(|c| body_link(c).is_some())
            && !c.elements().into_iter().filter(|el| el.on_body()).all(|el| now(s, sketch, el).is_some())
        {
            return Ok(None);
        }
        if plain.is_none()
            && let Some(was) = followed.or_else(|| parsed(was))
        {
            // Of several, as an edge can have two crossings, the one nearest its place then.
            let place = |c: &Constraint| c.elements().into_iter().filter(|el| el.on_body()).find_map(|el| point_of(&[], el));
            let away = |c: &Constraint| place(c).zip(place(&was)).map_or(0.0, |(p, q)| p.distance(q));
            let same = constraints.iter().enumerate().filter(|(_, c)| same_link(c, &was));
            return Ok(same.min_by(|(_, a), (_, b)| away(a).total_cmp(&away(b))).map(|(i, _)| i));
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
            if let Some((Element::Point { entity, index }, _)) = body_link(deleted) {
                new.insert("link".into(), json!([entity, index]));
            } else if let Constraint::PointDistance { a, b: b @ Element::BodyEdge { .. }, .. } = *deleted {
                new.insert("holds".into(), json!([a, b]));
            } else if deleted.on_body() {
                new.insert("was".into(), json!(deleted));
                new.insert("holds".into(), json!([deleted]));
            } else {
                new.insert("plain".into(), json!(plain_ones.filter(|(i, _)| *i < at).count()));
                new.insert("was".into(), json!(deleted));
            }
        }
        log(s, p, &DELETED, new);
    }
    Ok(Some(at))
}
