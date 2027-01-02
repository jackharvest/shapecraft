//! Edge and face features: fillet, chamfer, shell, offset and replace face, and project as edge.

use glam::{DVec3, Vec3};
use serde_json::{Value, json};
use shapecraft_doc::{Body, ItemId, Pick};
use shapecraft_kernel::{BoolOp, EdgeCurve, Kernel, KernelError, Mesh, Shape, SubShape};

use super::sweep::{Profile, profile_face};
use super::unround::{edge_faces, rework};
use super::{face_frame, set_body_shape};
use crate::{EngineError, Params, Result, Session};

pub(super) fn fillet(s: &mut Session, p: &Params) -> Result<Value> {
    let radius = p.f64("radius")?;
    let (body, edges) = if p.has("body") {
        let body = p.id("body")?;
        let edges = if p.has("edges") { p.u32s("edges")? } else { Vec::new() };
        (body, edges)
    } else {
        let mut body = None;
        let mut edges = Vec::new();
        for pick in &s.selection {
            match *pick {
                Pick::Edge { body: b, edge } if body.is_none_or(|x| x == b) => {
                    body = Some(b);
                    edges.push(edge);
                }
                Pick::Body { body: b } if body.is_none() => body = Some(b),
                _ => {}
            }
        }
        (body.ok_or_else(|| EngineError::NotAvailable("select edges to fillet".into()))?, edges)
    };
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    // Variable radius: `radius` at each edge's start, `radius2` at its end.
    let radius2 = if p.has("radius2") { Some(p.f64("radius2")?) } else { None }.filter(|r2| (r2 - radius).abs() > 1e-12);
    // Size Type (Radius or Chord Width) and Corner (Rolling Ball or Setback), from the manual's Fillet card.
    let chordal = match p.opt_str("mode").or(p.opt_str("size_type")).unwrap_or("radius") {
        "radius" => false,
        "chordal" | "chord_width" => true,
        other => return Err(EngineError::BadParams(format!("a fillet's size is a radius or chordal, not {other:?}"))),
    };
    let setback = match (p.opt_str("corner"), p.has("setback") && p.bool_or("setback", false)) {
        (Some("setback"), _) | (None, true) => true,
        (Some("rolling_ball") | None, false) => false,
        (Some("rolling_ball"), true) => return Err(EngineError::BadParams("pick one corner type".into())),
        (Some(other), _) => return Err(EngineError::BadParams(format!("corners are rolling_ball or setback, not {other:?}"))),
    };
    // Curvature (the card's profile slider, the manual's Magnitude): -1 flat (a bevel), 0 the usual round, 1 a sharp
    // corner; anything but 0 loses the true radius ("radius" then sets where the round meets the faces).
    let curvature = if p.has("curvature") { p.f64("curvature")? } else { 0.0 };
    if !(curvature.is_finite() && (-1.0..=1.0).contains(&curvature)) {
        return Err(EngineError::BadParams("curvature runs from -1 (flat) to 1 (sharp)".into()));
    }
    let shaped = curvature.abs() > 1e-9;
    // Include Tangent Edges (on by default): off rounds the picked edges only.
    let tangent = p.bool_or("tangent_edges", true);
    if chordal || setback {
        if shaped {
            return Err(EngineError::NotAvailable("a fillet's curvature works with a radius and rolling-ball corners".into()));
        }
        if radius2.is_some() || p.opt_str("continuity").is_some_and(|c| c != "g1") {
            return Err(EngineError::NotAvailable("chordal fillets and setback corners are G1 with one size".into()));
        }
        if !(radius.is_finite() && radius > 0.0) {
            return Err(EngineError::BadParams("the fillet size must be positive".into()));
        }
        let mut list = if edges.is_empty() { b.mesh.edge_ids.clone() } else { edges.clone() };
        list.sort_unstable();
        list.dedup();
        // The setback distance isn't on the card; twice the radius reads like the pictures.
        let run = |start: &Shape, list: &[u32], _: Option<u32>| -> Result<Shape> {
            let shape = s.kernel.fillet_edges_ex(start, list, radius, chordal, if setback { 2.0 * radius } else { 0.0 })?;
            if tangent { Ok(shape) } else { picked_only(s, "fillet", start, list, shape, radius) }
        };
        let shape = rework(s, b, &list, "fillet", p.bool_or("replace_rounds", false), None, &run)?;
        set_body_shape(s, body, shape)?;
        s.selection.clear();
        return Ok(json!({ "body": body.0 }));
    }
    let shape = match (p.opt_str("continuity").unwrap_or("g1"), radius2) {
        (_, Some(_)) if shaped => return Err(EngineError::NotAvailable("a variable fillet keeps the curvature at 0".into())),
        (c @ ("g1" | "g2"), None) if shaped => fillet_profile(s, body, &edges, radius, c == "g2", curvature)?,
        ("g1", Some(_)) if edges.is_empty() => return Err(EngineError::NotAvailable("pick the edges for a variable fillet".into())),
        ("g1", None) if edges.is_empty() => s.kernel.fillet_all_edges(&b.shape, radius)?,
        ("g1", r2) => {
            // Picked edges of an existing round: the round comes off and the corner under it is rounded instead.
            // ponytail: shaped and G2 rounds build on the body in the document, so they keep its rounds and edges.
            let run = |start: &Shape, list: &[u32], _: Option<u32>| -> Result<Shape> {
                let shape = match r2 {
                    Some(r2) => s.kernel.fillet_edges_variable(start, list, radius, r2)?,
                    None => s.kernel.fillet_edges(start, list, radius)?,
                };
                if tangent { Ok(shape) } else { picked_only(s, "fillet", start, list, shape, radius.max(r2.unwrap_or(0.0))) }
            };
            let shape = rework(s, b, &edges, "fillet", p.bool_or("replace_rounds", false), None, &run)?;
            set_body_shape(s, body, shape)?;
            s.selection.clear();
            return Ok(json!({ "body": body.0 }));
        }
        ("g2", None) => fillet_profile(s, body, &edges, radius, true, 0.0)?,
        ("g2", Some(_)) => return Err(EngineError::NotAvailable("G2 fillets have one radius".into())),
        (other, _) => return Err(EngineError::BadParams(format!("continuity is g1 or g2, not {other:?}"))),
    };
    let shape = if tangent { shape } else { picked_only(s, "fillet", &b.shape, &edges, shape, radius.max(radius2.unwrap_or(0.0)))? };
    set_body_shape(s, body, shape)?;
    s.selection.clear();
    Ok(json!({ "body": body.0 }))
}

/// Include Tangent Edges off (#116): the kernel's fillets and chamfers run on along every edge joined smoothly to a
/// picked one. Around those it added, the body comes back as it was (inside a tube a little wider than the round), so
/// only the picked edges change; the round stops square where a picked edge meets an unpicked one.
fn picked_only(s: &Session, op: &'static str, before: &Shape, edges: &[u32], made: Shape, size: f64) -> Result<Shape> {
    if edges.is_empty() {
        return Ok(made);
    }
    let extra: Vec<u32> = s.kernel.tangent_chain(before, edges)?.into_iter().filter(|e| !edges.contains(e)).collect();
    let Some((first, rest)) = extra.split_first() else { return Ok(made) };
    // A wall used up all the way round can't come back beside the edges that aren't picked.
    let faces_of = edge_faces(s, before)?;
    let left = s.kernel.match_faces(before, &made)?;
    if extra.iter().filter_map(|e| faces_of.get(*e as usize)).flatten().any(|f| !left.contains(&Some(*f))) {
        let message = "failed: the wall beside an edge that isn't picked is used up".into();
        return Err(KernelError::Operation { op, message }.into());
    }
    let reach = size.abs() * 1.5;
    let mut tubes = s.kernel.edge_tube(before, *first, reach)?;
    for e in rest {
        tubes = s.kernel.boolean(BoolOp::Union, &tubes, &s.kernel.edge_tube(before, *e, reach)?)?;
    }
    let outside = s.kernel.boolean(BoolOp::Subtract, &made, &tubes)?;
    let inside = s.kernel.boolean(BoolOp::Intersect, before, &tubes)?;
    Ok(s.kernel.boolean(BoolOp::Union, &outside, &inside)?)
}

