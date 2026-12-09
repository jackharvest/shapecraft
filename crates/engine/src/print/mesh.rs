//! A body's triangles as the print checks see them: turned into its print pose, vertices welded (so neighbours can
//! be found), each triangle's outward normal and area, and a bounding-volume tree for casting rays.

use glam::{DQuat, DVec3};
use std::collections::HashMap;

use shapecraft_kernel::Mesh;

/// The most triangles a check looks at; bigger meshes are thinned for the ray-cast checks only.
pub const MAX_RAYS: usize = 60_000;

pub struct PMesh {
    /// Welded vertices, posed.
    pub p: Vec<DVec3>,
    /// Triangles over `p`, in the source mesh's order (degenerate ones kept, with a zero area).
    pub tris: Vec<[u32; 3]>,
    /// The source face of each triangle.
    pub faces: Vec<u32>,
    /// Each triangle's outward unit normal (zero for degenerate ones) and area.
    pub n: Vec<DVec3>,
    pub area: Vec<f64>,
    pub lo: DVec3,
    pub hi: DVec3,
}

impl PMesh {
    /// `mesh` turned by `pose` (about the origin; the caller drops it onto the plate if it wants).
    pub fn new(mesh: &Mesh, pose: DQuat) -> Self {
        let raw: Vec<DVec3> = mesh.positions.iter().map(|p| pose * DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))).collect();
        let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
        for p in &raw {
            if p.is_finite() {
                lo = lo.min(*p);
                hi = hi.max(*p);
            }
        }
        if !lo.is_finite() {
            (lo, hi) = (DVec3::ZERO, DVec3::ZERO);
        }
        let q = ((hi - lo).max_element() * 1e-7).max(1e-9);
        let mut seen: HashMap<[i64; 3], u32> = HashMap::new();
        let mut p = Vec::new();
        let map: Vec<u32> = raw
            .iter()
            .map(|v| {
                let key = [(v.x / q).round() as i64, (v.y / q).round() as i64, (v.z / q).round() as i64];
                *seen.entry(key).or_insert_with(|| {
                    p.push(*v);
                    (p.len() - 1) as u32
                })
            })
            .collect();
        let count = mesh.indices.len() / 3;
        let (mut tris, mut faces, mut n, mut area) =
            (Vec::with_capacity(count), Vec::with_capacity(count), Vec::with_capacity(count), Vec::with_capacity(count));
        for (t, tri) in mesh.indices.as_chunks::<3>().0.iter().enumerate() {
            let w = tri.map(|i| map.get(i as usize).copied().unwrap_or(0));
            let [a, b, c] = w.map(|i| p.get(i as usize).copied().unwrap_or(DVec3::ZERO));
            let cross = (b - a).cross(c - a);
            let len = cross.length();
            let mut normal = if len > 1e-15 && len.is_finite() { cross / len } else { DVec3::ZERO };
            // Some kernels wind a reversed face's triangles the other way: the vertex normals (made for shading,
            // always outward) settle which side is out.
            let shade: DVec3 = tri
                .iter()
                .filter_map(|&i| mesh.normals.get(i as usize))
                .map(|v| pose * DVec3::new(f64::from(v[0]), f64::from(v[1]), f64::from(v[2])))
                .sum();
            if shade.is_finite() && normal.dot(shade) < 0.0 {
                normal = -normal;
            }
            tris.push(w);
            faces.push(mesh.triangle_faces.get(t).copied().unwrap_or(0));
            n.push(normal);
            area.push(if len.is_finite() { len * 0.5 } else { 0.0 });
        }
        Self { p, tris, faces, n, area, lo, hi }
    }

    pub fn corners(&self, t: usize) -> [DVec3; 3] {
        self.tris.get(t).map_or([DVec3::ZERO; 3], |w| w.map(|i| self.p.get(i as usize).copied().unwrap_or(DVec3::ZERO)))
    }

    pub fn centroid(&self, t: usize) -> DVec3 {
        let [a, b, c] = self.corners(t);
        (a + b + c) / 3.0
    }

    /// The volume inside (closed meshes), from signed tetrahedra.
    pub fn volume(&self) -> f64 {
        let o = (self.lo + self.hi) * 0.5;
        (0..self.tris.len())
            .map(|t| {
                let [a, b, c] = self.corners(t);
                let v = (a - o).dot((b - o).cross(c - o)) / 6.0;
                // A triangle wound against its outward normal counts the other way.
                let geo = (b - a).cross(c - a);
                if geo.dot(self.n[t]) < 0.0 { -v } else { v }
            })
            .sum::<f64>()
            .abs()
    }

    pub fn surface(&self) -> f64 {
        self.area.iter().sum()
    }

    /// Which triangles share each welded edge (a, b with a < b).
    pub fn edge_map(&self) -> HashMap<(u32, u32), Vec<u32>> {
        let mut m: HashMap<(u32, u32), Vec<u32>> = HashMap::with_capacity(self.tris.len() * 2);
        for (t, w) in self.tris.iter().enumerate() {
            for k in 0..3 {
                let (a, b) = (w[k], w[(k + 1) % 3]);
                if a != b {
                    m.entry((a.min(b), a.max(b))).or_default().push(t as u32);
                }
            }
        }
        m
    }

    /// Each welded vertex's neighbours.
    pub fn neighbours(&self) -> Vec<Vec<u32>> {
        let mut out = vec![Vec::new(); self.p.len()];
        for w in &self.tris {
            for k in 0..3 {
                let (a, b) = (w[k], w[(k + 1) % 3]);
                if a != b {
                    if let Some(l) = out.get_mut(a as usize)
                        && !l.contains(&b)
                    {
                        l.push(b);
                    }
                    if let Some(l) = out.get_mut(b as usize)
                        && !l.contains(&a)
                    {
                        l.push(a);
                    }
                }
            }
        }
        out
    }

    /// Every `step`-th triangle, so the ray checks stay quick on huge meshes.
    pub fn ray_step(&self) -> usize {
        self.tris.len().div_ceil(MAX_RAYS).max(1)
    }
}

