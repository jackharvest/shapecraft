//! Rounding or bevelling several edges, or an edge of an existing round: the round comes off first, then the tool
//! runs on the corner it leaves; edges the kernel can't do in one go are done one after the other.

use glam::DVec3;
use shapecraft_doc::Body;
use shapecraft_kernel::{EdgeCurve, KernelError, Shape};

use super::faces::{edge_like, length_and_center, not_rims};
use crate::{EngineError, Result, Session};

/// A fillet or chamfer of a shape's edges, with the face on that shape that its first distance runs along.
type Run<'a> = dyn Fn(&Shape, &[u32], Option<u32>) -> Result<Shape> + 'a;

/// Runs a fillet or chamfer (`run`) on the picked `edges` of `body`, replacing the rounds
/// that border them: one round at a time (it comes off, then `run` on the corner it leaves), then `run` once on the
/// sharp edges. Rounds replaced together in one pass come out broken more often than one by one. Edges that won't
/// go in one `run` go one at a time (`together_or_apart`). A failure reads as `op`'s own ("This radius doesn't fit…").
///
/// `face` is the face of `body` that `run`'s first distance runs along; every step numbers the faces afresh, so it is
/// followed through them. On a round that comes off it is the face beside the picked edge instead.
pub(super) fn rework(
    s: &Session,
    body: &Body,
    edges: &[u32],
    op: &'static str,
    replace: bool,
    face: Option<u32>,
    run: &Run,
) -> Result<Shape> {
    // Replacing a round is a ShapeCraft Extra (`replace_rounds`), off by default since a round's side edge is normally refused.
    if !replace {
        return together_or_apart(s, &body.shape, edges, face, run);
    }
    let k = &s.kernel;
    // The faces either side of each picked edge, from the body's mesh (the kernel would walk every face).
    let mesh_faces = |e: u32| -> Vec<u32> {
        let mut out: Vec<u32> = body
            .mesh
            .edge_ids
            .iter()
            .zip(&body.mesh.edge_faces)
            .filter(|(id, _)| **id == e)
            .flat_map(|(_, fs)| fs.iter().copied().filter(|f| *f != u32::MAX))
            .collect();
        out.sort_unstable();
        out.dedup();
        out
    };
    // Each round with the picked edges along it; the rest are sharp.
    let mut rounds: Vec<(u32, Vec<u32>)> = Vec::new();
    let mut sharp = Vec::new();
    for &e in edges {
        match round_of(s, &body.shape, e, &mesh_faces(e))? {
            Some(f) => match rounds.iter_mut().find(|(r, _)| *r == f) {
                Some((_, list)) => list.push(e),
                None => rounds.push((f, vec![e])),
            },
            None => sharp.push(e),
        }
    }
    if rounds.is_empty() {
        return together_or_apart(s, &body.shape, edges, face, run);
    }
    let failed = |_| KernelError::Operation { op, message: format!("{op} failed: the old round couldn't be taken off") };
    // Where each picked edge lies, to find it again once the shape around it has changed.
    let mut middles = Vec::with_capacity(edges.len());
    for &e in edges {
        middles.push((e, middle(k.edge_curve(&body.shape, e)?)));
    }
    let middles_of =
        |list: &[u32]| -> Vec<DVec3> { list.iter().filter_map(|e| middles.iter().find(|(x, _)| x == e).map(|(_, p)| *p)).collect() };
    let (mut shape, mut face) = (body.shape.clone(), face);
    for (i, (round, picked)) in rounds.iter().enumerate() {
        // The first pass works on the body as it is; later ones find the round's edges again on what the earlier made.
        let (round, faces) = if i == 0 {
            (*round, picked.iter().map(|e| (*e, mesh_faces(*e))).collect::<Vec<_>>())
        } else {
            let found = find_edges(s, &shape, &middles_of(picked), op)?;
            let all = edge_faces(s, &shape)?;
            let faces: Vec<(u32, Vec<u32>)> = found.iter().map(|e| (*e, all.get(*e as usize).cloned().unwrap_or_default())).collect();
            let mut round = None;
            for (e, fs) in &faces {
                if round.is_none() {
                    round = round_of(s, &shape, *e, fs)?;
                }
            }
            (round.ok_or_else(|| failed(KernelError::InvalidInput(String::new())))?, faces)
        };
        let healed = k.remove_faces(&shape, &[round]).map_err(failed)?;
        let images = k.match_faces(&shape, &healed).map_err(failed)?;
        let mut corners = Vec::with_capacity(faces.len());
        for (e, fs) in &faces {
            let kept: Vec<u32> = fs.iter().copied().filter(|f| *f != round).collect();
            let mut candidates = Vec::new();
            for (f, img) in (0u32..).zip(&images) {
                if kept.is_empty() || img.is_some_and(|i| kept.contains(&i)) {
                    candidates.extend(k.face_edges(&healed, f)?);
                }
            }
            // ponytail: nearest middle next to the kept face; ambiguous only where a round is wider than half its edge.
            let at = middle(k.edge_curve(&shape, *e)?);
            corners.push(nearest(s, &healed, candidates, at)?.ok_or_else(|| failed(KernelError::InvalidInput(String::new())))?);
        }
        corners.sort_unstable();
        corners.dedup();
        let beside = faces.iter().flat_map(|(_, fs)| fs).copied().find(|f| *f != round);
        let kept = face.filter(|f| *f != round);
        let now = |f: Option<u32>| (0u32..).zip(&images).find(|(_, was)| f.is_some() && **was == f).map(|(n, _)| n);
        let next = together_or_apart(s, &healed, &corners, now(if kept.is_some() { kept } else { face.and(beside) }), run)?;
        face = follow(s, &healed, &next, now(kept))?;
        shape = next;
    }
    if !sharp.is_empty() {
        let found = find_edges(s, &shape, &middles_of(&sharp), op)?;
        shape = together_or_apart(s, &shape, &found, face, run)?;
    }
    Ok(shape)
}

