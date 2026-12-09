//! Print objects: the bodies that print together as one thing on the plate. A colour inlay, a logo sunk into a
//! face or a label raised on it is its own body in the model but a part of the body it sits in when printed: it
//! turns, moves and is checked with that body, and goes to the slicer as a part of the same object (on its own
//! filament). Bodies join that way by themselves when they touch and differ in colour; the person can join or part
//! any of them by hand.

use glam::{DQuat, DVec3};
use std::collections::HashMap;

use shapecraft_doc::{Body, Document, ItemId};
use shapecraft_kernel::Mesh;

use super::analysis::{self, Findings, Limits};
use super::mesh::{Bvh, PMesh};
use super::orient::{self, Pose};
use super::spools;

/// One thing on the plate: its main body (the biggest; it names the object and holds the pose) and its parts, the
/// main body first.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize)]
pub struct ObjectSpec {
    pub root: ItemId,
    pub parts: Vec<ItemId>,
}

/// Closer than this, two bodies touch (mm).
pub const TOUCH: f64 = 0.05;

/// Colours this far apart (ΔE) are different filaments.
const OTHER_COLOUR: f64 = 3.0;

/// A body's colour as printed (its appearance, else the default grey).
pub fn body_colour(b: &Body) -> [f32; 3] {
    b.appearance.as_ref().map_or([0.7, 0.7, 0.72], |a| a.color)
}

/// Every colour a body prints in: its own and its painted faces'.
pub fn body_colours(b: &Body) -> Vec<[f32; 3]> {
    let mut out = vec![body_colour(b)];
    for (_, c) in &b.face_colors {
        if !out.iter().any(|o| spools::delta_e(*o, *c) < 0.5) {
            out.push(*c);
        }
    }
    out
}

fn bounds(m: &Mesh) -> Option<(DVec3, DVec3)> {
    m.bounds().map(|(lo, hi)| (DVec3::from(lo.map(f64::from)), DVec3::from(hi.map(f64::from))))
}

/// How much of box `a` lies inside box `b` grown by `pad` (0..1, by volume; a flat box by area).
fn inside_share(a: (DVec3, DVec3), b: (DVec3, DVec3), pad: f64) -> f64 {
    let (lo, hi) = (a.0.max(b.0 - DVec3::splat(pad)), a.1.min(b.1 + DVec3::splat(pad)));
    let e = (hi - lo).max(DVec3::ZERO);
    let s = (a.1 - a.0).max(DVec3::splat(1e-3));
    let e = e.max(DVec3::ZERO);
    (e.x.min(s.x) * e.y.min(s.y) * e.z.min(s.z)) / (s.x * s.y * s.z)
}

/// Pairs of bodies that touch or run into each other, from clearances worked out with a gap of at least [`TOUCH`].
pub fn touching(list: &[(ItemId, ItemId, analysis::Clearance)]) -> Vec<(ItemId, ItemId)> {
    list.iter().filter(|(_, _, c)| c.overlap || c.min < TOUCH).map(|(a, b, _)| (*a, *b)).collect()
}