/// A shaped round cut along each straight edge between two flat faces: the corner is cut away under a clamped
/// B-spline whose end poles lie where a circular fillet of `radius` would meet the faces.
/// G2 (curvature-continuous; the kernel's fillets are circular, tangent only): three poles on each face (zero
/// curvature where it meets them); with the inner poles at 0.8 and 0.6 of the setback it takes about as much as the
/// circle (on a square edge 0.211 r² against 0.215 r², its middle 0.306 r from the corner against 0.293 r).
/// G1 with a curvature: the cubic that best matches the circular arc, its inner poles then pulled toward the corner
/// (curvature > 0, sharper; 1 leaves the corner) or onto the chord (< 0, flatter; -1 is a bevel).
/// Other edges (curved, or between curved faces) and inside corners are refused.
fn fillet_profile(s: &Session, body: ItemId, edges: &[u32], radius: f64, g2: bool, curvature: f64) -> Result<Shape> {
    use shapecraft_kernel::{EdgeCurve, PlanarCurve, PlaneFrame};
    if !(radius.is_finite() && radius > 0.0) {
        return Err(EngineError::BadParams("the radius must be positive".into()));
    }
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    if curvature >= 1.0 - 1e-9 {
        // Fully sharp: the corner stays.
        return Ok(b.shape.clone());
    }
    let mut picked: Vec<u32> = if edges.is_empty() { b.mesh.edge_ids.clone() } else { edges.to_vec() };
    picked.sort_unstable();
    picked.dedup();
    let what = if g2 { "G2 rounds" } else { "A fillet's curvature rounds" };
    let refuse = || EngineError::NotAvailable(format!("{what} straight outside edges between flat faces"));
    let mut out = b.shape.clone();
    for e in picked {
        let k = b.mesh.edge_ids.iter().position(|x| *x == e).ok_or_else(|| EngineError::BadParams(format!("no edge {e}")))?;
        let [fa, fb] = *b.mesh.edge_faces.get(k).ok_or_else(refuse)?;
        if fa == u32::MAX || fb == u32::MAX || fa == fb {
            return Err(refuse());
        }
        let EdgeCurve::Line { a: p, b: q } = s.kernel.edge_curve(&b.shape, e)? else { return Err(refuse()) };
        let (Some(pa), Some(pb)) = (s.kernel.face_plane(&b.shape, fa)?, s.kernel.face_plane(&b.shape, fb)?) else {
            return Err(refuse());
        };
        let len = p.distance(q);
        let t = (q - p) / len.max(1e-12);
        // Along each face, square to the edge, toward the face's middle.
        let along = |n: DVec3, mid: DVec3| {
            let d = n.cross(t).normalize_or_zero();
            if (mid - p).dot(d) < 0.0 { -d } else { d }
        };
        let (da, db) = (along(pa.normal, pa.origin), along(pb.normal, pb.origin));
        // Outside corners only: going along one face passes under the other.
        let theta = da.angle_between(db);
        if len < 1e-9 || da.dot(pb.normal) >= -1e-9 || !(1e-3..std::f64::consts::PI - 1e-3).contains(&theta) {
            return Err(refuse());
        }
        let setback = radius / (theta / 2.0).tan();
        let ext = len * 1e-3 + 1e-4;
        let o = p - t * ext;
        let fractions: Vec<(DVec3, f64)> = if g2 {
            vec![(da, 1.0), (da, 0.8), (da, 0.6), (db, 0.6), (db, 0.8), (db, 1.0)]
        } else {
            // The arc turns through π − θ; its cubic's handles are 4/3 tan(sweep/4) r long.
            let k0 = 4.0 / 3.0 * ((std::f64::consts::PI - theta) / 4.0).tan() * radius / setback;
            vec![(da, 1.0), (da, 1.0 - k0), (db, 1.0 - k0), (db, 1.0)]
        };
        let (ta, tb) = (o + da * setback, o + db * setback);
        let n = fractions.len();
        let poles: Vec<DVec3> = fractions
            .iter()
            .enumerate()
            .map(|(i, (d, f))| {
                let at = o + *d * setback * f;
                if i == 0 || i + 1 == n {
                    return at;
                }
                if curvature > 0.0 {
                    at.lerp(o, curvature)
                } else {
                    // Onto the chord between where the round meets the faces.
                    let c = tb - ta;
                    let flat = ta + c * ((at - ta).dot(c) / c.length_squared().max(1e-24)).clamp(0.0, 1.0);
                    at.lerp(flat, -curvature)
                }
            })
            .collect();
        let frame = PlaneFrame { origin: o, x: da, y: (db - da * db.dot(da)).normalize_or_zero() };
        // Closed through a point outside the corner: the curve leaves each face so gently that lines along the
        // faces would hug it and split nothing.
        let out_at = o - (da + db) * setback;
        let profile = if curvature <= -1.0 + 1e-9 { PlanarCurve::Line { a: ta, b: tb } } else { PlanarCurve::BSpline { poles } };
        let curves = [PlanarCurve::Line { a: out_at, b: ta }, profile, PlanarCurve::Line { a: tb, b: out_at }];
        let face = s.kernel.planar_regions(frame, &curves)?.into_iter().next().ok_or_else(refuse)?;
        let tool = s.kernel.prism(&face, t * (len + 2.0 * ext))?;
        out = s.kernel.boolean(BoolOp::Subtract, &out, &tool)?;
    }
    Ok(out)
}

/// Edges (or a whole body) to work on, from params or the selection.
pub(super) fn edge_target(s: &Session, p: &Params) -> Result<(ItemId, Vec<u32>)> {
    if p.has("body") {
        let body = p.id("body")?;
        let edges = if p.has("edges") { p.u32s("edges")? } else { Vec::new() };
        return Ok((body, edges));
    }
    let mut body = None;
    let mut edges = Vec::new();
    for pick in &s.selection {
        match *pick {
            Pick::Edge { body: b, edge } if body.is_none_or(|x| x == b) => {
                body = Some(b);
                edges.push(edge);
            }
            Pick::Body { body: b } if body.is_none() => body = Some(b),
            _ => {}
        }
    }
    Ok((body.ok_or_else(|| EngineError::NotAvailable("select edges first".into()))?, edges))
}

pub(super) fn chamfer(s: &mut Session, p: &Params) -> Result<Value> {
    let distance = p.f64("distance")?;
    let (body, edges) = edge_target(s, p)?;
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    let mut edges = edges;
    if edges.is_empty() {
        edges = b.mesh.edge_ids.clone();
    }
    let d2 = if p.has("distance2") { Some(p.f64("distance2")?) } else { None };
    if d2.is_some_and(|d2| !(d2.is_finite() && d2 > 0.0)) {
        return Err(EngineError::BadParams("the second distance must be positive".into()));
    }
    // `face`: the face the first distance runs along (Two-Distance's first handle).
    let face = if p.has("face") { Some(p.parse::<u32>("face")?) } else { None };
    // Include Tangent Edges (on by default): off bevels the picked edges only.
    let tangent = p.bool_or("tangent_edges", true);
    let run = |start: &Shape, list: &[u32], face: Option<u32>| -> Result<Shape> {
        let shape = match d2 {
            Some(d2) => s.kernel.chamfer_edges_two(start, list, distance, d2, face)?,
            None => s.kernel.chamfer_edges(start, list, distance)?,
        };
        if tangent { Ok(shape) } else { picked_only(s, "chamfer", start, list, shape, distance.max(d2.unwrap_or(0.0))) }
    };
    // Picked edges of an existing round: the round comes off and the corner under it is bevelled instead.
    let shape = rework(s, b, &edges, "chamfer", p.bool_or("replace_rounds", false), face, &run)?;
    set_body_shape(s, body, shape)?;
    s.selection.clear();
    Ok(json!({ "body": body.0 }))
}

pub(super) fn shell(s: &mut Session, p: &Params) -> Result<Value> {
    let thickness = p.f64("thickness")?;
    let (body, mut faces) = face_target(s, p, "select the faces to open")?;
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    // Every face picked (Shell on a whole body selects them all, as observed): nothing can open, so it's hollowed.
    faces.sort_unstable();
    faces.dedup();
    if faces.len() as u32 >= s.kernel.face_count(&b.shape)? {
        faces.clear();
    }
    // Corner Type: Sharp (the default) or Round.
    let round = match p.opt_str("corners") {
        None | Some("sharp") => false,
        Some("round") => true,
        Some(other) => return Err(EngineError::BadParams(format!("no corner type '{other}' (sharp or round)"))),
    };
    let shape = s.kernel.shell_corners(&b.shape, &faces, thickness, round)?;
    set_body_shape(s, body, shape)?;
    s.selection.clear();
    Ok(json!({ "body": body.0 }))
}

/// Faces of one body (possibly none, when a whole body is picked), from params or the selection.
pub(super) fn face_target(s: &Session, p: &Params, missing: &str) -> Result<(ItemId, Vec<u32>)> {
    if p.has("body") {
        return Ok((p.id("body")?, if p.has("faces") { p.u32s("faces")? } else { Vec::new() }));
    }
    let mut body = None;
    let mut faces = Vec::new();
    for pick in &s.selection {
        match *pick {
            Pick::Face { body: b, face } if body.is_none_or(|x| x == b) => {
                body = Some(b);
                faces.push(face);
            }
            Pick::Body { body: b } if body.is_none() => body = Some(b),
            _ => {}
        }
    }
    Ok((body.ok_or_else(|| EngineError::NotAvailable(missing.into()))?, faces))
}