/// `run` on all of `edges` at once; when that fails on several, on one edge at a time, each on what the last made, as
/// done by hand. The kernel can't always round several edges in one go where each works alone (the corners either side
/// of a narrow tab). An edge an earlier one took along (its tangent run) is left to it. Any failure on the way gives
/// the first one's error.
fn together_or_apart(s: &Session, shape: &Shape, edges: &[u32], face: Option<u32>, run: &Run) -> Result<Shape> {
    let first = match run(shape, edges, face) {
        Ok(done) => return Ok(done),
        Err(e) if edges.len() < 2 => return Err(e),
        Err(e) => e,
    };
    // Where each edge lies, and how far its middle may move as the rounds before it trim its ends.
    let mut spots = Vec::with_capacity(edges.len());
    for &e in edges {
        let curve = s.kernel.edge_curve(shape, e)?;
        spots.push((reach(&curve), middle(curve)));
    }
    let (mut out, mut face) = (shape.clone(), face);
    for (i, (reach, at)) in spots.into_iter().enumerate() {
        let edge = if i == 0 {
            edges[0]
        } else {
            match nearest(s, &out, 0..s.kernel.edge_count(&out)?, at)? {
                Some(e) if middle(s.kernel.edge_curve(&out, e)?).distance(at) <= reach => e,
                _ => continue,
            }
        };
        match run(&out, &[edge], face) {
            Ok(done) => {
                face = follow(s, &out, &done, face)?;
                out = done;
            }
            Err(_) => return Err(first),
        }
    }
    Ok(out)
}

/// The number on `after` of `face` of `before`, if it is still there.
fn follow(s: &Session, before: &Shape, after: &Shape, face: Option<u32>) -> Result<Option<u32>> {
    let Some(face) = face else { return Ok(None) };
    let came_from = s.kernel.match_faces(before, after)?;
    Ok((0u32..).zip(came_from).find(|(_, was)| *was == Some(face)).map(|(now, _)| now))
}

