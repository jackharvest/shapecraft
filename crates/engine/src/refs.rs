//! Faces and edges that history steps point at. The kernel numbers a body's faces and edges afresh after every
//! change, so a step that says "edge 11" can find a different edge once an earlier step is edited, deleted or
//! suppressed. Each step therefore also keeps what its faces and edges looked like when it ran (kind, direction,
//! where they sit in the body's bounding box, size) and where they come from ([`crate::origins`]). A replay points it at
//! the ones that the same step made and that looked most alike then, or else at one in exactly the same place. A record
//! without an origin is matched by its looks alone.
//!
//! The edges a sketch's links hold ends on are matched more strictly, by the faces beside them: a link that can't be
//! sure of its edge lets go rather than move to another one. A face whose middle holds a point is told from the others on
//! its plane, which are kept with it.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use glam::DVec3;
use serde_json::{Map, Value};
use shapecraft_doc::{Body, EdgeSides, ItemId, LogEntry, Origin, Pick, SketchPlane, TopoRef};
use shapecraft_kernel::{Aabb, EdgeCurve, Kernel, SubShape};

use crate::origins::{Origins, unlike_born, unmoved};
use crate::{Session, links};

/// What a step says when something it used is gone.
pub(crate) const GONE: &str = "a face or edge this step used isn't there any more";

/// What a sketch's step says when the edge one of its lines was made from is gone.
pub(crate) const LINE_GONE: &str = "an edge that a line of this sketch was made from isn't there any more";

/// A face, edge or area that a command used and that isn't there any more, by the number the command has for it now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Gone {
    Face(ItemId, u32),
    Edge(ItemId, u32),
    /// An area of a sketch that needed a lost line.
    Region(ItemId, u32),
}

/// The most faces and edges of one command that are followed, and the most of a body that one is looked for among.
const MAX_FOLLOWED: usize = 5000;

/// The parameters that number a `"body"`'s faces and edges, and whether it's edges.
const NUMBERED: [(&str, bool); 4] = [("face", false), ("faces", false), ("edge", true), ("edges", true)];

/// The parameters that number the parts of what the one before them names, and what such a part is when it's gone.
type Part = (&'static str, &'static str, fn(ItemId, u32) -> Gone);
const PARTS: [Part; 6] = [
    ("body", "face", Gone::Face),
    ("body", "faces", Gone::Face),
    ("body", "edge", Gone::Edge),
    ("body", "edges", Gone::Edge),
    ("sketch", "region", Gone::Region),
    ("sketch", "regions", Gone::Region),
];