/// The picked faces body by body, for the face commands that work across bodies (Offset Face, Move/Rotate on
/// faces, #202): "body" + "faces", with "more": [{"body", "faces"}, …] for faces of other bodies, or the picked
/// faces of every body, in the order they were picked.
pub(super) fn face_targets(s: &Session, p: &Params, missing: &str) -> Result<Vec<(ItemId, Vec<u32>)>> {
    let mut out: Vec<(ItemId, Vec<u32>)> = Vec::new();
    if p.has("body") {
        out.push(face_target(s, p, missing)?);
        if p.has("more") {
            let more: Vec<Value> = p.parse("more")?;
            for m in &more {
                let mp = Params::new(m);
                out.push((mp.id("body")?, mp.u32s("faces")?));
            }
        }
    } else {
        for pick in &s.selection {
            if let Pick::Face { body, face } = *pick {
                match out.iter_mut().find(|(b, _)| *b == body) {
                    Some((_, faces)) => faces.push(face),
                    None => out.push((body, vec![face])),
                }
            }
        }
    }
    out.retain(|(_, faces)| !faces.is_empty());
    let mut seen = Vec::new();
    for (body, _) in &out {
        if seen.contains(body) {
            return Err(EngineError::BadParams(format!("body {} is named twice", body.0)));
        }
        seen.push(*body);
    }
    if out.is_empty() {
        return Err(EngineError::NotAvailable(missing.into()));
    }
    Ok(out)
}

/// How far the flat face `opposite` lies behind the flat face `face` of the same body.
///
/// # Errors
///
/// `BadParams` when they are one face, either isn't flat, they aren't parallel, or `opposite` isn't behind `face`.
pub fn face_gap(k: &dyn Kernel, b: &Body, face: u32, opposite: u32) -> Result<f64> {
    if face == opposite {
        return Err(EngineError::BadParams("the opposite face is the moved face itself".into()));
    }
    let plane = |f| k.face_plane(&b.shape, f)?.ok_or_else(|| EngineError::BadParams("a total is between two flat faces".into()));
    let (moved, far) = (plane(face)?, plane(opposite)?);
    if moved.normal.dot(far.normal).abs() < 1.0 - 1e-6 {
        return Err(EngineError::BadParams("the opposite face isn't parallel".into()));
    }
    let gap = (moved.origin - far.origin).dot(moved.normal);
    if gap <= 1e-9 {
        return Err(EngineError::BadParams("the opposite face isn't behind the moved face".into()));
    }
    Ok(gap)
}

pub(super) fn offset_face(s: &mut Session, p: &Params) -> Result<Value> {
    let distance = p.f64("distance")?;
    let targets = face_targets(s, p, "select the faces to offset")?;
    // Distance Type: "offset" moves the faces by the distance; "total" puts one that far from a face opposite; "radius"
    // and "diameter" make round faces that size.
    let distance = match p.opt_str("distance_type").unwrap_or("offset") {
        "offset" => distance,
        kind @ ("radius" | "diameter") => {
            if distance <= 0.0 {
                return Err(EngineError::BadParams(format!("the {kind} must be positive")));
            }
            let radius = if kind == "diameter" { distance / 2.0 } else { distance };
            let mut by: Option<f64> = None;
            for (body, faces) in &targets {
                let b = s.doc.body(*body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
                for &f in faces {
                    let (r, outside) =
                        round_size(s, b, f).ok_or_else(|| EngineError::NotAvailable("Radius and Diameter work on round faces".into()))?;
                    let d = if outside { radius - r } else { r - radius };
                    if by.is_some_and(|x| (x - d).abs() > 1e-9) {
                        return Err(EngineError::NotAvailable("the round faces have different radii".into()));
                    }
                    by = Some(d);
                }
            }
            by.unwrap_or(0.0)
        }
        "total" => {
            if distance <= 0.0 {
                return Err(EngineError::BadParams("the total must be above 0".into()));
            }
            let [(body, faces)] = targets.as_slice() else {
                return Err(EngineError::BadParams("a total moves one face".into()));
            };
            let &[face] = faces.as_slice() else {
                return Err(EngineError::BadParams("a total moves one face".into()));
            };
            if !p.has("opposite") {
                return Err(EngineError::BadParams("a total needs its opposite face".into()));
            }
            let opposite: Value = p.parse("opposite")?;
            let opposite = Params::new(&opposite);
            if opposite.id("body")? != *body {
                return Err(EngineError::BadParams("the opposite face is on another body".into()));
            }
            let b = s.doc.body(*body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
            distance - face_gap(s.kernel.as_ref(), b, face, opposite.parse("face")?)?
        }
        other => return Err(EngineError::BadParams(format!("distance_type is offset, total, radius or diameter, not {other:?}"))),
    };
    let first = targets[0].0;
    if distance.abs() < 1e-12 {
        return Ok(json!({ "body": first.0 }));
    }
    // Each body's faces offset in turn, all in this one step; the moved faces stay picked on every body.
    let mut picks = Vec::new();
    for (body, faces) in &targets {
        let b = s.doc.body(*body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
        let marks: Vec<Mark> = face_marks(b, faces).into_iter().map(|(p, n)| (p + n * distance, n)).collect();
        let shape = s.kernel.offset_faces(&b.shape, faces, distance)?;
        set_body_shape(s, *body, shape)?;
        repick_faces(s, *body, &marks);
        picks.append(&mut s.selection);
    }
    s.selection = picks;
    Ok(json!({ "body": first.0, "bodies": targets.iter().map(|(b, _)| b.0).collect::<Vec<_>>() }))
}

/// A point inside a face and its outward normal there.
pub(super) type Mark = (DVec3, DVec3);

/// For each face, the middle of its biggest triangle (well inside the face) and the outward normal there.
pub(super) fn face_marks(b: &shapecraft_doc::Body, faces: &[u32]) -> Vec<Mark> {
    let m = &b.mesh;
    let at = |i: u32| m.positions.get(i as usize).map(|q| DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64));
    faces
        .iter()
        .filter_map(|&face| {
            let (_, mid, n) = m
                .indices
                .as_chunks::<3>()
                .0
                .iter()
                .zip(&m.triangle_faces)
                .filter(|(_, f)| **f == face)
                .filter_map(|(t, _)| {
                    let (a, b, c) = (at(t[0])?, at(t[1])?, at(t[2])?);
                    let cross = (b - a).cross(c - a);
                    Some((cross.length(), (a + b + c) / 3.0, cross.normalize_or_zero()))
                })
                .max_by(|x, y| x.0.total_cmp(&y.0))?;
            Some((mid, n))
        })
        .collect()
}

/// Picks the faces of `body` lying at `marks` (each moved to where its face went), so a face that was pushed,
/// pulled or turned stays picked where it is now, whatever number the kernel gave it. Nothing stays picked when a
/// face can't be found (it was swallowed, or merged away).
pub(super) fn repick_faces(s: &mut Session, body: ItemId, marks: &[Mark]) {
    let found = s.doc.body(body).and_then(|b| {
        let m = &b.mesh;
        let (lo, hi) = m.bounds()?;
        let size = DVec3::from(hi.map(f64::from)).distance(DVec3::from(lo.map(f64::from)));
        let tol = (2e-3 * size).max(0.02);
        let at = |i: u32| m.positions.get(i as usize).map(|q| DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64));
        let mut faces: Vec<u32> = Vec::new();
        for &(p, n) in marks {
            let best = m
                .indices
                .as_chunks::<3>()
                .0
                .iter()
                .zip(&m.triangle_faces)
                .filter_map(|(t, &f)| {
                    let (a, b, c) = (at(t[0])?, at(t[1])?, at(t[2])?);
                    ((b - a).cross(c - a).normalize_or_zero().dot(n) > 0.7).then(|| (closest_on_triangle(p, a, b, c).distance(p), f))
                })
                .min_by(|x, y| x.0.total_cmp(&y.0))
                .filter(|(d, _)| *d < tol)?;
            if !faces.contains(&best.1) {
                faces.push(best.1);
            }
        }
        Some(faces)
    });
    s.selection = found.unwrap_or_default().into_iter().map(|face| Pick::Face { body, face }).collect();
}

/// The point of triangle abc nearest to p (Ericson, Real-Time Collision Detection 5.1.5).
pub fn closest_on_triangle(p: DVec3, a: DVec3, b: DVec3, c: DVec3) -> DVec3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = va + vb + vc;
    if denom.abs() < 1e-300 {
        return a;
    }
    a + ab * (vb / denom) + ac * (vc / denom)
}