/// How far an edge's middle may move and still be that edge: a quarter of its length (a full circle's, its radius).
fn reach(c: &EdgeCurve) -> f64 {
    match c {
        EdgeCurve::Line { a, b } => a.distance(*b) / 4.0,
        EdgeCurve::Arc { a, mid, b } => (a.distance(*mid) + mid.distance(*b)) / 4.0,
        EdgeCurve::Circle { radius, .. } => *radius,
        EdgeCurve::Other { points } => points.windows(2).map(|w| w[0].distance(w[1])).sum::<f64>() / 4.0,
    }
}

/// A fillet that runs all the way round between two faces.
struct Ring {
    face: u32,
    radius: f64,
    beside: [u32; 2],
    /// Its two edges: length and center.
    sides: [(f64, DVec3); 2],
}

/// How far apart two circles are, by center and radius.
fn apart(a: (f64, DVec3), b: (f64, DVec3)) -> f64 {
    a.1.distance(b.1) + (a.0 - b.0).abs() / std::f64::consts::TAU
}

/// `face` as such a fillet; `around` is each edge's faces.
fn ring_of(s: &Session, shape: &Shape, face: u32, around: &[Vec<u32>]) -> Result<Option<Ring>> {
    let Some((radius, _)) = s.kernel.blend_of(shape, face)? else { return Ok(None) };
    let (mut beside, mut sides) = (Vec::new(), Vec::new());
    for e in s.kernel.face_edges(shape, face)? {
        let others = around.get(e as usize).into_iter().flatten().filter(|f| **f != face);
        for f in others {
            beside.push(*f);
            sides.push((e, length_and_center(s, shape, e)?));
        }
    }
    let ([one, other], [(e, first), (g, second)]) = (&beside[..], &sides[..]) else { return Ok(None) };
    let runs_along = |e: u32| Ok::<_, EngineError>(is_side(&s.kernel.edge_curve(shape, e)?, radius));
    let ring = one != other && runs_along(*e)? && runs_along(*g)?;
    Ok(ring.then_some(Ring { face, radius, beside: [*one, *other], sides: [*first, *second] }))
}