/// Calls `f` with every face or edge number in `v`: `"face"`, `"faces"`, `"edge"` or `"edges"` next to a `"body"`.
fn walk(v: &mut Value, f: &mut impl FnMut(ItemId, bool, &mut Value)) {
    match v {
        Value::Object(m) => {
            if let Some(body) = m.get("body").and_then(Value::as_u64).map(ItemId) {
                for (key, edge) in NUMBERED {
                    match m.get_mut(key) {
                        Some(Value::Array(list)) => list.iter_mut().filter(|n| n.is_u64()).for_each(|n| f(body, edge, n)),
                        Some(n) if n.is_u64() => f(body, edge, n),
                        _ => {}
                    }
                }
            }
            for (_, child) in m.iter_mut() {
                walk(child, f);
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|c| walk(c, f)),
        _ => {}
    }
}

/// The faces and edges a command names, in its parameters and the selection: body, whether it's an edge, and number.
/// None when there are too many to follow.
pub(crate) fn named(params: &Value, selection: &[Pick]) -> Vec<(ItemId, bool, u32)> {
    let mut picked: Vec<(ItemId, bool, u32)> = Vec::new();
    let mut seen = HashSet::new();
    let mut add = |body: ItemId, edge: bool, n: u32| {
        if seen.insert((body, edge, n)) {
            picked.push((body, edge, n));
        }
    };
    walk(&mut params.clone(), &mut |body, edge, n| {
        if let Some(n) = n.as_u64().and_then(|n| u32::try_from(n).ok()) {
            add(body, edge, n);
        }
    });
    for p in selection {
        match *p {
            Pick::Face { body, face } => add(body, false, face),
            Pick::Edge { body, edge } => add(body, true, edge),
            _ => {}
        }
    }
    if picked.len() > MAX_FOLLOWED { Vec::new() } else { picked }
}

impl Session {
    /// What a face looks like now, to find it with [`Session::face_now`] once the model has changed.
    pub fn face_look(&self, body: ItemId, face: u32) -> Option<TopoRef> {
        look_to_keep(self, self.doc.body(body)?, false, face)
    }

    /// The number of the face that looks most like `was`, as a history step finds its faces again.
    pub fn face_now(&self, was: &TopoRef) -> Option<u32> {
        find(self, was, false).map(|r| r.index)
    }
}

/// The faces and edges a command is about to use (its parameters and the selection), as they look now.
pub(crate) fn collect(s: &Session, params: &Value, selection: &[Pick]) -> Vec<TopoRef> {
    named(params, selection).into_iter().filter_map(|(body, edge, n)| look_to_keep(s, s.doc.body(body)?, edge, n)).collect()
}

/// After an edit changed what a logged command names: what it no longer names isn't followed any more, and what is new
/// is, as it looks in `s`, the model from before its step. One it named already stays what it was, even if it can't be
/// found now and another has its number. The edges of its sketch links stay as they are.
pub(crate) fn follow_edit(s: &Session, e: &mut LogEntry) {
    let holds = e.params.get_mut("holds").map(Value::take);
    let named = named(&e.params, &e.selection);
    let names: HashSet<_> = named.iter().copied().collect();
    e.refs.retain(|r| r.sides.is_some() || names.contains(&(r.body, r.edge, r.index)));
    let known: HashSet<_> = e.refs.iter().filter(|r| r.sides.is_none()).map(|r| (r.body, r.edge, r.index)).collect();
    for (body, edge, n) in named {
        if !known.contains(&(body, edge, n))
            && let Some(new) = s.doc.body(body).and_then(|b| look_to_keep(s, b, edge, n))
        {
            e.refs.push(new);
        }
    }
    if let (Some(holds), Some(slot)) = (holds, e.params.get_mut("holds")) {
        *slot = holds;
    }
}

/// The body edges that a command's recorded sketch constraints (`holds`) name, as they look in `bodies`, with the faces
/// beside them, and the faces they name, with the others on their planes.
pub(crate) fn of_links(s: &Session, bodies: &[Body], holds: &Value) -> Vec<TopoRef> {
    let edge_ref = |(id, edge): (ItemId, u32)| {
        let b = bodies.iter().find(|b| b.id == id)?;
        let faces: Option<Vec<TopoRef>> =
            beside(b, edge)?.into_iter().filter(|f| *f != u32::MAX).map(|f| look_to_keep(s, b, false, f)).collect();
        sided(b, look_to_keep(s, b, true, edge)?, faces?)
    };
    let face_ref = |(id, face): (ItemId, u32)| {
        let b = bodies.iter().find(|b| b.id == id)?;
        let face = look(s, b, false, face)?;
        let plane = face.dir.and_then(|n| SketchPlane::from_normal(face.center.into(), n.into()));
        let peers = plane.map(|p| peers(s, b, &p, &face)).unwrap_or_default();
        Some(among(face, &peers))
    };
    let edges = named_in(holds, true).into_iter().filter_map(edge_ref);
    edges.chain(named_in(holds, false).into_iter().filter_map(face_ref)).collect()
}

/// Every body edge named in `holds`, or with `edge` false every face.
fn named_in(holds: &Value, edge: bool) -> BTreeSet<(ItemId, u32)> {
    let mut out = BTreeSet::new();
    walk(&mut holds.clone(), &mut |body, is_edge, n| {
        if let Some(n) = n.as_u64().and_then(|n| u32::try_from(n).ok()).filter(|_| is_edge == edge) {
            out.insert((body, n));
        }
    });
    out
}

/// The two faces beside an edge, lower number first (`u32::MAX` for the one a sheet's border lacks). `None` when it has
/// no face, or the same one on both sides.
pub(crate) fn beside(b: &Body, edge: u32) -> Option<[u32; 2]> {
    let k = b.mesh.edge_ids.iter().position(|e| *e == edge)?;
    b.mesh.edge_faces.get(k).copied().and_then(face_pair)
}

fn face_pair([f, g]: [u32; 2]) -> Option<[u32; 2]> {
    (f != g).then_some([f.min(g), f.max(g)])
}

/// The edges between these faces, or bordering the only one.
fn shared_by(b: &Body, faces: &[TopoRef]) -> Option<Vec<u32>> {
    let pair = match faces {
        [f] => face_pair([f.index, u32::MAX])?,
        [f, g] => face_pair([f.index, g.index])?,
        _ => return None,
    };
    Some(b.mesh.edge_faces.iter().zip(&b.mesh.edge_ids).filter(|(f, _)| face_pair(**f) == Some(pair)).map(|(_, e)| *e).collect())
}

/// `edge` with the `faces` beside it and how many edges could be taken for it.
fn sided(b: &Body, edge: TopoRef, faces: Vec<TopoRef>) -> Option<TopoRef> {
    let shared = u32::try_from(shared_by(b, &faces)?.len()).ok()?;
    let at = b.mesh.edge_ids.iter().position(|e| *e == edge.index)?;
    let line = b.mesh.edges.get(at)?;
    let own = direction(line);
    let alike = |line: &&Vec<[f32; 3]>| match (own, direction(line)) {
        (Some(d), Some(e)) => d.cross(e).length() < 1e-3,
        (None, None) => true,
        _ => false,
    };
    let alike = u32::try_from(b.mesh.edges.iter().filter(alike).count()).ok()?;
    let looped = b.mesh.edges.iter().enumerate().any(|(k, other)| k != at && same_ends(line, other));
    Some(TopoRef { sides: Some(Box::new(EdgeSides { faces, shared, alike, looped })), ..edge })
}

fn mesh_point(p: &[f32; 3]) -> DVec3 {
    DVec3::from(p.map(f64::from))
}

/// Whether two edges' polylines meet at both ends, which are apart.
fn same_ends(a: &[[f32; 3]], b: &[[f32; 3]]) -> bool {
    let ends = |l: &[[f32; 3]]| Some((mesh_point(l.first()?), mesh_point(l.last()?)));
    let near = |p: DVec3, q: DVec3| p.distance(q) < 1e-3 + 1e-6 * p.length();
    match (ends(a), ends(b)) {
        (Some((a, b)), Some((p, q))) => !near(a, b) && ((near(a, p) && near(b, q)) || (near(a, q) && near(b, p))),
        _ => false,
    }
}

/// The edges that met another one at both ends when their links were made (see [`EdgeSides::looped`]).
pub(crate) fn looped(refs: &[TopoRef]) -> BTreeSet<(ItemId, u32)> {
    refs.iter().filter(|r| r.sides.as_ref().is_some_and(|s| s.looped)).map(|r| (r.body, r.index)).collect()
}

/// The direction of an edge's polyline, `None` when it's curved.
fn direction(line: &[[f32; 3]]) -> Option<DVec3> {
    let start = mesh_point(line.first()?);
    let dir = (mesh_point(line.last()?) - start).try_normalize()?;
    let on = |p: DVec3| (p - start).reject_from_normalized(dir).length() < 1e-3 + 1e-6 * p.length();
    line.iter().map(mesh_point).all(on).then_some(dir)
}

/// The edges of `body` that the last Move Edge moved (`None` for one it lost) and that step's mark, as long as nothing
/// has changed the body since.
fn moved_edges<'a>(s: &'a Session, body: &Body) -> Option<(&'a [Option<u32>], u64)> {
    let (id, edges, mark, mesh) = s.moved_edges.as_ref()?;
    (*id == body.id && std::sync::Arc::ptr_eq(mesh, &body.mesh)).then_some((edges.as_slice(), *mark))
}

/// Whether two circles are the same size about the same axis.
fn same_ring(a: &TopoRef, b: &TopoRef) -> bool {
    let (Some(axis), Some(other)) = (a.dir.map(DVec3::from), b.dir.map(DVec3::from)) else { return false };
    let near = 1e-5 * (1.0 + a.size);
    let apart = DVec3::from(b.center) - DVec3::from(a.center);
    a.kind == "circle"
        && b.kind == "circle"
        && axis.cross(other).length() < 1e-6
        && (a.size - b.size).abs() < near
        && apart.cross(axis).length() < near
}

/// The edge that the last Move Edge left where `r` says it was picked, wherever that step has put it.
fn after_move(s: &Session, r: &TopoRef) -> Option<u32> {
    let (edges, mark) = moved_edges(s, s.doc.body(r.body)?).filter(|_| r.moved != 0)?;
    edges.get(r.moved_at as usize).copied().flatten().filter(|_| mark == r.moved)
}

/// What face or edge `index` of `body` looks like, with its origin when the body is traced.
fn look(s: &Session, body: &Body, edge: bool, index: u32) -> Option<TopoRef> {
    let look = if s.live.origins.knows(body) {
        s.live.origins.look(body, edge, index)?
    } else {
        look_in(s.kernel.as_ref(), body, edge, index, &s.kernel.bounds(&body.shape).ok()?)?
    };
    // Its place among the edges the last Move Edge moved, with that step's mark.
    let moved = moved_edges(s, body).filter(|_| edge).and_then(|(edges, mark)| {
        let at = edges.iter().position(|e| *e == Some(index))?;
        Some((mark, u32::try_from(at).ok()?))
    });
    let (moved, moved_at) = moved.unwrap_or_default();
    Some(TopoRef { moved, moved_at, ..look })
}