/// The bodies `ids` gathered into print objects. `touching` lists the pairs that touch (see [`touching`]).
pub fn group(doc: &Document, ids: &[ItemId], touching: &[(ItemId, ItemId)]) -> Vec<ObjectSpec> {
    let bodies: Vec<&Body> = ids.iter().filter_map(|id| doc.body(*id)).collect();
    let index: HashMap<ItemId, usize> = bodies.iter().enumerate().map(|(i, b)| (b.id, i)).collect();
    let boxes: Vec<Option<(DVec3, DVec3)>> = bodies.iter().map(|b| bounds(&b.mesh)).collect();
    let size = |i: usize| boxes[i].map_or(0.0, |(lo, hi)| (hi - lo).max(DVec3::splat(0.01)).element_product());
    let mut parent: Vec<usize> = (0..bodies.len()).collect();
    fn find(p: &mut [usize], i: usize) -> usize {
        let mut r = i;
        while p[r] != r {
            r = p[r];
        }
        let mut k = i;
        while p[k] != r {
            let n = p[k];
            p[k] = r;
            k = n;
        }
        r
    }
    let apart = |id: ItemId| doc.print.apart.contains(&id);
    // Inlays and the like: the smaller of two touching bodies of different colours, sitting within the bigger.
    for (a, b) in touching {
        let (Some(&ia), Some(&ib)) = (index.get(a), index.get(b)) else { continue };
        let (small, big) = if size(ia) <= size(ib) { (ia, ib) } else { (ib, ia) };
        if apart(bodies[small].id) || doc.print.joined.iter().any(|(p, _)| *p == bodies[small].id) {
            continue;
        }
        if spools::delta_e(body_colour(bodies[small]), body_colour(bodies[big])) < OTHER_COLOUR {
            continue;
        }
        let (Some(sb), Some(bb)) = (boxes[small], boxes[big]) else { continue };
        if inside_share(sb, bb, 1.0) < 0.8 {
            continue;
        }
        let (rs, rb) = (find(&mut parent, small), find(&mut parent, big));
        if rs != rb {
            parent[rs] = rb;
        }
    }
    // Joined by hand.
    for (part, with) in &doc.print.joined {
        let (Some(&ip), Some(&iw)) = (index.get(part), index.get(with)) else { continue };
        let (rp, rw) = (find(&mut parent, ip), find(&mut parent, iw));
        if rp != rw {
            parent[rp] = rw;
        }
    }
    let mut groups: Vec<Vec<usize>> = Vec::new();
    let mut slot: HashMap<usize, usize> = HashMap::new();
    for i in 0..bodies.len() {
        let r = find(&mut parent, i);
        let k = *slot.entry(r).or_insert_with(|| {
            groups.push(Vec::new());
            groups.len() - 1
        });
        groups[k].push(i);
    }
    groups
        .into_iter()
        .map(|mut g| {
            // The biggest body leads; the rest keep the model's order.
            let lead = g.iter().copied().max_by(|a, b| size(*a).total_cmp(&size(*b)).then(b.cmp(a))).unwrap_or(g[0]);
            g.retain(|i| *i != lead);
            g.insert(0, lead);
            ObjectSpec { root: bodies[lead].id, parts: g.into_iter().map(|i| bodies[i].id).collect() }
        })
        .collect()
}

/// The object a body prints in.
pub fn object_of(objects: &[ObjectSpec], body: ItemId) -> Option<&ObjectSpec> {
    objects.iter().find(|o| o.parts.contains(&body))
}

/// The parts' meshes as one, in the model's frame, without the triangles where one part lies against another (an
/// inlay's floor on its pocket, its sides against the walls): those are inside the printed object, not its surface.
/// Face numbers stay apart per part. Returns the mesh and the parts' volume together.
pub fn merged(parts: &[&Mesh]) -> (Mesh, f64) {
    let pms: Vec<PMesh> = parts.iter().map(|m| PMesh::new(m, DQuat::IDENTITY)).collect();
    let volume = pms.iter().map(|p| p.volume().abs()).sum();
    if parts.len() == 1 {
        return ((*parts[0]).clone(), volume);
    }
    let bvhs: Vec<Bvh> = pms.iter().map(Bvh::new).collect();
    let mut out = Mesh::default();
    for (k, m) in parts.iter().enumerate() {
        let base = out.positions.len() as u32;
        out.positions.extend(m.positions.iter().copied());
        if m.normals.len() == m.positions.len() {
            out.normals.extend(m.normals.iter().copied());
        } else {
            out.normals.extend(std::iter::repeat_n([0.0, 0.0, 0.0], m.positions.len()));
        }
        let pm = &pms[k];
        for (t, tri) in m.indices.as_chunks::<3>().0.iter().enumerate() {
            if t < pm.tris.len() && against_another(&pms, &bvhs, k, t) {
                continue;
            }
            out.indices.extend(tri.map(|i| i + base));
            out.triangle_faces.push(((k as u32) << 20) | (m.triangle_faces.get(t).copied().unwrap_or(0) & 0xF_FFFF));
        }
    }
    (out, volume)
}