/// A cylinder-like face's radius (from the circles and arcs around it) and whether it bulges outwards (a boss,
/// not a hole).
pub(super) fn round_face(s: &Session, b: &shapecraft_doc::Body, face: u32) -> Option<(f64, bool)> {
    let axis = s.kernel.axis_of(&b.shape, shapecraft_kernel::SubShape::Face(face)).ok()??;
    let dir = axis.dir.normalize_or_zero();
    let radius = b.mesh.edge_ids.iter().zip(&b.mesh.edge_faces).filter(|(_, fs)| fs.contains(&face)).find_map(|(&e, _)| {
        match s.kernel.edge_curve(&b.shape, e).ok()? {
            shapecraft_kernel::EdgeCurve::Circle { radius, .. } => Some(radius),
            shapecraft_kernel::EdgeCurve::Arc { a, mid, b } => {
                let (ab, am) = (b - a, mid - a);
                let n = ab.cross(am);
                (n.length_squared() > 1e-18).then(|| ab.length() * am.length() * (b - mid).length() / (2.0 * n.length()))
            }
            _ => None,
        }
    });
    // (Cut at a slant it has no such edge.)
    let radius = radius.or_else(|| s.face_radius(b.id, face))?;
    // A triangle of the face: its normal points away from the axis on a boss, towards it in a hole.
    let t = b.mesh.triangle_faces.iter().position(|&f| f == face)?;
    let i = b.mesh.indices[t * 3] as usize;
    let (pos, nrm) = (glam::DVec3::from(b.mesh.positions[i].map(f64::from)), glam::DVec3::from(b.mesh.normals[i].map(f64::from)));
    let off = pos - axis.origin;
    let radial = off - dir * off.dot(dir);
    Some((radius, radial.dot(nrm) >= 0.0))
}

/// The size Offset Face's Radius and Diameter start from: a round face's radius, and whether the face is the outside of
/// a boss (a hole's looks inwards). None for a flat face.
pub fn round_size(s: &Session, b: &Body, face: u32) -> Option<(f64, bool)> {
    if s.kernel.face_plane(&b.shape, face).ok().flatten().is_some() {
        return None;
    }
    round_face(s, b, face)
}

/// Replace Face: each face ends up on the target plane. A parallel target is a plain face offset (the
/// neighbours stretch to follow); a tilted one adds the face's prism up to the plane, or cuts away what lies
/// past it. A target across the face's own direction can't be met.
pub(super) fn replace_face(s: &mut Session, p: &Params) -> Result<Value> {
    const CANT: &str = "The selected face can't be replaced.";
    let to: Value = p.parse("to")?;
    let t = Params::new(&to);
    // A round or free-form target: its surface, carried on past its edges.
    let curved = if t.has("body") {
        let id = t.id("body")?;
        let b = s.doc.body(id).ok_or_else(|| EngineError::BadParams(format!("no body {}", id.0)))?;
        let face = t.f64("face")? as u32;
        s.kernel.face_plane(&b.shape, face)?.is_none().then(|| (b.shape.clone(), face))
    } else {
        None
    };
    let (body, faces) = face_target(s, p, "select the faces to replace")?;
    if faces.is_empty() {
        return Err(EngineError::NotAvailable("select the faces to replace".into()));
    }
    if t.has("body") && t.id("body")? == body && faces.contains(&(t.f64("face")? as u32)) {
        return Err(EngineError::NotAvailable(CANT.into()));
    }
    if let Some((target, face)) = curved {
        let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
        let shape = fit_faces_to_surface(s, &b.shape.clone(), &faces, &target, face, p.bool_or("flip", false))?
            .ok_or_else(|| EngineError::NotAvailable(CANT.into()))?;
        set_body_shape(s, body, shape)?;
        s.selection.clear();
        return Ok(json!({ "body": body.0 }));
    }
    let (o_t, n_t) = face_frame(s, &to)?;
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    let t = n_t.normalize_or_zero();
    let marks: Vec<Mark> =
        face_marks(b, &faces).into_iter().map(|(p, n)| (p - t * (p - o_t).dot(t), if n.dot(t) >= 0.0 { t } else { -t })).collect();
    let shape = fit_faces_to_plane(s, &b.shape.clone(), &faces, o_t, n_t)?.ok_or_else(|| EngineError::NotAvailable(CANT.into()))?;
    set_body_shape(s, body, shape)?;
    repick_faces(s, body, &marks);
    Ok(json!({ "body": body.0 }))
}

/// The body with its flat `faces` brought onto the plane through `o_t` with normal `n_t`, neighbours stretching or
/// trimming to meet it (Replace Face, and faces turned about an axis in their own plane). `None` when a face isn't
/// flat or stands square to the plane.
fn fit_faces_to_plane(s: &Session, shape: &Shape, faces: &[u32], o_t: DVec3, n_t: DVec3) -> Result<Option<Shape>> {
    let t = n_t.normalize_or_zero();
    let mut planes = Vec::new();
    for &f in faces {
        let Some(fp) = s.kernel.face_plane(shape, f)? else { return Ok(None) };
        let n = fp.normal.normalize_or_zero();
        if n.dot(t).abs() < 0.05 {
            return Ok(None);
        }
        planes.push((f, fp.origin, n));
    }
    let Some(first) = planes.first().copied() else { return Ok(None) };
    // All parallel and the same distance away: one offset keeps fillets and stretches neighbours.
    let dist = |o: DVec3, n: DVec3| (o_t - o).dot(n);
    let parallel = planes.iter().all(|&(_, _, n)| n.dot(t).abs() > 1.0 - 1e-9);
    let d0 = dist(first.1, first.2);
    if parallel && planes.iter().all(|&(_, o, n)| (dist(o, n) - d0).abs() < 1e-9) {
        return Ok(Some(if d0.abs() < 1e-9 { shape.clone() } else { s.kernel.offset_faces(shape, faces, d0)? }));
    }
    let bb = s.kernel.bounds(shape)?;
    let reach = (bb.max - bb.min).length() + (o_t - bb.min).length() + (o_t - bb.max).length() + 1.0;
    let profiles = faces.iter().map(|&f| s.kernel.face(shape, f)).collect::<std::result::Result<Vec<_>, _>>()?;
    let mut out = shape.clone();
    for (profile, &(_, _, n)) in profiles.iter().zip(&planes) {
        // The target's normal turned toward the face's outside: "below" the plane is the body's side.
        let up = if n.dot(t) > 0.0 { t } else { -t };
        let below = |c: DVec3| (c - o_t).dot(up) < 0.0;
        // A prism the plane misses stays whole.
        let halves = |prism: Shape| s.kernel.split_by_plane(&prism, o_t, up).unwrap_or_else(|_| vec![prism]);
        for piece in halves(s.kernel.prism(profile, n * reach)?) {
            if below(s.kernel.mass_props(&piece)?.centroid) {
                out = s.kernel.boolean(BoolOp::Union, &out, &piece)?;
            }
        }
        for piece in halves(s.kernel.prism(profile, -n * reach)?) {
            if !below(s.kernel.mass_props(&piece)?.centroid) {
                out = s.kernel.boolean(BoolOp::Subtract, &out, &piece)?;
            }
        }
    }
    Ok(Some(out))
}

