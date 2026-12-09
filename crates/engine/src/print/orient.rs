//! The print-orientation search: try many ways down (every big flat face, the six axes, and a spread of directions
//! in between), score each by the support it needs, how tall it stands and how much of it holds the plate, and keep
//! the best few that differ.

use glam::{DQuat, DVec3};
use serde::Serialize;

use super::analysis::Limits;
use super::mesh::PMesh;

#[derive(Clone, Debug, Serialize)]
pub struct Pose {
    /// The direction in the model that faces the plate.
    pub down: DVec3,
    /// The turn (x, y, z, w) that puts it there.
    pub quat: [f64; 4],
    /// Area that needs support (mm²), rough support volume (mm³), height (mm), area on the plate (mm²).
    pub support_area: f64,
    pub support_volume: f64,
    pub height: f64,
    pub contact: f64,
    pub fits: bool,
    pub score: f64,
}

/// The `keep` best poses, best first. `mesh` is in the model's own frame.
pub fn best_poses(mesh: &PMesh, lim: &Limits, keep: usize) -> Vec<Pose> {
    let mut downs: Vec<DVec3> = vec![DVec3::NEG_Z, DVec3::Z, DVec3::X, DVec3::NEG_X, DVec3::Y, DVec3::NEG_Y];
    // The biggest flat faces, by the outward normal of their triangles.
    let mut faces: std::collections::HashMap<u32, (DVec3, f64, bool)> = std::collections::HashMap::new();
    for t in 0..mesh.tris.len() {
        let e = faces.entry(mesh.faces[t]).or_insert((mesh.n[t], 0.0, true));
        e.1 += mesh.area[t];
        if e.0.dot(mesh.n[t]) < 0.9999 {
            e.2 = false;
        }
    }
    let mut flat: Vec<(DVec3, f64)> = faces.values().filter(|(n, _, f)| *f && *n != DVec3::ZERO).map(|(n, a, _)| (*n, *a)).collect();
    flat.sort_by(|a, b| b.1.total_cmp(&a.1));
    downs.extend(flat.iter().take(24).map(|(n, _)| *n));
    // A spread over the sphere (Fibonacci).
    let n = 96;
    let golden = std::f64::consts::PI * (3.0 - 5f64.sqrt());
    for i in 0..n {
        let z = 1.0 - 2.0 * (i as f64 + 0.5) / n as f64;
        let r = (1.0 - z * z).sqrt();
        let a = golden * i as f64;
        downs.push(DVec3::new(r * a.cos(), r * a.sin(), z));
    }
    let total = mesh.surface().max(1e-9);
    let size = (mesh.hi - mesh.lo).length().max(1e-9);
    let limit = lim.overhang.to_radians().sin();
    let step = mesh.tris.len().div_ceil(40_000).max(1);
    let mut scored: Vec<Pose> = downs
        .into_iter()
        .filter_map(|d| {
            let d = d.normalize_or_zero();
            if d == DVec3::ZERO {
                return None;
            }
            Some(score(mesh, d, limit, lim, total, size, step))
        })
        .collect();
    scored.sort_by(|a, b| a.score.total_cmp(&b.score));
    let mut out: Vec<Pose> = Vec::new();
    for p in scored {
        if out.iter().all(|q| q.down.dot(p.down) < 0.996) {
            out.push(p);
        }
        if out.len() >= keep {
            break;
        }
    }
    out
}

/// One way down, scored: lower is better.
pub fn score(mesh: &PMesh, d: DVec3, limit: f64, lim: &Limits, total: f64, size: f64, step: usize) -> Pose {
    let q = super::pose_for(d);
    let up = -d;
    let lowest = mesh.p.iter().map(|p| p.dot(up)).fold(f64::INFINITY, f64::min);
    let highest = mesh.p.iter().map(|p| p.dot(up)).fold(f64::NEG_INFINITY, f64::max);
    let (mut support, mut volume, mut contact) = (0.0, 0.0, 0.0);
    for t in (0..mesh.tris.len()).step_by(step) {
        let nz = mesh.n[t].dot(up);
        let a = mesh.area[t] * step as f64;
        let [p0, p1, p2] = mesh.corners(t);
        let hz = p0.dot(up).max(p1.dot(up)).max(p2.dot(up));
        if hz <= lowest + 0.02 {
            if nz < -0.9 {
                contact += a;
            }
            continue;
        }
        if nz < -limit {
            let h = (p0 + p1 + p2).dot(up) / 3.0 - lowest;
            support += a;
            volume += a * nz.abs() * h.max(0.0);
        }
    }
    let height = highest - lowest;
    // The box as it would stand on the plate.
    let (mut lo, mut hi) = (DVec3::splat(f64::INFINITY), DVec3::splat(f64::NEG_INFINITY));
    for p in &mesh.p {
        let v = q * *p;
        lo = lo.min(v);
        hi = hi.max(v);
    }
    let s = hi - lo;
    let [bx, by, bz] = lim.bed;
    let fits = s.z <= bz + 1e-6 && ((s.x <= bx + 1e-6 && s.y <= by + 1e-6) || (s.y <= bx + 1e-6 && s.x <= by + 1e-6));
    // Support (by volume, then area), height (print time, wobble), little on the plate (it may tip or lift).
    let mut score = volume / (total * size) * 4.0 + support / total + 0.12 * height / size - 0.25 * (contact / total).min(0.5);
    if contact / total < 0.002 {
        score += 0.3;
    }
    if !fits {
        score += 10.0;
    }
    Pose { down: d, quat: [q.x, q.y, q.z, q.w], support_area: support, support_volume: volume, height, contact, fits, score }
}

pub fn quat(p: &Pose) -> DQuat {
    DQuat::from_xyzw(p.quat[0], p.quat[1], p.quat[2], p.quat[3])
}