/// [`look`] for a record: with how many could be taken for it.
fn look_to_keep(s: &Session, body: &Body, edge: bool, index: u32) -> Option<TopoRef> {
    let look = look(s, body, edge, index)?;
    let twins = look.origin.as_deref().and_then(|o| s.live.origins.twins(look.body, edge, o));
    Some(TopoRef { twins, ..look })
}

/// [`look`] for a caller that already has the body's bounding box.
pub(crate) fn look_in(kernel: &dyn Kernel, body: &Body, edge: bool, index: u32, bb: &Aabb) -> Option<TopoRef> {
    let shape = &body.shape;
    let sub = if edge { SubShape::Edge(index) } else { SubShape::Face(index) };
    let (size, center) = kernel.measure(shape, sub).ok()?;
    let (kind, dir) = if edge {
        match kernel.edge_curve(shape, index).ok()? {
            EdgeCurve::Line { a, b } => ("line", Some((b - a).normalize_or_zero())),
            EdgeCurve::Circle { normal, .. } => ("circle", Some(normal.normalize_or_zero())),
            EdgeCurve::Arc { a, mid, b } => ("arc", Some((mid - a).cross(b - a).normalize_or_zero())),
            EdgeCurve::Other { .. } => ("curve", None),
        }
    } else {
        match kernel.face_plane(shape, index).ok().flatten() {
            Some(fp) => ("plane", Some(fp.normal.normalize_or_zero())),
            None => match kernel.axis_of(shape, SubShape::Face(index)).ok().flatten() {
                Some(ax) => ("round", Some(ax.dir.normalize_or_zero())),
                None => ("curved", None),
            },
        }
    };
    Some(TopoRef {
        body: body.id,
        edge,
        index,
        kind: kind.into(),
        center: center.to_array(),
        rel: rel_in(bb, center).to_array(),
        dir: dir.map(|d| d.to_array()),
        size,
        sides: None,
        origin: None,
        twins: None,
        moved: 0,
        moved_at: 0,
    })
}

/// Where `p` is in the box (0–1 each way).
pub(crate) fn rel_in(bb: &Aabb, p: DVec3) -> DVec3 {
    (p - bb.min) / (bb.max - bb.min).max(DVec3::splat(1e-9))
}

/// How unlike two faces or edges are: 0 for the same, about 1 for "the same kind and direction, but elsewhere",
/// 10 or more for a different kind or direction.
fn unlike(a: &TopoRef, b: &TopoRef) -> f64 {
    let mut d = 0.0;
    if a.kind != b.kind {
        d += 10.0;
    }
    match (a.dir, b.dir) {
        (Some(x), Some(y)) => {
            let dot = DVec3::from(x).dot(DVec3::from(y));
            // A flat face's normal says which side it faces; lines and axes run either way.
            let dot = if a.kind == "plane" { dot } else { dot.abs() };
            d += (1.0 - dot) * 20.0;
        }
        (None, None) => {}
        _ => d += 5.0,
    }
    d += DVec3::from(a.rel).distance(DVec3::from(b.rel));
    d += DVec3::from(a.center).distance(DVec3::from(b.center)) * 0.01;
    if a.size > 0.0 && b.size > 0.0 {
        d += (a.size / b.size).ln().abs() * 0.1;
    }
    d
}

/// Records the origin of what `r` was made for, and of the faces beside it, where it has none. `origins`: those in the
/// model that `r` was recorded in.
pub(crate) fn record_origins(r: &mut TopoRef, origins: &Origins) {
    if !r.origin.as_ref().is_some_and(|o| o.usable())
        && let Some(now) = origins.last_look(r.body, r.edge, r.index)
        && unlike(r, &now) < 1e-3
    {
        r.twins = now.origin.as_deref().and_then(|o| origins.twins(r.body, r.edge, o));
        r.origin = now.origin;
    }
    for face in r.sides.iter_mut().flat_map(|s| &mut s.faces) {
        record_origins(face, origins);
    }
}

/// `r` as it looked, without where it and the faces beside it come from.
pub(crate) fn without_origin(r: &TopoRef) -> TopoRef {
    let mut look = TopoRef { origin: None, twins: None, ..r.clone() };
    look.sides.iter_mut().flat_map(|s| &mut s.faces).for_each(|f| (f.origin, f.twins) = (None, None));
    look
}

/// A face or edge found again: its record as of now.
struct Found {
    sub: TopoRef,
    /// It isn't the recorded one, but another step's in exactly the same place. `sub` is the old record then, with the
    /// number of this one, so the recorded one is found again once it's back.
    borrowed: bool,
}

/// Which of `subs`, those that are `free`, the face or edge `r` with this origin is: one that the same step made in exactly
/// the same place, else what is left of its own birth; else another step's in exactly the same place.
fn recognize<'a>(
    origins: &'a Origins,
    r: &TopoRef,
    origin: &'a Origin,
    subs: impl Iterator<Item = (&'a TopoRef, &'a Origin)> + Clone,
    free: impl Fn(u32) -> bool,
) -> Option<Found> {
    let nearest = |a: &(&TopoRef, &Origin), b: &(&TopoRef, &Origin)| {
        let off = |now: &TopoRef| unlike(r, now) + if now.index == r.index { 0.0 } else { 1e-6 };
        off(a.0).total_cmp(&off(b.0))
    };
    let own = subs.clone().filter(|(_, from)| from.step == origin.step && unlike_born(origin, from).is_some());
    let open = own.clone().filter(|(now, _)| free(now.index));
    // (First of all the place: a pattern's copies get other places among each other when there are more of them.)
    let found = open.clone().filter(|(now, _)| unmoved(r, now)).min_by(nearest).or_else(|| {
        let birth = birth_now(origins, r, origin, own)?;
        open.filter(|(_, from)| unlike_born(birth, from).is_some_and(|d| d < 1e-6)).min_by(nearest)
    });
    if let Some((now, from)) = found {
        let twins = origins.twins(r.body, r.edge, from);
        return Some(Found { sub: TopoRef { origin: Some(Box::new(from.clone())), twins, ..now.clone() }, borrowed: false });
    }
    let (there, _) = subs.into_iter().find(|(now, _)| free(now.index) && unmoved(r, now))?;
    Some(Found { sub: TopoRef { index: there.index, ..r.clone() }, borrowed: true })
}