/// The body with its flat `faces` brought onto a curved face's surface: grown out to it where it lies outside, cut
/// back to it where it lies inside (where the surface is met both ways, the nearer; `flip` takes the other). The
/// neighbours carry on (tapered walls stay tapered) as far as the kernel can take them, else the walls go straight.
/// `None` when a face isn't flat or the surface doesn't cover it.
fn fit_faces_to_surface(s: &Session, shape: &Shape, faces: &[u32], target: &Shape, face: u32, flip: bool) -> Result<Option<Shape>> {
    use shapecraft_kernel::SubShape;
    /// What lies between a face and the surface, one way: where it stands on the face, how far it goes, the solid.
    struct Between {
        base: DVec3,
        depth: f64,
        outwards: bool,
        piece: Shape,
    }
    let (bb, tb) = (s.kernel.bounds(shape)?, s.kernel.bounds(target)?);
    let reach = bb.min.distance(bb.max) + tb.min.distance(tb.max) + (bb.min + bb.max).distance(tb.min + tb.max) / 2.0 + 1.0;
    let near = reach * 1e-3;
    let mut out = shape.clone();
    for &f in faces {
        let Some(fp) = s.kernel.face_plane(shape, f)? else { return Ok(None) };
        let n = fp.normal.normalize_or_zero();
        let profile = s.kernel.face(shape, f)?;
        let pieces_of = |block: &Shape, outwards: bool, length: f64| -> Result<Vec<Between>> {
            let way = if outwards { n } else { -n };
            let skin = s.kernel.prism(&profile, way * 0.01)?;
            let end = s.kernel.translate(&profile, way * length)?;
            let mut found = Vec::new();
            for piece in s.kernel.split_by_face(block, target, face)? {
                let Ok(on) = s.kernel.boolean(BoolOp::Intersect, &piece, &skin).and_then(|c| s.kernel.mass_props(&c)) else { continue };
                if !(on.volume.is_finite() && on.volume.abs() > 1e-9) {
                    continue;
                }
                // What runs on to the far end isn't closed off by the surface.
                if s.kernel.distance(&piece, SubShape::Whole, &end, SubShape::Whole)?.distance < 1e-6 {
                    continue;
                }
                let pb = s.kernel.bounds(&piece)?;
                let depth = (0..8)
                    .map(|i| {
                        let pick = |bit: u32, lo: f64, hi: f64| if i >> bit & 1 == 0 { lo } else { hi };
                        let q = DVec3::new(pick(0, pb.min.x, pb.max.x), pick(1, pb.min.y, pb.max.y), pick(2, pb.min.z, pb.max.z));
                        (q - fp.origin).dot(way)
                    })
                    .fold(0.0, f64::max);
                let base = on.centroid - n * (on.centroid - fp.origin).dot(n);
                found.push(Between { base, depth, outwards, piece });
            }
            Ok(found)
        };
        let mut all = pieces_of(&s.kernel.prism(&profile, n * reach)?, true, reach)?;
        all.extend(pieces_of(&s.kernel.prism(&profile, -n * reach)?, false, reach)?);
        // Over one part of the face, one way only.
        let keep: Vec<bool> = all
            .iter()
            .map(|a| {
                !all.iter().any(|b| {
                    b.outwards != a.outwards
                        && a.base.distance(b.base) < near
                        && if flip { b.depth > a.depth } else { b.depth < a.depth || (b.depth == a.depth && b.outwards) }
                })
            })
            .collect();
        let mut kept: Vec<Between> = all.into_iter().zip(keep).filter_map(|(p, k)| k.then_some(p)).collect();
        if kept.is_empty() {
            return Ok(None);
        }
        // With the neighbours carried on: the slab an offset adds or takes away, cut the same way.
        for outwards in [true, false] {
            let depth = kept.iter().filter(|p| p.outwards == outwards).map(|p| p.depth).fold(0.0, f64::max);
            if depth <= 0.0 {
                continue;
            }
            let length = depth * 1.05 + 0.1;
            let slab = s.kernel.offset_faces(shape, &[f], if outwards { length } else { -length }).and_then(|moved| {
                let (a, b) = if outwards { (&moved, shape) } else { (shape, &moved) };
                s.kernel.boolean(BoolOp::Subtract, a, b)
            });
            let Ok(slab) = slab else { continue };
            for part in pieces_of(&slab, outwards, length).unwrap_or_default() {
                if let Some(k) = kept.iter_mut().find(|k| k.outwards == outwards && k.base.distance(part.base) < near) {
                    k.piece = part.piece;
                }
            }
        }
        for k in &kept {
            out = s.kernel.boolean(if k.outwards { BoolOp::Union } else { BoolOp::Subtract }, &out, &k.piece)?;
        }
    }
    Ok(Some(out))
}

/// Project as Edge: imprints the items' outlines on a face, projected along its normal. A
/// sketch goes along its own normal onto a face that isn't flat.
pub(super) fn project_edge(s: &mut Session, p: &Params) -> Result<Value> {
    let to: Value = p.parse("to")?;
    let to = Params::new(&to);
    let (body, face) = (to.id("body")?, to.f64("face")? as u32);
    let items: Vec<Value> = if p.has("items") {
        p.parse("items")?
    } else {
        s.selection
            .iter()
            .filter_map(|pk| match *pk {
                Pick::Edge { body, edge } => Some(json!({ "body": body.0, "edge": edge })),
                Pick::Face { body: b, face: f } if (b, f) != (body, face) => Some(json!({ "body": b.0, "face": f })),
                Pick::Region { sketch, region } => Some(json!({ "sketch": sketch.0, "region": region })),
                _ => None,
            })
            .collect()
    };
    if items.is_empty() {
        return Err(EngineError::NotAvailable("select edges, faces or sketch regions to project".into()));
    }
    if items.len() > 10_000 {
        return Err(EngineError::BadParams("too many items".into()));
    }
    let mut tools = Vec::new();
    let mut lines = Vec::new();
    for v in &items {
        let it = Params::new(v);
        if it.has("sketch") {
            let sketch = it.id("sketch")?;
            tools.push((profile_face(s, Profile::Region { sketch, region: it.f64("region")? as u32 })?, None));
            lines.push(s.doc.sketch(sketch).map(|sk| sk.plane.normal()));
            continue;
        }
        lines.push(None);
        let b = it.id("body")?;
        let shape = s.doc.body(b).ok_or_else(|| EngineError::BadParams(format!("no body {}", b.0)))?.shape.clone();
        if it.has("edge") {
            tools.push((shape, Some(it.f64("edge")? as u32)));
        } else {
            tools.push((s.kernel.face(&shape, it.f64("face")? as u32)?, None));
        }
    }
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    let shape = s.kernel.imprint_along(&b.shape, face, &tools, &lines)?;
    set_body_shape(s, body, shape)?;
    s.selection.clear();
    Ok(json!({ "body": body.0 }))
}

/// Turns a straight or round edge of a body about an axis by `degrees`: the faces round it follow. A zero angle
/// changes nothing. Gives the edge's number afterwards when it can be found; the selection is left alone.
pub(super) fn turn_edge(s: &mut Session, body: ItemId, edge: u32, axis: shapecraft_kernel::Axis, degrees: f64) -> Result<Option<u32>> {
    if degrees.abs() < 1e-9 {
        return Ok(Some(edge));
    }
    let rot = glam::DMat3::from_axis_angle(axis.dir.normalize(), degrees.to_radians());
    move_one_edge(s, body, edge, rot, axis.origin - rot * axis.origin)
}

const CROSSES: &str = "the edge can't move that far: the body would cross itself";

/// Moves or turns one edge of a body by x' = linear·x + offset, the faces beside it following and every other edge
/// staying ([`shapecraft_kernel::Kernel::move_rim`]). A round edge is refused where the body would cross itself. Gives
/// the edge's number afterwards when it can be found.
fn move_one_edge(s: &mut Session, body: ItemId, edge: u32, linear: glam::DMat3, offset: DVec3) -> Result<Option<u32>> {
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    let round = is_closed(&b.mesh, edge);
    let under = if round { super::unround::move_under_rounds(s, b, &[edge], linear, offset)? } else { None };
    let (moved, now, check) = match under {
        Some((moved, now, check)) => (moved, now.first().copied(), check),
        None => {
            let (length, center) = length_and_center(s, &b.shape, edge)?;
            let moved = s.kernel.move_rim(&b.shape, edge, linear, offset)?;
            let now = edge_like(s, &moved, length, linear * center + offset)?;
            (moved, now, now.into_iter().collect())
        }
    };
    set_body_shape(s, body, moved)?;
    if round && s.doc.body(body).is_some_and(|b| crosses_itself(&b.mesh, &check)) {
        return Err(EngineError::NotAvailable(CROSSES.into()));
    }
    Ok(now)
}

/// Moves or turns several closed edges of a body together (x' = linear·x + offset), the fillets beside them kept.
/// Gives each edge's number afterwards, in the order given, `None` for one that can't be found. The selection is left
/// alone.
pub(super) fn move_edges(s: &mut Session, body: ItemId, edges: &[u32], linear: glam::DMat3, offset: DVec3) -> Result<Vec<Option<u32>>> {
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    let round = edges.iter().any(|e| is_closed(&b.mesh, *e));
    let under = if round { super::unround::move_under_rounds(s, b, edges, linear, offset)? } else { None };
    let (moved, now, check) = match under {
        Some((moved, now, check)) => (moved, now.into_iter().map(Some).collect(), check),
        None => {
            let was: Vec<(f64, DVec3)> = edges.iter().map(|e| length_and_center(s, &b.shape, *e)).collect::<Result<_>>()?;
            let moved = s.kernel.move_rims(&b.shape, edges, linear, offset)?;
            let now: Vec<Option<u32>> =
                was.iter().map(|(length, center)| edge_like(s, &moved, *length, linear * *center + offset)).collect::<Result<_>>()?;
            let found = now.iter().flatten().copied().collect();
            (moved, now, found)
        }
    };
    set_body_shape(s, body, moved)?;
    if s.doc.body(body).is_some_and(|b| crosses_itself(&b.mesh, &check)) {
        return Err(EngineError::NotAvailable(CROSSES.into()));
    }
    Ok(now)
}

/// Whether `e` is the kernel saying the edges aren't of the kind that moves together.
pub(super) fn not_rims(e: &EngineError) -> bool {
    matches!(e, EngineError::Kernel(e) if shapecraft_kernel::is_not_rims(e))
}