/// A bounding-volume tree over a mesh's triangles.
pub struct Bvh {
    nodes: Vec<Node>,
    order: Vec<u32>,
}

struct Node {
    lo: DVec3,
    hi: DVec3,
    /// A leaf's triangles are `order[start..start + count]`; an inner node's children are `start` and `start + 1`.
    start: u32,
    count: u32,
}

pub struct Hit {
    pub t: f64,
    pub tri: u32,
}

impl Bvh {
    pub fn new(m: &PMesh) -> Self {
        let boxes: Vec<(DVec3, DVec3, DVec3)> = (0..m.tris.len())
            .map(|t| {
                let [a, b, c] = m.corners(t);
                (a.min(b).min(c), a.max(b).max(c), (a + b + c) / 3.0)
            })
            .collect();
        let mut order: Vec<u32> = (0..m.tris.len() as u32).filter(|&t| m.area[t as usize] > 0.0).collect();
        let mut nodes = Vec::with_capacity(order.len() / 2 + 1);
        nodes.push(Node { lo: DVec3::ZERO, hi: DVec3::ZERO, start: 0, count: 0 });
        let len = order.len();
        build(&mut nodes, 0, &mut order, 0, len, &boxes, 0);
        Self { nodes, order }
    }

    /// The nearest triangle the ray from `o` along unit `d` meets between `tmin` and `tmax`, skipping `skip`.
    pub fn ray(&self, m: &PMesh, o: DVec3, d: DVec3, tmin: f64, tmax: f64, skip: Option<u32>) -> Option<Hit> {
        let inv = DVec3::new(1.0 / d.x, 1.0 / d.y, 1.0 / d.z);
        let mut best: Option<Hit> = None;
        let mut limit = tmax;
        let mut stack = vec![0u32];
        while let Some(i) = stack.pop() {
            let Some(node) = self.nodes.get(i as usize) else { continue };
            if !slab(node.lo, node.hi, o, inv, tmin, limit) {
                continue;
            }
            if node.count > 0 {
                let (s, e) = (node.start as usize, (node.start + node.count) as usize);
                for &t in self.order.get(s..e).unwrap_or(&[]) {
                    if Some(t) == skip {
                        continue;
                    }
                    let [a, b, c] = m.corners(t as usize);
                    if let Some(hit) = intersect(o, d, a, b, c)
                        && hit > tmin
                        && hit < limit
                    {
                        limit = hit;
                        best = Some(Hit { t: hit, tri: t });
                    }
                }
            } else {
                stack.push(node.start);
                stack.push(node.start + 1);
            }
        }
        best
    }
}