/// The birth of `r` in the model as it is now, also when a later step took away what was born: the one most alike, while the
/// step makes as many of its like as it did. With more or fewer their places among each other say nothing: then it's the one
/// nearest to where `r` was (`own`: those there are now), but with fewer not one so far off that it was another of them.
fn birth_now<'a>(
    origins: &'a Origins,
    r: &TopoRef,
    origin: &'a Origin,
    own: impl Iterator<Item = (&'a TopoRef, &'a Origin)>,
) -> Option<&'a Origin> {
    let births = || origins.births(r.body, r.edge, origin).map(|b| b.origin.as_ref());
    let count = births().count();
    let Some(twins) = r.twins.filter(|t| t.count as usize != count) else {
        let unlike = |o: &Origin| unlike_born(origin, o).unwrap_or(f64::INFINITY);
        return births().min_by(|a, b| unlike(a).total_cmp(&unlike(b)));
    };
    let off = |now: &TopoRef| DVec3::from(r.center).distance(DVec3::from(now.center));
    let (now, from) = own.min_by(|a, b| off(a.0).total_cmp(&off(b.0)))?;
    (count > twins.count as usize || off(now) < twins.gap / 2.0).then_some(from)
}

/// The face or edge that `r` was recorded for, in the body as it is now. `turned`: also when it looks another way than it
/// did, as it does once its body is turned.
fn find(s: &Session, r: &TopoRef, turned: bool) -> Option<TopoRef> {
    find_free(s, r, turned, |_| true)
}

/// [`find`] among those that are `free`, when its origin is known.
fn find_free(s: &Session, r: &TopoRef, turned: bool, free: impl Fn(u32) -> bool) -> Option<TopoRef> {
    let body = s.doc.body(r.body)?;
    if let Some(edge) = after_move(s, r).filter(|e| free(*e)) {
        let found = look_to_keep(s, body, true, edge)?;
        return Some(TopoRef { origin: found.origin.or_else(|| r.origin.clone()), ..found });
    }
    if let Some(origin) = r.origin.as_deref().filter(|o| o.usable())
        && let Some(subs) = s.live.origins.looks(body, r.edge)
    {
        let subs = subs.filter(|(now, _)| turned || unlike(r, now) < 10.0);
        let found = recognize(&s.live.origins, r, origin, subs, free)?.sub;
        return Some(TopoRef { moved: r.moved, moved_at: r.moved_at, ..found });
    }
    let found = find_alike(s, body, r)?;
    Some(TopoRef { origin: found.origin.or_else(|| r.origin.clone()), ..found })
}

/// Each of `refs` as it is now, but none that another one is: the one that changed least has it then, and the other is gone.
/// (The edges of sketch links stay as they are.)
fn find_each(s: &Session, refs: &[TopoRef]) -> Vec<Option<TopoRef>> {
    let mut found: Vec<Option<TopoRef>> = refs.iter().map(|r| if r.sides.is_some() { Some(r.clone()) } else { find(s, r, true) }).collect();
    let mut order: Vec<(f64, usize)> = refs
        .iter()
        .zip(&found)
        .enumerate()
        .filter(|(_, (r, _))| r.sides.is_none())
        .filter_map(|(i, (r, now))| {
            let now = now.as_ref()?;
            // (One that the last Move Edge moved is the same edge, however far it went.)
            Some((if after_move(s, r) == Some(now.index) { 0.0 } else { unlike(r, now) }, i))
        })
        .collect();
    order.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut taken: HashSet<(ItemId, bool, u32)> = HashSet::new();
    for (_, i) in order {
        let (Some(r), Some(slot)) = (refs.get(i), found.get_mut(i)) else { continue };
        if slot.as_ref().is_some_and(|now| taken.contains(&(now.body, now.edge, now.index))) {
            *slot = find_free(s, r, true, |n| !taken.contains(&(r.body, r.edge, n)));
        }
        taken.extend(slot.as_ref().map(|now| (now.body, now.edge, now.index)));
    }
    found
}

/// The face or edge of the body as it is now that looks most like `r`.
fn find_alike(s: &Session, body: &Body, r: &TopoRef) -> Option<TopoRef> {
    let shape = &body.shape;
    let count = if r.edge { s.kernel.edge_count(shape).ok()? } else { s.kernel.face_count(shape).ok()? };
    if r.index < count
        && let Some(same) = look(s, body, r.edge, r.index)
        && unlike(r, &same) < 1e-3
    {
        return Some(TopoRef { moved: r.moved, moved_at: r.moved_at, ..same });
    }
    let mut now: Vec<TopoRef> = (0..count.min(5000)).filter_map(|i| look(s, body, r.edge, i)).collect();
    // Another circle about the axis may have come to where this one was: one still its size goes first.
    if now.iter().any(|c| same_ring(r, c)) {
        now.retain(|c| same_ring(r, c));
    }
    now.into_iter()
        .map(|c| (unlike(r, &c) + if c.index == r.index { 0.0 } else { 1e-6 }, c))
        .filter(|(d, _)| *d < 10.0)
        .min_by(|a, b| a.0.total_cmp(&b.0))
        .map(|(_, c)| TopoRef { moved: r.moved, moved_at: r.moved_at, ..c })
}

/// Whether two faces look the same way: the same kind with the same normal or axis.
fn same_way(a: &TopoRef, b: &TopoRef) -> bool {
    const SAME: f64 = 1.0 - 1e-6;
    a.kind == b.kind
        && match (a.dir, b.dir) {
            (Some(x), Some(y)) => {
                let dot = DVec3::from(x).dot(DVec3::from(y));
                if a.kind == "plane" { dot > SAME } else { dot.abs() > SAME }
            }
            (None, None) => true,
            _ => false,
        }
}

/// Whether `now` may not be the face `was` recorded after all, when the edge beside it has moved.
fn doubtful(s: &Session, b: &Body, was: &TopoRef, now: &TopoRef) -> bool {
    // The kernel keeps a body's numbers when it's turned: if the face with the old number still has its kind and size,
    // that may be the one, and `now` only took its place. Which way it looks doesn't tell: a hole turned about its own
    // direction still looks the same way.
    let turned = |old: TopoRef| old.kind == was.kind && (old.size - was.size).abs() <= 1e-6 * was.size;
    if now.index != was.index && look(s, b, false, was.index).is_some_and(turned) {
        return true;
    }
    // At the same place in the body's box it's the same face, whatever else looks like it.
    if DVec3::from(now.rel).distance(DVec3::from(was.rel)) < 1e-6 {
        return false;
    }
    let about = |size: f64, of: f64| (size - of).abs() <= 0.2 * of;
    let rival = |f: TopoRef| same_way(&f, now) && (about(f.size, was.size) || about(f.size, now.size));
    let count = s.kernel.face_count(&b.shape).unwrap_or(u32::MAX);
    // (`find` doesn't look further than that either.)
    count > 5000 || (0..count).filter(|i| *i != now.index).filter_map(|i| look(s, b, false, i)).any(rival)
}