/// The edge with this length and center: a move or a turn keeps the one and carries the other along, and two circles
/// about one center differ in length.
pub(super) fn edge_like(s: &Session, shape: &Shape, length: f64, center: DVec3) -> Result<Option<u32>> {
    let near = 1e-4 * (1.0 + length);
    for e in 0..s.kernel.edge_count(shape)? {
        let (l, c) = length_and_center(s, shape, e)?;
        if (l - length).abs() < near && c.distance(center) < near {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// An edge's length and its center (a circle's own, whatever point the kernel measures it at).
pub(super) fn length_and_center(s: &Session, shape: &Shape, edge: u32) -> Result<(f64, DVec3)> {
    let (length, middle) = s.kernel.measure(shape, SubShape::Edge(edge))?;
    Ok(match s.kernel.edge_curve(shape, edge)? {
        EdgeCurve::Circle { center, .. } => (length, center),
        _ => (length, middle),
    })
}

/// Whether an edge runs back to where it starts.
fn is_closed(mesh: &Mesh, edge: u32) -> bool {
    mesh.edge_ids.iter().zip(&mesh.edges).filter(|(id, _)| **id == edge).any(|(_, line)| {
        let at = |p: Option<&[f32; 3]>| p.map(|p| Vec3::from(*p));
        line.len() > 2 && at(line.first()).zip(at(line.last())).is_some_and(|(a, z)| a.distance(z) < 1e-5 * (1.0 + a.length()))
    })
}

/// Whether a face beside one of `edges` passes through another face of the body.
fn crosses_itself(mesh: &Mesh, edges: &[u32]) -> bool {
    let beside: Vec<u32> =
        mesh.edge_ids.iter().zip(&mesh.edge_faces).filter(|(id, _)| edges.contains(id)).flat_map(|(_, faces)| *faces).collect();
    let size = mesh.bounds().map_or(1.0, |(lo, hi)| Vec3::from(lo).distance(Vec3::from(hi))) as f64;
    let at = |i: u32| mesh.positions.get(i as usize).map(|p| Vec3::from(*p).as_dvec3());
    let all: Vec<(u32, Triangle)> = mesh
        .indices
        .as_chunks::<3>()
        .0
        .iter()
        .zip(&mesh.triangle_faces)
        .filter_map(|(t, f)| Some((*f, [at(t[0])?, at(t[1])?, at(t[2])?])))
        .collect();
    let mut own: Vec<Triangle> = all.iter().filter(|(f, _)| beside.contains(f)).map(|(_, t)| *t).collect();
    let mut all: Vec<Triangle> = all.into_iter().map(|(_, t)| t).collect();
    any_crossing(&mut own, &mut all, 1e-5 * size)
}

type Triangle = [DVec3; 3];

/// The box round some triangles.
fn box_of(list: &[Triangle]) -> (DVec3, DVec3) {
    list.iter().flatten().fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), p| (lo.min(*p), hi.max(*p)))
}

/// Whether a triangle of `a` passes through one of `b`: the longer list is halved along its box until the boxes are
/// apart or few are left. Triangles that meet at a corner don't count.
fn any_crossing(a: &mut [Triangle], b: &mut [Triangle], near: f64) -> bool {
    let ((alo, ahi), (blo, bhi)) = (box_of(a), box_of(b));
    if alo.cmpgt(bhi).any() || blo.cmpgt(ahi).any() {
        return false;
    }
    if a.len().max(b.len()) <= 8 {
        return a.iter().any(|t| {
            b.iter().any(|u| {
                let ((tlo, thi), (ulo, uhi)) = (box_of(&[*t]), box_of(&[*u]));
                !(tlo.cmpgt(uhi).any() || ulo.cmpgt(thi).any())
                    && !t.iter().any(|p| u.iter().any(|q| p.distance(*q) < near))
                    && (side_through(t, u, near) || side_through(u, t, near))
            })
        });
    }
    let split_a = a.len() >= b.len();
    let (long, other, size) = if split_a { (a, b, ahi - alo) } else { (b, a, bhi - blo) };
    let axis = size.max_position();
    let middle = long.len() / 2;
    long.select_nth_unstable_by(middle, |t, u| (t[0] + t[1] + t[2])[axis].total_cmp(&(u[0] + u[1] + u[2])[axis]));
    let (low, high) = long.split_at_mut(middle);
    any_crossing(low, other, near) || any_crossing(high, other, near)
}

/// Whether a side of triangle `a` passes through triangle `b` (its own sides count), both ends `near` or more from its
/// plane.
fn side_through(a: &Triangle, b: &Triangle, near: f64) -> bool {
    let normal = (b[1] - b[0]).cross(b[2] - b[0]).normalize_or_zero();
    [(a[0], a[1]), (a[1], a[2]), (a[2], a[0])].into_iter().any(|(p, q)| {
        let (dp, dq) = ((p - b[0]).dot(normal), (q - b[0]).dot(normal));
        if dp.abs() < near || dq.abs() < near || (dp > 0.0) == (dq > 0.0) {
            return false;
        }
        let hit = p + (q - p) * (dp / (dp - dq));
        [(b[0], b[1]), (b[1], b[2]), (b[2], b[0])].into_iter().all(|(u, v)| normal.cross((v - u).normalize_or_zero()).dot(hit - u) > -near)
    })
}

/// Leaves the moved edges picked (those that were found), and known to the next step as the ones this step moved: the
/// step keeps a `mark` of its own, which the next one remembers.
fn pick_moved(s: &mut Session, p: &Params, body: ItemId, now: &[Option<u32>]) -> Result<()> {
    const MARK: &str = "mark";
    let mark = if p.has(MARK) {
        p.f64(MARK)? as u64
    } else {
        let steps = s.doc.history.iter().chain(&s.doc.future);
        let marks = steps.flat_map(|h| &h.entries).filter_map(|e| e.params.get(MARK)?.as_u64());
        marks.max().unwrap_or(0).saturating_add(1)
    };
    let mut logged = p.all().clone();
    if let Some(params) = logged.as_object_mut() {
        params.insert(MARK.into(), json!(mark));
    }
    s.log_params = Some(logged);
    let found: Vec<u32> = now.iter().flatten().copied().collect();
    s.selection = found.iter().map(|edge| Pick::Edge { body, edge: *edge }).collect();
    s.moved_edges = s.doc.body(body).filter(|_| !found.is_empty()).map(|b| (body, now.to_vec(), mark, b.mesh.clone()));
    Ok(())
}

const SEVERAL_ROUND: &str = "several edges move together only when all of them are round";
const ONE_BODY: &str = "pick edges of one body to move them together";
const NOT_BETWEEN: &str = "these edges move together only between round walls and flat ends";
const ONLY_PART: &str = "this is only part of the fillet's edge, which a turn can split: undo the turn to move the edge further";

/// The turn a command asks for ("origin", "axis", "angle" in degrees).
fn turn_asked(p: &Params) -> Result<(shapecraft_kernel::Axis, f64)> {
    let (origin, axis, angle) = (p.vec3("origin")?, p.vec3("axis")?, p.f64("angle")?);
    if !origin.is_finite() || !axis.is_finite() || axis.length() < 1e-12 || !angle.is_finite() {
        return Err(EngineError::BadParams("a turn needs a finite origin, axis and angle".into()));
    }
    Ok((shapecraft_kernel::Axis::new(origin, axis.normalize()), angle))
}

/// [`move_edges`], saying why when the edges aren't of the kind that moves together.
fn move_together(s: &mut Session, body: ItemId, edges: &[u32], linear: glam::DMat3, offset: DVec3) -> Result<Vec<Option<u32>>> {
    move_edges(s, body, edges, linear, offset).map_err(|e| if not_rims(&e) { EngineError::NotAvailable(NOT_BETWEEN.into()) } else { e })
}

/// [`move_edge`] with several edges of one body: all round ones, moved or turned together. They stay picked.
fn move_several(s: &mut Session, p: &Params, body: ItemId, edges: &[u32]) -> Result<Value> {
    if edges.len() > shapecraft_kernel::MAX_RIMS {
        return Err(EngineError::BadParams(format!("at most {} edges move together", shapecraft_kernel::MAX_RIMS)));
    }
    if edges.iter().enumerate().any(|(k, e)| edges.iter().skip(k + 1).any(|f| f == e)) {
        return Err(EngineError::BadParams("an edge is named twice".into()));
    }
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    for &edge in edges {
        if !b.mesh.edge_ids.contains(&edge) {
            return Err(EngineError::BadParams(format!("body {} has no edge {edge}", body.0)));
        }
        if !is_closed(&b.mesh, edge) {
            let part = super::unround::is_part_of_ring(s, b, edge)?;
            return Err(EngineError::NotAvailable(if part { ONLY_PART } else { SEVERAL_ROUND }.into()));
        }
    }
    let now = if p.has("angle") {
        let (axis, angle) = turn_asked(p)?;
        if angle.abs() < 1e-9 {
            edges.iter().copied().map(Some).collect()
        } else {
            let rot = glam::DMat3::from_axis_angle(axis.dir.normalize(), angle.to_radians());
            move_together(s, body, edges, rot, axis.origin - rot * axis.origin)?
        }
    } else {
        let by = p.vec3("by")?;
        if !by.is_finite() {
            return Err(EngineError::BadParams("by must be finite".into()));
        }
        if by.length() < 1e-12 {
            return Ok(json!({ "body": body.0 }));
        }
        move_together(s, body, edges, glam::DMat3::IDENTITY, by)?
    };
    pick_moved(s, p, body, &now)?;
    Ok(json!({ "body": body.0 }))
}

/// Moves an edge of a body. A round one moves alone, the faces beside it running straight to it. A straight one: each
/// flat face beside it turns about its far side to meet the moved edge (a face the move stays within just stretches);
/// refused beside faces that aren't flat. The edge stays picked. Several round edges of one body (`"edges"`, or all
/// picked) move together.
pub(super) fn move_edge(s: &mut Session, p: &Params) -> Result<Value> {
    const CANT: &str = "this edge can't be moved";
    const SELECT: &str = "select one edge to move";
    let (body, edges) = if p.has("edge") {
        (p.id("body")?, vec![p.f64("edge")? as u32])
    } else if p.has("edges") {
        (p.id("body")?, p.u32s("edges")?)
    } else {
        let picked = |pick: &Pick| match pick {
            Pick::Edge { body, edge } => Some((*body, *edge)),
            _ => None,
        };
        let picked: Vec<(ItemId, u32)> =
            s.selection.iter().map(picked).collect::<Option<_>>().ok_or_else(|| EngineError::NotAvailable(SELECT.into()))?;
        let &(body, _) = picked.first().ok_or_else(|| EngineError::NotAvailable(SELECT.into()))?;
        if picked.iter().any(|(other, _)| *other != body) {
            return Err(EngineError::NotAvailable(ONE_BODY.into()));
        }
        (body, picked.into_iter().map(|(_, edge)| edge).collect())
    };
    let edge = match edges[..] {
        [edge] => edge,
        [] => return Err(EngineError::BadParams("'edges' must name an edge".into())),
        _ => return move_several(s, p, body, &edges),
    };
    if let Some(b) = s.doc.body(body)
        && !is_closed(&b.mesh, edge)
        && super::unround::is_part_of_ring(s, b, edge)?
    {
        return Err(EngineError::NotAvailable(ONLY_PART.into()));
    }
    // A turn ("origin", "axis", "angle" in degrees): the edge's ends (or the whole rim) go round the axis and the
    // faces round them follow.
    if p.has("angle") {
        let (axis, angle) = turn_asked(p)?;
        let now = turn_edge(s, body, edge, axis, angle)?;
        pick_moved(s, p, body, &[now])?;
        return Ok(json!({ "body": body.0 }));
    }
    let by = p.vec3("by")?;
    if !by.is_finite() {
        return Err(EngineError::BadParams("by must be finite".into()));
    }
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    if by.length() < 1e-12 {
        return Ok(json!({ "body": body.0 }));
    }
    let m = b.mesh.clone();
    let k =
        m.edge_ids.iter().position(|e| *e == edge).ok_or_else(|| EngineError::BadParams(format!("body {} has no edge {edge}", body.0)))?;
    let pts: Vec<DVec3> =
        m.edges.get(k).map(|l| l.iter().map(|q| DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64)).collect()).unwrap_or_default();
    let (Some(&a), Some(&e)) = (pts.first(), pts.last()) else { return Err(EngineError::NotAvailable(CANT.into())) };
    if is_closed(&m, edge) {
        let now = move_one_edge(s, body, edge, glam::DMat3::IDENTITY, by)?;
        pick_moved(s, p, body, &[now])?;
        return Ok(json!({ "body": body.0 }));
    }
    let dir = (e - a).normalize_or_zero();
    // Straight: every point on the line through its ends.
    if dir.length() < 0.5 || pts.iter().any(|q| (*q - a).cross(dir).length() > 1e-6 * (1.0 + (e - a).length())) {
        return Err(EngineError::NotAvailable(CANT.into()));
    }
    let faces: Vec<u32> = m.edge_faces.get(k).map(|f| f.iter().copied().filter(|f| *f != u32::MAX).collect()).unwrap_or_default();
    let mut shape = b.shape.clone();
    let count = s.kernel.face_count(&shape)?;
    let moved = a + by;
    for f in faces {
        let fp = s.kernel.face_plane(&shape, f)?.ok_or_else(|| EngineError::NotAvailable(CANT.into()))?;
        let n = fp.normal.normalize_or_zero();
        if by.dot(n).abs() < 1e-9 {
            continue;
        }
        // The face's far side: its mesh point farthest from the edge's line stays where it is.
        let far = m
            .indices
            .as_chunks::<3>()
            .0
            .iter()
            .enumerate()
            .filter(|(t, _)| m.triangle_faces.get(*t) == Some(&f))
            .flat_map(|(_, tri)| {
                tri.iter().filter_map(|i| m.positions.get(*i as usize)).map(|q| DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64))
            })
            .max_by(|p, q| (*p - a).cross(dir).length().total_cmp(&(*q - a).cross(dir).length()))
            .ok_or_else(|| EngineError::NotAvailable(CANT.into()))?;
        let mut normal = dir.cross(far - moved).normalize_or_zero();
        if normal.length() < 0.5 {
            return Err(EngineError::NotAvailable(CANT.into()));
        }
        if normal.dot(n) < 0.0 {
            normal = -normal;
        }
        shape = fit_faces_to_plane(s, &shape, &[f], moved, normal)?.ok_or_else(|| EngineError::NotAvailable(CANT.into()))?;
    }
    let same = s.kernel.face_count(&shape).is_ok_and(|n| n == count);
    set_body_shape(s, body, shape)?;
    // The moved edge keeps its pick: the new edge whose ends sit where the old ones went (ids can change).
    let (a2, e2) = (a + by, e + by);
    let found = s.doc.body(body).and_then(|b| {
        let near = |q: &[f32; 3], p: DVec3| DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64).distance(p) < 1e-4 * (1.0 + (e - a).length());
        b.mesh.edges.iter().zip(&b.mesh.edge_ids).find_map(|(l, id)| {
            let (f, z) = (l.first()?, l.last()?);
            ((near(f, a2) && near(z, e2)) || (near(f, e2) && near(z, a2))).then_some(*id)
        })
    });
    s.selection = match found {
        Some(edge) if same => vec![Pick::Edge { body, edge }],
        _ => Vec::new(),
    };
    Ok(json!({ "body": body.0 }))
}