/// Whether triangle `t` of part `k` lies against (or inside) another part.
fn against_another(pms: &[PMesh], bvhs: &[Bvh], k: usize, t: usize) -> bool {
    let m = &pms[k];
    let (c, n) = (m.centroid(t), m.n[t]);
    if n == DVec3::ZERO {
        return false;
    }
    for (j, o) in pms.iter().enumerate() {
        if j == k || c.cmplt(o.lo - DVec3::splat(TOUCH)).any() || c.cmpgt(o.hi + DVec3::splat(TOUCH)).any() {
            continue;
        }
        // Face to face: the other part's surface facing back, right in front of this one.
        if let Some(h) = bvhs[j].ray(o, c - n * 1e-4, n, 0.0, TOUCH + 1e-4, None)
            && o.n[h.tri as usize].dot(n) < -0.5
        {
            return true;
        }
        // Sunk into the other part.
        if analysis::inside(o, &bvhs[j], c + n * 1e-3) {
            return true;
        }
    }
    false
}

/// The checks on an object in pose `q`: its parts as one (see [`merged`]).
pub fn analyze(parts: &[&Mesh], q: DQuat, lim: &Limits) -> Findings {
    let (mesh, volume) = merged(parts);
    let mut f = analysis::analyze(&PMesh::new(&mesh, q), lim);
    f.volume = volume;
    f
}

/// The best ways down for an object (see [`orient::best_poses`]), mirror images dropped, at most `keep`.
pub fn best_poses(parts: &[&Mesh], lim: &Limits, keep: usize) -> Vec<Pose> {
    let (mesh, _) = merged(parts);
    let pm = PMesh::new(&mesh, DQuat::IDENTITY);
    let mut list: Vec<Pose> = Vec::new();
    for p in orient::best_poses(&pm, lim, 16) {
        let same = |q: &Pose| {
            (q.support_area - p.support_area).abs() < 0.5 && (q.height - p.height).abs() < 0.05 && (q.contact - p.contact).abs() < 0.5
        };
        if !list.iter().any(same) && list.len() < keep {
            list.push(p);
        }
    }
    list
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn cube(lo: [f32; 3], hi: [f32; 3]) -> Mesh {
        let c = |i: usize| {
            [if i & 1 == 0 { lo[0] } else { hi[0] }, if i & 2 == 0 { lo[1] } else { hi[1] }, if i & 4 == 0 { lo[2] } else { hi[2] }]
        };
        let quads: [([usize; 4], [f32; 3]); 6] = [
            ([0, 2, 3, 1], [0.0, 0.0, -1.0]),
            ([4, 5, 7, 6], [0.0, 0.0, 1.0]),
            ([0, 1, 5, 4], [0.0, -1.0, 0.0]),
            ([2, 6, 7, 3], [0.0, 1.0, 0.0]),
            ([0, 4, 6, 2], [-1.0, 0.0, 0.0]),
            ([1, 3, 7, 5], [1.0, 0.0, 0.0]),
        ];
        let mut m = Mesh::default();
        for (f, (q, n)) in quads.iter().enumerate() {
            let b = m.positions.len() as u32;
            m.positions.extend(q.iter().map(|i| c(*i)));
            m.normals.extend([*n; 4]);
            m.indices.extend([b, b + 1, b + 2, b, b + 2, b + 3]);
            m.triangle_faces.extend([f as u32, f as u32]);
        }
        m
    }

    #[test]
    fn an_inlay_resting_in_a_pocket_needs_no_support() {
        // A slab with a coloured tile lying on it, printed tile side up: the tile's floor rests on the slab.
        let slab = cube([0.0, 0.0, 0.0], [40.0, 40.0, 4.0]);
        let tile = cube([10.0, 10.0, 4.0], [30.0, 30.0, 5.0]);
        let lim = Limits::default();
        let alone = analysis::analyze(&PMesh::new(&tile, DQuat::IDENTITY), &lim);
        assert!(alone.fits);
        let f = analyze(&[&slab, &tile], DQuat::IDENTITY, &lim);
        assert!(f.support_area < 1.0, "{}", f.support_area);
        assert!(f.islands.is_empty(), "{:?}", f.islands);
        assert!((f.volume - (6400.0 + 400.0)).abs() < 1.0, "{}", f.volume);
    }
}