/// The edge `r` was recorded for, in the body as it is now: between the same two faces, as many of them as there were.
/// Unless it's where it was, there are also as many edges that run its way, and no doubt about its faces. `None` when
/// it isn't certain.
fn find_linked(s: &Session, r: &TopoRef) -> Option<TopoRef> {
    let sides = r.sides.as_deref()?;
    let b = s.doc.body(r.body)?;
    let faces: Vec<TopoRef> = sides.faces.iter().map(|f| find(s, f, false)).collect::<Option<_>>()?;
    let alike = |e: &TopoRef| e.kind == r.kind && unlike(r, e) < 10.0;
    let between: Vec<TopoRef> = shared_by(b, &faces)?.into_iter().filter_map(|e| look(s, b, true, e)).filter(alike).collect();
    let Found { sub: edge, borrowed } = match r.origin.as_deref().filter(|o| o.usable() && s.live.origins.knows(b)) {
        Some(origin) => {
            let subs = between.iter().filter_map(|e| Some((e, e.origin.as_deref()?)));
            recognize(&s.live.origins, r, origin, subs, |_| true)?
        }
        None => {
            let e = between.into_iter().min_by(|a, b| unlike(r, a).total_cmp(&unlike(r, b)))?;
            Found { sub: TopoRef { origin: e.origin.or_else(|| r.origin.clone()), ..e }, borrowed: false }
        }
    };
    let mut found = sided(b, edge, faces)?;
    let now = found.sides.as_deref_mut()?;
    now.looped = sides.looped;
    // A cut can leave a face that passes for one of the two: a notch's back wall for the side it was cut into.
    let unmoved = DVec3::from(r.center).distance(DVec3::from(found.center)) < 1e-5 && (r.size - found.size).abs() < 1e-5;
    let certain = || now.alike == sides.alike && !sides.faces.iter().zip(&now.faces).any(|(was, now)| doubtful(s, b, was, now));
    if now.shared != sides.shared || !(unmoved || certain()) {
        return None;
    }
    if borrowed {
        now.alike = sides.alike;
    }
    Some(found)
}

/// The faces of `b` that lie flat on `plane` and look the same way as `face`.
fn peers(s: &Session, b: &Body, plane: &SketchPlane, face: &TopoRef) -> Vec<TopoRef> {
    let flat = links::face_centers_on(b, plane).into_iter().filter(|(f, _)| *f != u32::MAX);
    // (`find` doesn't look further than that either.)
    flat.take(5000).filter_map(|(f, _)| look(s, b, false, f)).filter(|f| same_way(f, face)).collect()
}

/// `face` with the others among its `peers`, to tell it from them later.
fn among(face: TopoRef, peers: &[TopoRef]) -> TopoRef {
    // Hundreds of them would make the project big for little gain.
    let few = peers.len() <= 64 && peers.iter().any(|f| f.index == face.index);
    let others = peers.iter().filter(|f| few && f.index != face.index);
    let faces: Vec<TopoRef> = others.map(|f| TopoRef { sides: None, ..f.clone() }).collect();
    let shared = if few { peers.len() as u32 } else { 0 };
    TopoRef { sides: Some(Box::new(EdgeSides { faces, shared, alike: 0, looped: false })), ..face }
}

/// Whether the face `was` recorded may have become `now`: it has the size it had, or it's still around where the other's
/// middle was, give or take half its own extent.
fn may_be(b: &Body, was: &TopoRef, now: &TopoRef) -> bool {
    if same_size(was, now) {
        return true;
    }
    let around = b.mesh.edges.iter().zip(&b.mesh.edge_faces).filter(|(_, f)| f.contains(&now.index)).flat_map(|(line, _)| line);
    let (lo, hi) = around.map(mesh_point).fold((DVec3::INFINITY, DVec3::NEG_INFINITY), |(lo, hi), p| (lo.min(p), hi.max(p)));
    let (at, grow) = (DVec3::from(was.center), (hi - lo) / 2.0 + 1e-3);
    at.cmpge(lo - grow).all() && at.cmple(hi + grow).all()
}

fn same_size(a: &TopoRef, b: &TopoRef) -> bool {
    (a.size - b.size).abs() <= 1e-6 * a.size
}

/// The face `r` was recorded for, in the body as it is now, on the sketch's `plane`: the one in its place, else the only
/// one it may have become that isn't one of the others there were, or may be. `None` when it isn't certain.
fn find_linked_face(s: &Session, plane: &SketchPlane, r: &TopoRef) -> Option<TopoRef> {
    let sides = r.sides.as_deref()?;
    let b = s.doc.body(r.body)?;
    let now = peers(s, b, plane, r);
    let in_place = |was: &TopoRef, f: &TopoRef| same_size(was, f) && DVec3::from(was.center).distance(f.center.into()) < 1e-5;
    let in_box = |was: &TopoRef| now.iter().find(|f| same_size(was, f) && DVec3::from(was.rel).distance(f.rel.into()) < 1e-6);
    // A body moved as a whole has each of the faces at the same place in its box, perhaps where another one was.
    let whole = || in_box(r).filter(|_| sides.shared > 0 && sides.faces.iter().all(|o| in_box(o).is_some()));
    let certain = || {
        if sides.shared == 0 {
            return None;
        }
        let mut left = now.iter().filter(|f| !sides.faces.iter().any(|o| in_place(o, f)) && may_be(b, r, f));
        let only = left.next().filter(|_| left.next().is_none())?;
        let mut others = sides.faces.iter().filter(|o| !now.iter().any(|f| in_place(o, f)));
        (!others.any(|o| may_be(b, o, only))).then_some(only)
    };
    let found = whole().or_else(|| now.iter().find(|f| in_place(r, f))).or_else(certain)?;
    Some(among(found.clone(), &now))
}

/// The plane of the sketch that a logged command works in.
fn plane_of(s: &Session, e: &LogEntry) -> Option<SketchPlane> {
    let id = e.params.get("sketch").and_then(Value::as_u64).map(ItemId).or(e.active_sketch)?;
    Some(s.doc.sketch(id)?.plane)
}

/// Body edges or faces, by body and number, that a replay can't find.
type Lost = BTreeSet<(ItemId, u32)>;

/// A link's edge or face as it is now, when it's found.
type LinkNow = Option<TopoRef>;