/// Whether an open edge is a piece of a fillet's edge that runs on smoothly: a face beside it is a fillet with two
/// ends against another one of its radius.
pub(super) fn is_part_of_ring(s: &Session, body: &Body, edge: u32) -> Result<bool> {
    let (k, shape) = (&s.kernel, &body.shape);
    if matches!(k.edge_curve(shape, edge)?, EdgeCurve::Line { .. }) {
        return Ok(false);
    }
    let around = edge_faces(s, shape)?;
    let radius = |f: u32| Ok::<_, EngineError>(k.blend_of(shape, f)?.map(|(r, _)| r));
    for &f in around.get(edge as usize).into_iter().flatten() {
        let Some(r) = radius(f)? else { continue };
        let mut twins = Vec::new();
        for e in k.face_edges(shape, f)? {
            for &g in around.get(e as usize).into_iter().flatten().filter(|g| **g != f) {
                if e != edge && radius(g)?.is_some_and(|x| (x - r).abs() < 1e-4 * r) {
                    twins.push(g);
                }
            }
        }
        // Both ends run into the same other piece.
        if twins.len() == 2 && twins[0] == twins[1] {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A moved shape, each picked edge's number afterwards (in order), and every edge to check around.
pub(super) type Moved = (Shape, Vec<u32>, Vec<u32>);

/// Moves the closed edges `edges` together (x' = linear·x + offset) on a body with fillets beside the faces that
/// change: a fillet that runs along one of them comes off, the sharp corner under it makes the whole move, and the
/// fillet goes back at its radius. So do the fillets at the far side of those faces when the move would break them.
/// `None` when there is no such fillet.
pub(super) fn move_under_rounds(s: &Session, body: &Body, edges: &[u32], linear: glam::DMat3, offset: DVec3) -> Result<Option<Moved>> {
    let (k, shape) = (&s.kernel, &body.shape);
    let around = edge_faces(s, shape)?;
    let mut rounds: Vec<Ring> = Vec::new();
    // Each picked edge's fillet (its place in `rounds`), and the faces that change.
    let mut own = Vec::with_capacity(edges.len());
    let mut changing: Vec<u32> = Vec::new();
    let mut changes = |faces: &[u32]| {
        for f in faces {
            if !changing.contains(f) {
                changing.push(*f);
            }
        }
    };
    for &edge in edges {
        let faces = around.get(edge as usize).map_or(&[][..], Vec::as_slice);
        let Some(f) = round_of(s, shape, edge, faces)? else {
            own.push(None);
            changes(faces);
            continue;
        };
        let at = match rounds.iter().position(|r| r.face == f) {
            Some(at) => at,
            None => match ring_of(s, shape, f, &around)? {
                Some(ring) => {
                    changes(&ring.beside);
                    rounds.push(ring);
                    rounds.len() - 1
                }
                None => return Ok(None),
            },
        };
        own.push(Some(at));
    }
    let along = rounds.len();
    for f in &changing {
        for e in k.face_edges(shape, *f)? {
            for g in around.get(e as usize).into_iter().flatten() {
                if !edges.contains(&e)
                    && !changing.contains(g)
                    && !rounds.iter().any(|r: &Ring| r.face == *g)
                    && let Some(ring) = ring_of(s, shape, *g, &around)?
                {
                    rounds.push(ring);
                }
            }
        }
    }
    if rounds.is_empty() {
        return Ok(None);
    }
    // First with the far fillets left alone (a boss grows on its foot's fillet), then with all of them off.
    let first = under(s, shape, edges, &own, &rounds[..along], linear, offset);
    if rounds.len() == along {
        return first.map(Some);
    }
    match first {
        Ok(done) if keeps(s, &done.0, &rounds)? => return Ok(Some(done)),
        // Several edges that aren't of the kind that moves together: said as it is, for the callers that try other ways.
        Err(e) if edges.len() > 1 && not_rims(&e) => return Err(e),
        _ => {}
    }
    under(s, shape, edges, &own, &rounds, linear, offset).map(Some)
}

/// Whether `shape` still has fillets of all these radii.
fn keeps(s: &Session, shape: &Shape, rounds: &[Ring]) -> Result<bool> {
    let mut radii = Vec::new();
    for f in 0..s.kernel.face_count(shape)? {
        radii.extend(s.kernel.blend_of(shape, f)?.map(|(r, _)| r));
    }
    let same = |a: f64, b: f64| (a - b).abs() < 1e-4 * b;
    Ok(rounds
        .iter()
        .all(|r| radii.iter().filter(|x| same(**x, r.radius)).count() >= rounds.iter().filter(|o| same(o.radius, r.radius)).count()))
}

/// [`move_under_rounds`] with these fillets taken off and put back, the ones along the edges (`own`: each edge's place
/// in `rounds`) first.
fn under(
    s: &Session,
    shape: &Shape,
    edges: &[u32],
    own: &[Option<usize>],
    rounds: &[Ring],
    linear: glam::DMat3,
    offset: DVec3,
) -> Result<Moved> {
    let k = &s.kernel;
    let no_fit = || EngineError::NotAvailable("the fillet beside this edge doesn't fit after that move".into());
    let mut picked = Vec::with_capacity(edges.len());
    for &edge in edges {
        picked.push(length_and_center(s, shape, edge)?);
    }
    let along = |r: usize| own.contains(&Some(r));

    // The sharp corner under each fillet.
    let faces: Vec<u32> = rounds.iter().map(|r| r.face).collect();
    let sharp = if faces.is_empty() { shape.clone() } else { k.remove_faces(shape, &faces).map_err(|_| no_fit())? };
    let images = k.match_faces(shape, &sharp)?;
    let sharp_faces = edge_faces(s, &sharp)?;
    let mut corners = Vec::with_capacity(rounds.len());
    for r in rounds {
        // A neighbour that grew back can be matched to a fillet, on the line where they met, or to nothing, past it.
        let grown = |f: &u32| images.get(*f as usize).is_some_and(|i| i.is_none_or(|i| faces.contains(&i) || r.beside.contains(&i)));
        let mut best: Option<(f64, (f64, DVec3))> = None;
        for (e, _) in (0u32..).zip(&sharp_faces).filter(|(_, fs)| fs.len() == 2 && fs.iter().all(grown)) {
            let at = length_and_center(s, &sharp, e)?;
            let d = apart(at, r.sides[0]) + apart(at, r.sides[1]);
            if best.is_none_or(|(least, _)| d < least) {
                best = Some((d, at));
            }
        }
        corners.push(best.ok_or_else(no_fit)?.1);
    }

    let to = |(length, center): (f64, DVec3)| (length, linear * center + offset);
    // What moves for each picked edge: the corner under its fillet, or the edge itself. Both sides of a fillet are one.
    let mut moving = Vec::with_capacity(edges.len());
    for (at, r) in picked.iter().zip(own) {
        let start = r.and_then(|r| corners.get(r)).unwrap_or(at);
        let corner = edge_like(s, &sharp, start.0, start.1)?.ok_or_else(no_fit)?;
        if !moving.contains(&corner) {
            moving.push(corner);
        }
    }
    let mut done = match moving[..] {
        [corner] if edges.len() == 1 => k.move_rim(&sharp, corner, linear, offset)?,
        _ => k.move_rims(&sharp, &moving, linear, offset)?,
    };
    for (r, corner) in corners.iter_mut().enumerate() {
        if along(r) {
            *corner = to(*corner);
        }
    }
    // The fillets along the edges go back last, so that their faces are the ones that are new: each one's sides, as
    // they were numbered just then.
    let mut sides: Vec<Vec<(u32, (f64, DVec3))>> = vec![Vec::new(); rounds.len()];
    for (i, (r, at)) in rounds.iter().zip(&corners).enumerate().rev() {
        let corner = edge_like(s, &done, at.0, at.1)?.ok_or_else(no_fit)?;
        let before = done;
        done = k.fillet_edges(&before, &[corner], r.radius).map_err(|_| no_fit())?;
        if along(i) {
            let images = k.match_faces(&before, &done)?;
            for (e, fs) in (0u32..).zip(edge_faces(s, &done)?) {
                if fs.len() == 2 && fs.iter().any(|f| images.get(*f as usize) == Some(&None)) {
                    sides[i].push((e, length_and_center(s, &done, e)?));
                }
            }
        }
    }
    // A fillet put back after this one has numbered the edges anew.
    for list in sides.iter_mut().skip(1) {
        let mut found = Vec::with_capacity(list.len());
        for (_, at) in list.iter() {
            found.extend(edge_like(s, &done, at.0, at.1)?.map(|e| (e, *at)));
        }
        *list = found;
    }

    let (mut now, mut check) = (Vec::with_capacity(edges.len()), Vec::new());
    for (at, r) in picked.iter().zip(own) {
        let Some((ring, sides)) = r.and_then(|r| rounds.get(r).zip(sides.get(r))) else {
            let (length, center) = to(*at);
            now.push(edge_like(s, &done, length, center)?.ok_or_else(no_fit)?);
            check.extend(now.last());
            continue;
        };
        // The picked edge is the side that, with the other one on the other side, moved least from where the move takes it.
        let mut sides = sides.clone();
        let old = ring.sides.map(to);
        let mine = usize::from(apart(ring.sides[1], *at) < apart(ring.sides[0], *at));
        if let [a, b] = sides[..]
            && apart(b.1, old[mine]) + apart(a.1, old[1 - mine]) < apart(a.1, old[mine]) + apart(b.1, old[1 - mine])
        {
            sides.swap(0, 1);
        } else if sides.len() != 2 {
            sides.sort_by(|a, b| apart(a.1, old[mine]).total_cmp(&apart(b.1, old[mine])));
        }
        now.push(sides.first().ok_or_else(no_fit)?.0);
        check.extend(sides.into_iter().map(|(e, _)| e));
    }
    Ok((done, now, check))
}

/// The round a picked edge runs along: of its faces that read as rounds, the narrowest. A wall between two rounds meets
/// both smoothly and reads as a (much wider) round itself; it stays. Only a round's side edges count: picking its end
/// rounds the edge across it, as before.
fn round_of(s: &Session, shape: &Shape, edge: u32, faces: &[u32]) -> Result<Option<u32>> {
    let curve = s.kernel.edge_curve(shape, edge)?;
    let mut round: Option<(f64, u32)> = None;
    for &f in faces {
        if let Some((r, _)) = s.kernel.blend_of(shape, f)?
            && is_side(&curve, r)
            && round.is_none_or(|(best, _)| r < best)
        {
            round = Some((r, f));
        }
    }
    Ok(round.map(|(_, f)| f))
}

/// The edges of `shape` nearest where `middles` were: an earlier pass leaves them where they were, or (an edge running
/// into a corner it re-rounded) a little longer or shorter.
// ponytail: nearest middle over every edge; a picked edge that an earlier pass swallowed matches a neighbour.
fn find_edges(s: &Session, shape: &Shape, middles: &[DVec3], op: &'static str) -> Result<Vec<u32>> {
    let count = s.kernel.edge_count(shape)?;
    let mut out = Vec::with_capacity(middles.len());
    for p in middles {
        let found = nearest(s, shape, 0..count, *p)?;
        out.push(found.ok_or_else(|| KernelError::Operation { op, message: format!("{op} failed: a picked edge is gone") })?);
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// The edge of `shape` among `candidates` whose middle is nearest `p`.
fn nearest(s: &Session, shape: &Shape, candidates: impl IntoIterator<Item = u32>, p: DVec3) -> Result<Option<u32>> {
    let mut best: Option<(f64, u32)> = None;
    for c in candidates {
        let d = middle(s.kernel.edge_curve(shape, c)?).distance(p);
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, c));
        }
    }
    Ok(best.map(|(_, c)| c))
}

/// For each edge of `shape`, the faces it bounds (for a shape an earlier pass made, which has no mesh yet).
pub(super) fn edge_faces(s: &Session, shape: &Shape) -> Result<Vec<Vec<u32>>> {
    let mut by_edge = vec![Vec::new(); s.kernel.edge_count(shape)? as usize];
    for f in 0..s.kernel.face_count(shape)? {
        for e in s.kernel.face_edges(shape, f)? {
            if let Some(list) = by_edge.get_mut(e as usize).filter(|l: &&mut Vec<u32>| !l.contains(&f)) {
                list.push(f);
            }
        }
    }
    Ok(by_edge)
}

/// Whether an edge of a round of radius `r` runs along it (a side) rather than across it (an end): an end is the
/// round's cross-section, a circle of its own radius.
// ponytail: an open free-form edge counts as neither (the tool runs as before); a torus round swept at its own radius
// would read its sides as ends.
fn is_side(curve: &EdgeCurve, r: f64) -> bool {
    let not_r = |x: f64| (x - r).abs() > 1e-6 * (1.0 + r);
    match curve {
        EdgeCurve::Line { .. } => true,
        EdgeCurve::Circle { radius, .. } => not_r(*radius),
        EdgeCurve::Arc { a, mid, b } => {
            // The radius of the circle through three points: |ab| |bc| |ca| / (4 area).
            let (ab, bc, ca) = (*mid - *a, *b - *mid, *a - *b);
            let twice_area = ab.cross(bc).length();
            twice_area > 1e-12 && not_r(ab.length() * bc.length() * ca.length() / (2.0 * twice_area))
        }
        // A closed one runs all the way round; an end is an open arc.
        EdgeCurve::Other { points } => points.first().zip(points.last()).is_some_and(|(a, z)| a.distance(*z) < 1e-7),
    }
}

/// A point in the middle of an edge (a full circle's centre).
fn middle(c: EdgeCurve) -> DVec3 {
    match c {
        EdgeCurve::Line { a, b } => (a + b) / 2.0,
        EdgeCurve::Arc { mid, .. } => mid,
        EdgeCurve::Circle { center, .. } => center,
        EdgeCurve::Other { points } => points.get(points.len() / 2).copied().unwrap_or(DVec3::ZERO),
    }
}