/// Moves or turns some of a body's faces, the way Move/Rotate does with faces picked: the rest of the body
/// follows. Flat faces slid along their own normal are offset; anything else is cut out of the body as a feature
/// (the body with those faces removed, against the body as it is) and put back moved. With `copy` the faces stay
/// where they are and a second set goes to the new place in the same body (a hole's wall makes a second hole, #161).
pub(super) fn move_faces(s: &mut Session, p: &Params) -> Result<Value> {
    // Faces of several bodies (#202): each body's faces move in turn, all in this one step.
    let targets = face_targets(s, p, "select the faces to move")?;
    let mut picks = Vec::new();
    for (body, faces) in &targets {
        move_faces_of(s, p, *body, faces)?;
        picks.append(&mut s.selection);
    }
    s.selection = picks;
    Ok(json!({ "body": targets[0].0.0, "bodies": targets.iter().map(|(b, _)| b.0).collect::<Vec<_>>() }))
}

/// [`move_faces`] on one body's faces.
fn move_faces_of(s: &mut Session, p: &Params, body: ItemId, faces: &[u32]) -> Result<Value> {
    let by = if p.has("by") { p.vec3("by")? } else { DVec3::ZERO };
    let turn = if p.has("angle") {
        let (origin, dir, angle) = (p.vec3("origin")?, p.vec3("axis")?, p.f64("angle")?);
        if !angle.is_finite() || dir.length() < 1e-12 {
            return Err(EngineError::BadParams("rotate needs an axis and a finite angle".into()));
        }
        (angle.abs() > 1e-12).then(|| (shapecraft_kernel::Axis::new(origin, dir.normalize()), angle.to_radians()))
    } else {
        None
    };
    shift_faces(s, body, faces, by, turn, p.bool_or("copy", false))
}