/// [`remap`] for the edges and faces that `holds` names. One that can't be found keeps its number, so its link comes back
/// when it does, unless that's now the number of another one here: then it gets one that none has. Returns the edges, then
/// the faces, that can't be found.
fn remap_links(s: &Session, plane: Option<SketchPlane>, refs: &mut [TopoRef], holds: &mut Value) -> (Lost, Lost) {
    // By body, edge or face and number: where its ref is among `refs`, and what it is now.
    let mut found: BTreeMap<(ItemId, bool, u32), (Option<usize>, LinkNow)> = BTreeMap::new();
    for edge in [true, false] {
        for (body, n) in named_in(holds, edge) {
            let at = refs.iter().position(|r| r.sides.is_some() && (r.body, r.edge, r.index) == (body, edge, n));
            let now = at.and_then(|i| refs.get(i)).and_then(|r| if edge { find_linked(s, r) } else { find_linked_face(s, &plane?, r) });
            found.insert((body, edge, n), (at, now));
        }
    }
    // Two that now look like the same one: there's no telling which of them it is.
    let mut uses: BTreeMap<(ItemId, bool, u32), u32> = BTreeMap::new();
    for (_, now) in found.values() {
        if let Some(now) = now {
            *uses.entry((now.body, now.edge, now.index)).or_default() += 1;
        }
    }
    let mut taken: BTreeSet<(ItemId, bool, u32)> = uses.keys().copied().collect();
    let (mut lost_edges, mut lost_faces, mut moved) = (Lost::new(), Lost::new(), BTreeMap::new());
    for ((body, edge, n), (at, now)) in found {
        let slot = at.and_then(|i| refs.get_mut(i));
        let to = match now.filter(|r| uses.get(&(body, edge, r.index)) == Some(&1)) {
            Some(now) => {
                let to = now.index;
                if let Some(slot) = slot {
                    *slot = now;
                }
                to
            }
            None => {
                let free = std::iter::once(n).chain((0..u32::MAX).rev()).find(|k| !taken.contains(&(body, edge, *k))).unwrap_or(n);
                taken.insert((body, edge, free));
                if edge { &mut lost_edges } else { &mut lost_faces }.insert((body, free));
                if let Some(slot) = slot {
                    slot.index = free;
                    // What turns up elsewhere later is another face.
                    if let Some(sides) = slot.sides.as_deref_mut().filter(|_| !edge) {
                        *sides = EdgeSides { faces: Vec::new(), shared: 0, alike: 0, looped: false };
                    }
                }
                free
            }
        };
        moved.insert((body, edge, n), to);
    }
    walk(holds, &mut |body, edge, n| {
        if let Some(to) = n.as_u64().and_then(|i| u32::try_from(i).ok()).and_then(|i| moved.get(&(body, edge, i))) {
            *n = Value::from(*to);
        }
    });
    (lost_edges, lost_faces)
}

/// Points a logged command's sketch links at the edges and faces they were made for, in the model as it is now (a replay,
/// just before the command runs again), and remembers them as they look now. Returns the edges that can't be found for
/// certain, then the faces that can't be found.
pub(crate) fn remap(s: &Session, e: &mut LogEntry) -> (Lost, Lost) {
    let plane = plane_of(s, e);
    e.params.get_mut("holds").map(|holds| remap_links(s, plane, &mut e.refs, holds)).unwrap_or_default()
}

/// The faces and edges a command took from the selection, by their places in it: a list for each thing it needs at least
/// one for. `None` when it takes none, or when its parameters already say what it works on. (Which face a feature goes up
/// to doesn't.)
fn used_picks(e: &LogEntry) -> Option<Vec<Vec<usize>>> {
    let has = |keys: &[&str]| keys.iter().any(|k| e.params.get(k).is_some_and(|v| !v.is_null()));
    let any = |is: fn(&Pick) -> bool| e.selection.iter().any(is);
    // The first `n` picks that `is` lets through.
    let take = |is: fn(&Pick) -> bool, n: usize| -> Vec<usize> {
        e.selection.iter().enumerate().filter(|(_, p)| is(p)).map(|(i, _)| i).take(n).collect()
    };
    // Those on the first body picked: all that a command for one body takes.
    let on_first = |is: fn(&Pick) -> bool| -> Vec<usize> {
        let body = |p: &Pick| match *p {
            Pick::Face { body, .. } | Pick::Edge { body, .. } | Pick::Body { body } => Some(body),
            _ => None,
        };
        let first = e.selection.iter().find(|p| is(p) || matches!(p, Pick::Body { .. })).and_then(body);
        e.selection.iter().enumerate().filter(|(_, p)| is(p) && body(p) == first).map(|(i, _)| i).collect()
    };
    let face = |p: &Pick| matches!(p, Pick::Face { .. });
    let edge = |p: &Pick| matches!(p, Pick::Edge { .. });
    let face_or_edge = |p: &Pick| matches!(p, Pick::Face { .. } | Pick::Edge { .. });
    let profile = |p: &Pick| matches!(p, Pick::Face { .. } | Pick::Region { .. });
    let plane = |p: &Pick| matches!(p, Pick::Face { .. } | Pick::Plane { .. } | Pick::Region { .. } | Pick::Sketch { .. });
    const ALL: usize = usize::MAX;
    Some(vec![match e.command.as_str() {
        // (All the areas picked in a sketch go up together.)
        "extrude" if !has(&["sketch", "body"]) => match e.selection.iter().find(|p| profile(p)) {
            Some(Pick::Region { sketch, .. }) => {
                let of = |p: &Pick| matches!(p, Pick::Region { sketch: k, .. } if k == sketch);
                e.selection.iter().enumerate().filter(|(_, p)| of(p)).map(|(i, _)| i).collect()
            }
            _ => take(profile, 1),
        },
        "revolve" if !has(&["sketch", "body"]) => take(profile, 1),
        "sweep" => {
            let along = if has(&["path"]) { Vec::new() } else { take(edge, ALL) };
            let shape = if has(&["profile"]) { Vec::new() } else { take(profile, 1) };
            return Some(vec![along, shape]);
        }
        "loft" if !has(&["profiles"]) => take(profile, ALL),
        "fill" if !has(&["body", "profiles", "guides"]) => {
            if e.selection.iter().all(edge) {
                on_first(edge)
            } else {
                take(face, ALL)
            }
        }
        "fillet" | "chamfer" if !has(&["body"]) => on_first(edge),
        "shell" | "replace_face" | "thread" if !has(&["body"]) => on_first(face),
        "offset_face" | "move_faces" | "set_face_color" if !has(&["body"]) => take(face, ALL),
        "wrap_emboss" => {
            let areas = if has(&["sketch"]) { Vec::new() } else { take(|p| matches!(p, Pick::Region { .. }), ALL) };
            let onto = if has(&["body"]) { Vec::new() } else { take(face, 1) };
            return Some(vec![areas, onto]);
        }
        "axis_cylinder" if !has(&["body"]) => take(face, 1),
        "pattern" | "pattern_circular" if !has(&["items", "body"]) && any(face) => take(face, ALL),
        "delete" if !has(&["items"]) => take(face, ALL),
        "move_edge" if !has(&["edge", "edges"]) => take(edge, ALL),
        "scale" if !has(&["face", "edge", "items"]) && e.selection.len() == 1 => take(face_or_edge, 1),
        "project_edge" if !has(&["items"]) => take(face_or_edge, ALL),
        "project" if !has(&["edges", "faces", "curves"]) => take(face_or_edge, ALL),
        "axis_perp_face" if !has(&["plane", "sketch", "body"]) && !any(|p| matches!(p, Pick::Plane { .. } | Pick::Region { .. })) => {
            take(face, 1)
        }
        "axis_along_edge" | "plane_through_edge" | "plane_on_curve"
            if !has(&["sketch", "body"]) && !any(|p| matches!(p, Pick::SketchEntity { .. })) =>
        {
            take(edge, 1)
        }
        "plane_perp_edge" if !has(&["body"]) => take(edge, 1),
        "offset_plane" | "plane_parallel_face" if !has(&["from"]) => take(plane, 1),
        "midplane" | "axis_2planes" if !has(&["a"]) => return Some(take(plane, 2).into_iter().map(|i| vec![i]).collect()),
        "print_teardrop" if !has(&["face"]) && e.params.get("all").and_then(Value::as_bool) != Some(true) => take(face, 1),
        _ => return None,
    }])
}