fn build(nodes: &mut Vec<Node>, at: usize, order: &mut [u32], s: usize, e: usize, boxes: &[(DVec3, DVec3, DVec3)], depth: u32) {
    let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
    let (mut clo, mut chi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
    for &t in &order[s..e] {
        let (a, b, c) = boxes[t as usize];
        lo = lo.min(a);
        hi = hi.max(b);
        clo = clo.min(c);
        chi = chi.max(c);
    }
    if s == e {
        (lo, hi) = (DVec3::ZERO, DVec3::ZERO);
    }
    if e - s <= 4 || depth > 40 {
        nodes[at] = Node { lo, hi, start: s as u32, count: (e - s) as u32 };
        return;
    }
    let ext = chi - clo;
    let axis = if ext.x >= ext.y && ext.x >= ext.z {
        0
    } else if ext.y >= ext.z {
        1
    } else {
        2
    };
    let mid = (s + e) / 2;
    order[s..e].select_nth_unstable_by(mid - s, |a, b| boxes[*a as usize].2[axis].total_cmp(&boxes[*b as usize].2[axis]));
    let left = nodes.len();
    nodes.push(Node { lo: DVec3::ZERO, hi: DVec3::ZERO, start: 0, count: 0 });
    nodes.push(Node { lo: DVec3::ZERO, hi: DVec3::ZERO, start: 0, count: 0 });
    nodes[at] = Node { lo, hi, start: left as u32, count: 0 };
    build(nodes, left, order, s, mid, boxes, depth + 1);
    build(nodes, left + 1, order, mid, e, boxes, depth + 1);
}

fn slab(lo: DVec3, hi: DVec3, o: DVec3, inv: DVec3, tmin: f64, tmax: f64) -> bool {
    let (mut t0, mut t1) = (tmin, tmax);
    for k in 0..3 {
        let (a, b) = ((lo[k] - o[k]) * inv[k], (hi[k] - o[k]) * inv[k]);
        let (a, b) = if a.is_nan() || b.is_nan() { (f64::NEG_INFINITY, f64::INFINITY) } else { (a.min(b), a.max(b)) };
        t0 = t0.max(a);
        t1 = t1.min(b);
        if t0 > t1 + 1e-12 {
            return false;
        }
    }
    true
}

/// Möller–Trumbore: how far along the ray it meets the triangle.
fn intersect(o: DVec3, d: DVec3, a: DVec3, b: DVec3, c: DVec3) -> Option<f64> {
    let (e1, e2) = (b - a, c - a);
    let pv = d.cross(e2);
    let det = e1.dot(pv);
    if det.abs() < 1e-14 {
        return None;
    }
    let inv = 1.0 / det;
    let tv = o - a;
    let u = tv.dot(pv) * inv;
    if !(-1e-9..=1.0 + 1e-9).contains(&u) {
        return None;
    }
    let qv = tv.cross(e1);
    let v = d.dot(qv) * inv;
    if v < -1e-9 || u + v > 1.0 + 1e-9 {
        return None;
    }
    let t = e2.dot(qv) * inv;
    t.is_finite().then_some(t)
}

/// The smallest width of a set of points in the plane, and the direction it is measured along (rotating calipers
/// over the convex hull).
pub fn min_width(points: &[glam::DVec2]) -> Option<(f64, glam::DVec2)> {
    let hull = hull(points);
    if hull.len() < 3 {
        return None;
    }
    let mut best: Option<(f64, glam::DVec2)> = None;
    for i in 0..hull.len() {
        let (a, b) = (hull[i], hull[(i + 1) % hull.len()]);
        let edge = (b - a).normalize_or_zero();
        if edge == glam::DVec2::ZERO {
            continue;
        }
        let normal = glam::DVec2::new(-edge.y, edge.x);
        let w = hull.iter().map(|p| (*p - a).dot(normal).abs()).fold(0.0, f64::max);
        if best.is_none_or(|(bw, _)| w < bw) {
            best = Some((w, normal));
        }
    }
    best
}

fn hull(points: &[glam::DVec2]) -> Vec<glam::DVec2> {
    let mut pts: Vec<glam::DVec2> = points.iter().copied().filter(|p| p.is_finite()).collect();
    pts.sort_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    pts.dedup_by(|a, b| (*a - *b).length_squared() < 1e-18);
    if pts.len() < 3 {
        return pts;
    }
    let cross = |o: glam::DVec2, a: glam::DVec2, b: glam::DVec2| (a - o).perp_dot(b - o);
    let mut lower: Vec<glam::DVec2> = Vec::new();
    for p in &pts {
        while lower.len() >= 2 && cross(lower[lower.len() - 2], lower[lower.len() - 1], *p) <= 0.0 {
            lower.pop();
        }
        lower.push(*p);
    }
    let mut upper: Vec<glam::DVec2> = Vec::new();
    for p in pts.iter().rev() {
        while upper.len() >= 2 && cross(upper[upper.len() - 2], upper[upper.len() - 1], *p) <= 0.0 {
            upper.pop();
        }
        upper.push(*p);
    }
    lower.pop();
    upper.pop();
    lower.extend(upper);
    lower
}