/// Slides and/or turns (`turn`: axis and angle in radians) the given faces of a body: the faces are turned, then slid by `by`.
/// With `copy` the faces stay and a second set goes to the new place.
pub(super) fn shift_faces(
    s: &mut Session,
    body: ItemId,
    faces: &[u32],
    by: DVec3,
    turn: Option<(shapecraft_kernel::Axis, f64)>,
    copy: bool,
) -> Result<Value> {
    let b = s.doc.body(body).ok_or_else(|| EngineError::BadParams(format!("no body {}", body.0)))?;
    let count = s.kernel.face_count(&b.shape)?;
    if let Some(f) = faces.iter().find(|f| **f >= count) {
        return Err(EngineError::BadParams(format!("body {} has no face {f}", body.0)));
    }
    let shape = b.shape.clone();
    if !by.is_finite() {
        return Err(EngineError::BadParams("by must be finite".into()));
    }
    if by.length() < 1e-12 && turn.is_none() {
        return Ok(json!({ "body": body.0 }));
    }
    // Where each face goes: turned, then slid.
    let spin = |v: DVec3, (axis, angle): (shapecraft_kernel::Axis, f64)| {
        let d = axis.dir.normalize_or_zero();
        let (sin, cos) = angle.sin_cos();
        v * cos + d.cross(v) * sin + d * d.dot(v) * (1.0 - cos)
    };
    let marks: Vec<Mark> = face_marks(b, faces)
        .into_iter()
        .map(|(p, n)| match turn {
            Some(t) => (t.0.origin + spin(p - t.0.origin, t) + by, spin(n, t)),
            None => (p + by, n),
        })
        .collect();
    // Round walls (each face a band between closed edges): their edges move, the faces at their ends following.
    if !copy && let Some(edges) = wall_edges(s, b, faces)? {
        let (linear, offset) = match turn {
            Some((axis, angle)) => {
                let rot = glam::DMat3::from_axis_angle(axis.dir.normalize(), angle);
                (rot, axis.origin - rot * axis.origin + by)
            }
            None => (glam::DMat3::IDENTITY, by),
        };
        match move_edges(s, body, &edges, linear, offset) {
            Ok(_) => {
                repick_faces(s, body, &marks);
                return Ok(json!({ "body": body.0 }));
            }
            // Not edges that move together (a hole through a plate): the body is as it was, for the ways below.
            Err(e) if not_rims(&e) => {}
            Err(e) => return Err(e),
        }
    }
    // Flat faces on one plane turned about an axis lying in that plane (a face about one of its own edges): the
    // faces tilt onto the turned plane, neighbours following.
    if let Some((axis, angle)) = turn
        && by.length() < 1e-12
        && !copy
    {
        let mut plane = None;
        let mut coplanar = true;
        for &f in faces {
            match (s.kernel.face_plane(&shape, f)?, plane) {
                (Some(fp), None) => plane = Some((fp.origin, fp.normal.normalize_or_zero())),
                (Some(fp), Some((o, n))) if fp.normal.normalize_or_zero().dot(n) > 1.0 - 1e-9 && (fp.origin - o).dot(n).abs() < 1e-6 => {}
                _ => coplanar = false,
            }
        }
        let d = axis.dir.normalize_or_zero();
        // (An origin read off the display mesh is a hair off the plane, more the larger the body: #257.)
        if let Some((o, n)) = plane.filter(|_| coplanar)
            && d.dot(n).abs() < 1e-5
            && (axis.origin - o).dot(n).abs() < 1e-3
        {
            let t = (axis, angle);
            let through = axis.origin + spin(o - axis.origin, t);
            if let Ok(Some(moved)) = fit_faces_to_plane(s, &shape, faces, through, spin(n, t)) {
                return moved_faces(s, body, &marks, moved);
            }
        }
    }
    // Flat faces sharing one normal, slid along it: an offset keeps every neighbour attached.
    if turn.is_none() && !copy {
        let mut normal = None;
        let mut flat = true;
        for &f in faces {
            match s.kernel.face_plane(&shape, f)? {
                Some(fp) if normal.is_none_or(|n: DVec3| n.dot(fp.normal) > 1.0 - 1e-9) => normal = Some(fp.normal),
                _ => flat = false,
            }
        }
        if let Some(n) = normal.filter(|_| flat)
            && by.normalize().dot(n).abs() > 1.0 - 1e-9
            && let Ok(moved) = s.kernel.offset_faces(&shape, faces, by.dot(n))
        {
            return moved_faces(s, body, &marks, moved);
        }
    }
    // Slid any other way: the faces go along and the faces around them tilt or bend to meet them, as observed.
    if turn.is_none()
        && !copy
        && let Ok(moved) = s.kernel.reshape_faces(&shape, faces, by)
    {
        return moved_faces(s, body, &marks, moved);
    }
    let place = |s: &Session, piece: &Shape| -> Result<Shape> {
        let mut out = piece.clone();
        if let Some((axis, angle)) = turn {
            out = s.kernel.rotate(&out, axis, angle)?;
        }
        if by.length() > 1e-12 {
            out = s.kernel.translate(&out, by)?;
        }
        Ok(out)
    };
    let FaceFeature { without, added, cut } = face_feature(s, &shape, faces, copy)?;
    let volume = |s: &Session, sh: &Shape| s.kernel.mass_props(sh).map(|m| m.volume).unwrap_or(0.0);
    let tiny = 1e-9 * volume(s, &shape).abs().max(1.0);
    let mut out = if copy { shape } else { without };
    if let Some(c) = &cut {
        out = s.kernel.boolean(BoolOp::Subtract, &out, &place(s, c)?)?;
    }
    if let Some(a) = &added {
        out = s.kernel.boolean(BoolOp::Union, &out, &place(s, a)?)?;
    }
    if volume(s, &out) <= tiny {
        return Err(EngineError::NotAvailable("moving these faces leaves nothing of the body".into()));
    }
    moved_faces(s, body, &marks, out)
}

/// The edges of `faces` when each is a round wall: not flat, with edges that all run back to where they start.
/// `None` when any face is something else, or there are more edges than move together.
fn wall_edges(s: &Session, b: &shapecraft_doc::Body, faces: &[u32]) -> Result<Option<Vec<u32>>> {
    let mut edges = Vec::new();
    for &f in faces {
        if s.kernel.face_plane(&b.shape, f)?.is_some() {
            return Ok(None);
        }
        let mut any = false;
        // The line where a wall closes on itself has the wall on both sides: it is no edge of the wall's.
        let ends = |beside: &[u32; 2]| beside.contains(&f) && beside[0] != beside[1];
        for (e, _) in b.mesh.edge_ids.iter().zip(&b.mesh.edge_faces).filter(|(_, beside)| ends(beside)) {
            if !is_closed(&b.mesh, *e) {
                return Ok(None);
            }
            any = true;
            if !edges.contains(e) {
                edges.push(*e);
            }
        }
        if !any {
            return Ok(None);
        }
    }
    Ok((!edges.is_empty() && edges.len() <= shapecraft_kernel::MAX_RIMS).then_some(edges))
}

/// Picked faces seen as a feature: the body without them, what they add to the body and what they cut from it.
pub(super) struct FaceFeature {
    pub without: Shape,
    pub added: Option<Shape>,
    pub cut: Option<Shape>,
}

/// Cuts `faces` out of `shape` as a feature (`remove_faces`, then `shape - without` for what they add and
/// `without - shape` for what they cut; each kept only when it has real volume). Faces that don't make a clean
/// feature on their own are refused ("pick the whole feature"), worded for a copy or a move by `copy`.
pub(super) fn face_feature(s: &Session, shape: &Shape, faces: &[u32], copy: bool) -> Result<FaceFeature> {
    let refused = || {
        let why = if copy {
            "these faces can't be copied on their own; pick the whole feature"
        } else {
            "these faces can't be moved on their own; pick the whole feature"
        };
        EngineError::NotAvailable(why.into())
    };
    let without = s.kernel.remove_faces(shape, faces).map_err(|_| refused())?;
    let volume = |sh: &Shape| s.kernel.mass_props(sh).map(|m| m.volume).unwrap_or(0.0);
    let tiny = 1e-9 * volume(shape).abs().max(1.0);
    let cut = s.kernel.boolean(BoolOp::Subtract, &without, shape).ok().filter(|c| volume(c) > tiny);
    let added = s.kernel.boolean(BoolOp::Subtract, shape, &without).ok().filter(|a| volume(a) > tiny);
    if cut.is_none() && added.is_none() {
        return Err(refused());
    }
    Ok(FaceFeature { without, added, cut })
}

/// Puts the moved body in and keeps the moved faces picked where they went (so the gizmo's next drag works on
/// them, and the highlight follows the faces).
fn moved_faces(s: &mut Session, body: ItemId, marks: &[Mark], shape: Shape) -> Result<Value> {
    set_body_shape(s, body, shape)?;
    repick_faces(s, body, marks);
    Ok(json!({ "body": body.0 }))
}