/// `e`, already pointed at its faces and edges as they are now, without the `gone` ones in its parameters. `None` when nothing
/// it works on is left, in them or of what the command took from the selection, or when it needs the very one that's gone.
/// (Its selection stays: [`remap_picks`] returns the one to run it with.)
pub(crate) fn without(e: &LogEntry, gone: &BTreeSet<Gone>) -> Option<LogEntry> {
    let lost = |i: &usize| match e.selection.get(*i) {
        Some(&Pick::Face { body, face }) => gone.contains(&Gone::Face(body, face)),
        Some(&Pick::Edge { body, edge }) => gone.contains(&Gone::Edge(body, edge)),
        Some(&Pick::Region { sketch, region }) => gone.contains(&Gone::Region(sketch, region)),
        _ => false,
    };
    // (These have the last lines they made of what is gone. Only what they're made on is needed.)
    if crate::cmd::makes_body_lines(e) {
        let mut on = e.params.get("to").cloned().unwrap_or_default();
        return take_out(&mut on, gone).map(|_| e.clone());
    }
    if used_picks(e).iter().flatten().any(|list| !list.is_empty() && list.iter().all(lost)) {
        return None;
    }
    let mut left = e.clone();
    take_out(&mut left.params, gone)?.then_some(left)
}

/// The lists that say together what a step works on: it does the rest while one of them has something left.
const WORKS_ON: [&str; 6] = ["faces", "edges", "items", "more", "curves", "regions"];

/// Takes what is `gone` out of the lists in `v`, and whether that leaves it something. `None` when one is gone that isn't in
/// a list, or all of a list that is needed by itself.
fn take_out(v: &mut Value, gone: &BTreeSet<Gone>) -> Option<bool> {
    let is_gone = |of: ItemId, part: fn(ItemId, u32) -> Gone, n: &Value| {
        n.as_u64().and_then(|n| u32::try_from(n).ok()).is_some_and(|n| gone.contains(&part(of, n)))
    };
    let id = |v: Option<&Value>| v.and_then(Value::as_u64).map(ItemId);
    // Whether it names one that's gone, not in a list.
    let own = |v: &Value| {
        let at = |(of, key, part): Part| Some(is_gone(id(v.get(of))?, part, v.get(key)?));
        PARTS.into_iter().any(|k| at(k) == Some(true))
    };
    match v {
        Value::Object(_) if own(v) => None,
        Value::Object(_) => {
            let Value::Object(m) = v else { return Some(true) };
            let works =
                |m: &Map<String, Value>| WORKS_ON.iter().any(|k| m.get(*k).and_then(Value::as_array).is_some_and(|l| !l.is_empty()));
            let had = works(m);
            for (of, key, part) in PARTS {
                if let (Some(of), Some(Value::Array(list))) = (id(m.get(of)), m.get_mut(key)) {
                    list.retain(|n| !is_gone(of, part, n));
                }
            }
            for (key, child) in m.iter_mut() {
                if !take_out(child, gone)? && !(child.is_array() && WORKS_ON.contains(&key.as_str())) {
                    return None;
                }
            }
            Some(!had || works(m))
        }
        Value::Array(list) => {
            let had = !list.is_empty();
            list.retain(|child| !own(child));
            let left = list.iter_mut().map(|child| take_out(child, gone)).collect::<Option<Vec<_>>>()?;
            let mut left = left.into_iter();
            list.retain(|_| left.next() != Some(false));
            Some(!(had && list.is_empty()))
        }
        _ => Some(true),
    }
}

/// The places of the `gone` edges in the list of a Move Edge step, first to last. None for another command.
pub(crate) fn places_gone(e: &LogEntry, gone: &BTreeSet<Gone>) -> Vec<usize> {
    if e.command != "move_edge" || gone.is_empty() {
        return Vec::new();
    }
    let edges: Vec<Gone> = match (e.params.get("body").and_then(Value::as_u64), e.params.get("edges").and_then(Value::as_array)) {
        (Some(body), Some(list)) => {
            let number = |n: &Value| n.as_u64().and_then(|n| u32::try_from(n).ok());
            list.iter().filter_map(number).map(|n| Gone::Edge(ItemId(body), n)).collect()
        }
        _ => e
            .selection
            .iter()
            .filter_map(|p| if let Pick::Edge { body, edge } = *p { Some(Gone::Edge(body, edge)) } else { None })
            .collect(),
    };
    edges.iter().enumerate().filter(|(_, edge)| gone.contains(edge)).map(|(at, _)| at).collect()
}

/// Whether the body has a face or edge with this number now, or may have one: the kernel can't always tell.
pub(crate) fn has(s: &Session, body: ItemId, edge: bool, n: u32) -> bool {
    let Some(b) = s.doc.body(body) else { return false };
    let count = if edge { s.kernel.edge_count(&b.shape) } else { s.kernel.face_count(&b.shape) };
    !count.is_ok_and(|count| n >= count)
}

/// The areas a command about to be replayed uses that its sketch doesn't have, for want of a lost line.
pub(crate) fn lost_areas(s: &Session, e: &mut LogEntry) -> BTreeSet<Gone> {
    if s.doc.sketches.iter().all(|k| k.lost.is_empty()) {
        return BTreeSet::new();
    }
    // (Without a number it's the first area.)
    let numbered = |v: &mut Value| {
        let given = |m: &Map<String, Value>, k: &str| m.get(k).is_some_and(|v| !v.is_null());
        if let Some(m) =
            v.as_object_mut().filter(|m| given(m, "sketch") && !["region", "regions", "entity", "entities"].iter().any(|k| given(m, k)))
        {
            m.insert("region".into(), 0.into());
        }
    };
    if matches!(e.command.as_str(), "extrude" | "revolve" | "wrap_emboss") {
        numbered(&mut e.params);
    }
    for key in ["profile", "profiles"] {
        match e.params.get_mut(key) {
            Some(Value::Array(list)) => list.iter_mut().for_each(numbered),
            Some(v) => numbered(v),
            None => {}
        }
    }
    let mut named = Vec::new();
    areas_in(&e.params, &mut named);
    if matches!(e.command.as_str(), "extrude" | "revolve" | "sweep" | "loft" | "wrap_emboss") {
        named.extend(used_picks(e).into_iter().flatten().flatten().filter_map(|i| match e.selection.get(i) {
            Some(&Pick::Region { sketch, region }) => Some((sketch, region)),
            _ => None,
        }));
    }
    let lost = |(sketch, region): &(ItemId, u32)| s.doc.sketch(*sketch).is_some_and(|k| !k.lost.is_empty() && k.region(*region).is_none());
    named.into_iter().filter(lost).map(|(sketch, region)| Gone::Region(sketch, region)).collect()
}

/// Every area that `v` names: `"region"` or `"regions"` next to a `"sketch"`.
fn areas_in(v: &Value, out: &mut Vec<(ItemId, u32)>) {
    match v {
        Value::Object(m) => {
            if let Some(sketch) = m.get("sketch").and_then(Value::as_u64).map(ItemId) {
                let one = m.get("region").into_iter();
                let all = one.chain(m.get("regions").and_then(Value::as_array).into_iter().flatten());
                out.extend(all.filter_map(|n| Some((sketch, u32::try_from(n.as_u64()?).ok()?))));
            }
            m.values().for_each(|v| areas_in(v, out));
        }
        Value::Array(list) => list.iter().for_each(|v| areas_in(v, out)),
        _ => {}
    }
}

/// [`remap`] for everything but the sketch links. Returns the faces and edges the command used that aren't there any
/// more: each gets a number that none has here, so it can't be taken for another one. And the selection to run it with,
/// without the picks that are gone. When that takes out one it used, the others it used come before any it didn't: a command
/// for one body goes by the first pick.
pub(crate) fn remap_picks(s: &Session, e: &mut LogEntry) -> (BTreeSet<Gone>, Vec<Pick>) {
    let mut gone = BTreeSet::new();
    if e.refs.iter().all(|r| r.sides.is_some()) {
        return (gone, e.selection.clone());
    }
    let found = find_each(s, &e.refs);
    let mut taken: BTreeSet<(ItemId, bool, u32)> = found.iter().flatten().map(|r| (r.body, r.edge, r.index)).collect();
    // Numbers for those that are gone: from the last one down, none twice.
    let mut unused = (0..u32::MAX).rev();
    // From each number to the one it has now, and whether it's gone.
    let mut moved: HashMap<(ItemId, bool, u32), (u32, bool)> = HashMap::new();
    for (r, found) in e.refs.iter_mut().zip(found) {
        let was = (r.body, r.edge, r.index);
        let lost = found.is_none();
        match found {
            Some(found) => *r = found,
            None => {
                // (Its own, when no face or edge has that here.)
                let own = Some(r.index).filter(|n| !has(s, r.body, r.edge, *n));
                let free = own.into_iter().chain(&mut unused).find(|k| taken.insert((r.body, r.edge, *k)));
                r.index = free.unwrap_or(r.index);
            }
        }
        if r.sides.is_none() && (lost || r.index != was.2) {
            moved.insert(was, (r.index, lost));
        }
    }
    if moved.is_empty() {
        return (gone, e.selection.clone());
    }
    let now = |body: ItemId, edge: bool, n: u32| {
        let (to, lost) = moved.get(&(body, edge, n)).copied().unwrap_or((n, false));
        (to, lost.then_some(if edge { Gone::Edge(body, to) } else { Gone::Face(body, to) }))
    };
    // (With the links out of the way: what the command's other picks find is no match for them.)
    let holds = e.params.get_mut("holds").map(Value::take);
    // (What a constraint is between lets go of a gone edge, as its links do.)
    let constraint = holds.is_some() || e.params.get("elements").is_some();
    walk(&mut e.params, &mut |body, edge, n| {
        if let Some(i) = n.as_u64().and_then(|i| u32::try_from(i).ok()) {
            let (to, lost) = now(body, edge, i);
            gone.extend(lost.filter(|_| !constraint));
            *n = Value::from(to);
        }
    });
    if let (Some(slot), Some(holds)) = (e.params.get_mut("holds"), holds) {
        *slot = holds;
    }
    let used: Option<HashSet<usize>> = used_picks(e).map(|lists| lists.into_iter().flatten().collect());
    let mut selection = Vec::with_capacity(e.selection.len());
    let mut thinned = false;
    for (i, p) in e.selection.iter_mut().enumerate() {
        let lost = match p {
            Pick::Face { body, face } => {
                let (to, lost) = now(*body, false, *face);
                *face = to;
                lost
            }
            Pick::Edge { body, edge } => {
                let (to, lost) = now(*body, true, *edge);
                *edge = to;
                lost
            }
            _ => None,
        };
        match (lost, &used) {
            (Some(lost), Some(used)) if used.contains(&i) => {
                gone.insert(lost);
                thinned = true;
            }
            (Some(_), Some(_)) => {}
            // A lost one can still say which body the command is for (Move).
            (_, used) => selection.push((*p, p.body().is_some() && used.as_ref().is_some_and(|used| !used.contains(&i)))),
        }
    }
    if thinned {
        selection.sort_by_key(|(_, unused)| *unused);
    }
    (gone, selection.into_iter().map(|(p, _)| p).collect())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;

    #[test]
    fn an_edge_the_last_move_lost_is_not_taken_for_the_next_one() {
        let mut s = Session::new(crate::tests::kernel(), "Test");
        s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 100, "height": 50})).unwrap();
        let body = &s.doc.bodies[0];
        let circles: Vec<u32> = (0..s.kernel.edge_count(&body.shape).unwrap())
            .filter(|e| matches!(s.kernel.edge_curve(&body.shape, *e).unwrap(), EdgeCurve::Circle { .. }))
            .collect();
        assert_eq!(circles.len(), 2, "a cylinder has two circles");
        let (lost, kept) = (circles[0], circles[1]);
        let plain = look(&s, body, true, lost).unwrap();
        // A step that moved both, the first of which it couldn't find afterwards.
        s.moved_edges = Some((body.id, vec![None, Some(kept)], 7, body.mesh.clone()));
        let body = &s.doc.bodies[0];
        let second = look(&s, body, true, kept).unwrap();
        assert_eq!((second.moved, second.moved_at), (7, 1));
        assert_eq!(find(&s, &second, false).unwrap().index, kept);
        let first = TopoRef { moved: 7, moved_at: 0, ..plain };
        assert_eq!(find(&s, &first, false).unwrap().index, lost, "found by its looks, not as the step's other edge");
    }
}
