//! What a body will do on the printer, in its print pose: where it overhangs, bridges and starts in mid-air, where
//! walls are too thin or gaps too narrow, how much support it needs, whether it fits the plate, and the filament.

use glam::{DVec2, DVec3};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

use super::mesh::{Bvh, PMesh};

/// The limits the checks hold a body to. Lengths in mm, angles in degrees.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Limits {
    /// Steepest overhang (from vertical) that prints without support.
    pub overhang: f64,
    /// Longest bridge the printer spans cleanly.
    pub bridge: f64,
    /// Thinnest wall: two lines of the nozzle.
    pub wall: f64,
    /// Narrowest gap that stays open (within a body, and between parts meant to move or fit).
    pub gap: f64,
    pub layer: f64,
    pub nozzle: f64,
    /// The printer's build volume.
    pub bed: [f64; 3],
}

impl Default for Limits {
    fn default() -> Self {
        Self { overhang: 45.0, bridge: 15.0, wall: 0.8, gap: 0.2, layer: 0.2, nozzle: 0.4, bed: [340.0, 320.0, 340.0] }
    }
}

impl Limits {
    /// Every number clamped into a sane range (they come from settings and typed fields).
    pub fn sanitized(mut self) -> Self {
        let c = |v: f64, lo: f64, hi: f64, d: f64| if v.is_finite() { v.clamp(lo, hi) } else { d };
        let d = Limits::default();
        self.overhang = c(self.overhang, 0.0, 89.0, d.overhang);
        self.bridge = c(self.bridge, 0.0, 1000.0, d.bridge);
        self.wall = c(self.wall, 0.0, 50.0, d.wall);
        self.gap = c(self.gap, 0.0, 10.0, d.gap);
        self.layer = c(self.layer, 0.01, 2.0, d.layer);
        self.nozzle = c(self.nozzle, 0.05, 3.0, d.nozzle);
        for (k, v) in self.bed.iter_mut().enumerate() {
            *v = c(*v, 1.0, 100_000.0, d.bed[k]);
        }
        self
    }
}

/// A flat downward face away from the plate: a bridge when it's held up on two opposite sides, a ledge when only on
/// one, floating when on none.
#[derive(Clone, Debug, Serialize)]
pub struct Span {
    pub tris: Vec<u32>,
    pub face: u32,
    /// How far it has to reach: the bridge's span, or how far a ledge sticks out.
    pub length: f64,
    pub kind: SpanKind,
    pub center: DVec3,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpanKind {
    Bridge,
    Ledge,
    Floating,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Findings {
    /// The posed body's box (before it's dropped onto the plate).
    pub lo: DVec3,
    pub hi: DVec3,
    /// Triangles that need support (overhangs past the limit, long bridges, ledges, floating faces).
    pub support: Vec<u32>,
    pub support_area: f64,
    /// A rough volume of support material under them (mm³).
    pub support_volume: f64,
    /// Overhanging but still printable (within 10° of the limit).
    pub steep: Vec<u32>,
    pub spans: Vec<Span>,
    /// Points where printing starts in mid-air (lowest points that aren't on the plate).
    pub islands: Vec<DVec3>,
    /// Thin walls: (triangle, thickness).
    pub thin: Vec<(u32, f64)>,
    /// Gaps inside the body narrower than the limit: (triangle, width).
    pub narrow: Vec<(u32, f64)>,
    /// Triangles on the plate, and their area.
    pub contact: Vec<u32>,
    pub contact_area: f64,
    pub volume: f64,
    pub area: f64,
    /// Whether it fits the printer (turned 90° on the plate if that's what it takes), and whether it needs that turn.
    pub fits: bool,
    pub turn_to_fit: bool,
}

impl Findings {
    pub fn height(&self) -> f64 {
        (self.hi.z - self.lo.z).max(0.0)
    }

    pub fn long_bridges(&self, lim: &Limits) -> usize {
        self.spans.iter().filter(|s| s.kind == SpanKind::Bridge && s.length > lim.bridge).count()
    }
}

/// How close a triangle must be to the lowest point to count as on the plate (mm).
const ON_PLATE: f64 = 0.02;

/// A ledge shorter than this prints without support (the next line leans on the one below).
fn short_ledge(lim: &Limits) -> f64 {
    (lim.nozzle * 2.5).max(1.0)
}

/// Every check on one posed body.
pub fn analyze(m: &PMesh, lim: &Limits) -> Findings {
    let mut f = Findings { lo: m.lo, hi: m.hi, volume: m.volume(), area: m.surface(), ..Default::default() };
    let z0 = m.lo.z;
    let lowest = |t: usize| m.corners(t).iter().map(|p| p.z).fold(f64::INFINITY, f64::min);
    let highest = |t: usize| m.corners(t).iter().map(|p| p.z).fold(f64::NEG_INFINITY, f64::max);
    let on_plate = |t: usize| highest(t) <= z0 + ON_PLATE;
    let limit_z = -(lim.overhang.to_radians().sin());
    let steep_z = -((lim.overhang - 10.0).max(0.0).to_radians().sin());
    let edges = m.edge_map();

    // Flat faces facing down: bridges, ledges or floating.
    let mut flat: HashMap<u32, Vec<u32>> = HashMap::new();
    for t in 0..m.tris.len() {
        if m.n[t].z < -0.996 && !on_plate(t) && m.area[t] > 0.0 {
            flat.entry(m.faces[t]).or_default().push(t as u32);
        }
    }
    let (mut in_span, mut fine_span): (HashSet<u32>, HashSet<u32>) = (HashSet::new(), HashSet::new());
    let mut spans: Vec<Span> = Vec::new();
    for (face, tris) in flat {
        let z = tris.iter().map(|&t| m.centroid(t as usize).z).sum::<f64>() / tris.len() as f64;
        let set: HashSet<u32> = tris.iter().copied().collect();
        let mut pts: Vec<DVec2> = Vec::new();
        let mut anchors: Vec<DVec2> = Vec::new();
        for &t in &tris {
            let w = m.tris[t as usize];
            for k in 0..3 {
                let (a, b) = (w[k], w[(k + 1) % 3]);
                let (pa, pb) = (m.p[a as usize], m.p[b as usize]);
                pts.push(pa.truncate());
                let others = edges.get(&(a.min(b), a.max(b))).map_or(&[][..], |v| v.as_slice());
                if others.iter().any(|o| set.contains(o) && *o != t) {
                    continue;
                }
                // A boundary edge: held up where the face beyond it goes down from here.
                let held = others.iter().filter(|o| **o != t).any(|&o| lowest(o as usize) < z - 0.05);
                if held {
                    anchors.push(((pa + pb) * 0.5).truncate());
                }
            }
        }
        let Some((width, _)) = super::mesh::min_width(&pts) else { continue };
        // Across every way through it: held at both ends is a bridge (the shortest such span counts), at one end a
        // ledge (as far as it sticks out), at neither it floats.
        let (mut bridge, mut ledge) = (f64::INFINITY, f64::INFINITY);
        for k in 0..36 {
            let a = k as f64 * std::f64::consts::PI / 36.0;
            let dir = DVec2::new(a.cos(), a.sin());
            let (lo, hi) = pts.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), p| (l.min(p.dot(dir)), h.max(p.dot(dir))));
            let span = hi - lo;
            let near = (span * 0.1).max(0.3);
            let ends = (anchors.iter().any(|q| q.dot(dir) <= lo + near), anchors.iter().any(|q| q.dot(dir) >= hi - near));
            match ends {
                (true, true) => bridge = bridge.min(span),
                (true, false) | (false, true) => ledge = ledge.min(span),
                _ => {}
            }
        }
        let center2 = pts.iter().copied().sum::<DVec2>() / pts.len().max(1) as f64;
        let (kind, length) = if bridge.is_finite() {
            (SpanKind::Bridge, bridge)
        } else if ledge.is_finite() {
            (SpanKind::Ledge, ledge)
        } else {
            (SpanKind::Floating, width)
        };
        let needs = match kind {
            SpanKind::Bridge => length > lim.bridge,
            SpanKind::Ledge => length > short_ledge(lim),
            SpanKind::Floating => true,
        };
        if needs {
            in_span.extend(tris.iter().copied());
        } else {
            fine_span.extend(tris.iter().copied());
        }
        spans.push(Span { tris, face, length, kind, center: DVec3::new(center2.x, center2.y, z) });
    }
    spans.sort_by(|a, b| b.length.total_cmp(&a.length));
    f.spans = spans;

    // Overhangs: steeper than the limit and not on the plate; a short bridge is the exception.
    let bvh = Bvh::new(m);
    for t in 0..m.tris.len() {
        let n = m.n[t];
        if m.area[t] <= 0.0 {
            continue;
        }
        if on_plate(t) {
            if n.z < -0.9 {
                f.contact.push(t as u32);
                f.contact_area += m.area[t];
            }
            continue;
        }
        let tt = t as u32;
        let fine_bridge = fine_span.contains(&tt);
        if (n.z < limit_z && !fine_bridge) || in_span.contains(&tt) {
            f.support.push(tt);
            f.support_area += m.area[t];
            // The support stands on whatever is below, else on the plate.
            let c = m.centroid(t);
            let h = bvh.ray(m, c - DVec3::Z * 1e-4, DVec3::NEG_Z, 0.0, c.z - z0 + 1.0, Some(tt)).map_or(c.z - z0, |h| h.t);
            f.support_volume += m.area[t] * n.z.abs() * h.max(0.0);
        } else if n.z < steep_z && !fine_bridge {
            f.steep.push(tt);
        }
    }

    // Islands: lowest points (all neighbours level or higher) away from the plate, with only underside around them
    // (a tip or a dome hanging down). The floor of a slot stands on what's under it, and the corner of a ledge
    // grows out of the wall beside it; a flat face hanging free is a floating span (below).
    let nb = m.neighbours();
    let mut not_down = vec![false; m.p.len()];
    let mut faces_down = vec![false; m.p.len()];
    for (t, tri) in m.tris.iter().enumerate() {
        for v in tri {
            not_down[*v as usize] |= m.n[t].z > -0.05;
            faces_down[*v as usize] |= m.n[t].z < -0.05;
        }
    }
    let mut islands: Vec<DVec3> = Vec::new();
    for (v, list) in nb.iter().enumerate() {
        let p = m.p[v];
        if p.z <= z0 + lim.layer * 0.5 || list.is_empty() || not_down[v] || !faces_down[v] {
            continue;
        }
        let min = list.iter().all(|&o| m.p[o as usize].z >= p.z - 1e-6);
        let rises = list.iter().any(|&o| m.p[o as usize].z > p.z + 1e-4);
        if min && rises && !islands.iter().any(|q| (*q - p).length() < 1.0) {
            islands.push(p);
        }
    }
    // Floating flat faces start in mid-air too.
    for s in f.spans.iter().filter(|s| s.kind == SpanKind::Floating) {
        if !islands.iter().any(|q| (*q - s.center).length() < 1.0) {
            islands.push(s.center);
        }
    }
    islands.truncate(500);
    f.islands = islands;

    // Thin walls and narrow gaps: a ray straight in (or out) that meets a wall facing back.
    let step = m.ray_step();
    for t in (0..m.tris.len()).step_by(step) {
        let n = m.n[t];
        if m.area[t] <= 0.0 || n == DVec3::ZERO {
            continue;
        }
        let c = m.centroid(t);
        let tt = t as u32;
        if lim.wall > 0.0
            && let Some(h) = bvh.ray(m, c, -n, 1e-5, lim.wall, Some(tt))
            && m.n[h.tri as usize].dot(n) < -0.7
        {
            f.thin.push((tt, h.t));
        }
        if lim.gap > 0.0
            && let Some(h) = bvh.ray(m, c, n, 1e-5, lim.gap, Some(tt))
            && m.n[h.tri as usize].dot(n) < -0.7
        {
            f.narrow.push((tt, h.t));
        }
    }

    // The plate.
    let size = m.hi - m.lo;
    let [bx, by, bz] = lim.bed;
    let straight = size.x <= bx + 1e-6 && size.y <= by + 1e-6;
    let turned = size.y <= bx + 1e-6 && size.x <= by + 1e-6;
    f.fits = size.z <= bz + 1e-6 && (straight || turned);
    f.turn_to_fit = f.fits && !straight;
    f
}

/// Stands on little for its height: it may wobble, tip over or come loose part way up (a brim helps).
pub fn small_footprint(f: &Findings) -> bool {
    let h = f.height();
    let base = f.contact_area.max(0.0).sqrt();
    h > 15.0 && (base < 1e-6 || h / base > 4.0)
}

/// Where two bodies (in the model's own frame) come closer than `gap`, or run into each other.
#[derive(Clone, Debug, Serialize)]
pub struct Clearance {
    pub a: usize,
    pub b: usize,
    /// The smallest gap found (0 where they overlap).
    pub min: f64,
    pub overlap: bool,
    /// How far they run into each other where they overlap (0 when they only touch).
    pub depth: f64,
    /// Triangles of each body that are too close: (triangle, gap).
    pub tris_a: Vec<(u32, f64)>,
    pub tris_b: Vec<(u32, f64)>,
}

/// Clearances between every pair of bodies whose boxes come within `reach` of each other. Gaps up to `reach` are
/// measured; those under `gap` are listed.
pub fn clearances(meshes: &[PMesh], gap: f64, reach: f64) -> Vec<Clearance> {
    let bvhs: Vec<Bvh> = meshes.iter().map(Bvh::new).collect();
    let mut out = Vec::new();
    for a in 0..meshes.len() {
        for b in a + 1..meshes.len() {
            let (ma, mb) = (&meshes[a], &meshes[b]);
            let near = (ma.lo - DVec3::splat(reach)).cmple(mb.hi).all() && (mb.lo - DVec3::splat(reach)).cmple(ma.hi).all();
            if !near {
                continue;
            }
            let (ta, ova, mina, da) = one_way(ma, mb, &bvhs[b], gap, reach);
            let (tb, ovb, minb, db) = one_way(mb, ma, &bvhs[a], gap, reach);
            let min = mina.min(minb);
            if min.is_finite() {
                out.push(Clearance { a, b, min, overlap: ova || ovb, depth: da.max(db), tris_a: ta, tris_b: tb });
            }
        }
        if out.len() > 10_000 {
            break;
        }
    }
    out
}

fn one_way(from: &PMesh, to: &PMesh, bvh: &Bvh, gap: f64, reach: f64) -> (Vec<(u32, f64)>, bool, f64, f64) {
    let (mut close, mut overlap, mut min, mut depth) = (Vec::new(), false, f64::INFINITY, 0.0f64);
    let (lo, hi) = (to.lo - DVec3::splat(reach), to.hi + DVec3::splat(reach));
    for t in (0..from.tris.len()).step_by(from.ray_step()) {
        let c = from.centroid(t);
        let n = from.n[t];
        if n == DVec3::ZERO || c.cmplt(lo).any() || c.cmpgt(hi).any() {
            continue;
        }
        // Out from this surface: meeting the other body's surface facing back is a gap.
        if let Some(h) = bvh.ray(to, c, n, -1e-9, reach, None)
            && to.n[h.tri as usize].dot(n) < -0.5
        {
            min = min.min(h.t.max(0.0));
            if h.t < gap {
                close.push((t as u32, h.t.max(0.0)));
            }
        }
        // Inside the other body: the ray outwards first meets one of its faces from within.
        if let Some(h) = bvh.ray(to, c, n, 1e-6, reach.max(1.0) * 50.0, None)
            && to.n[h.tri as usize].dot(n) > 0.5
            && inside(to, bvh, c)
        {
            overlap = true;
            min = 0.0;
            close.push((t as u32, 0.0));
            // Back into this body, the other one's surface leaves off this far in.
            if let Some(h) = bvh.ray(to, c, -n, 1e-6, reach.max(1.0) * 50.0, None)
                && to.n[h.tri as usize].dot(n) < -0.5
            {
                depth = depth.max(h.t);
            }
        }
    }
    (close, overlap, min, depth)
}

/// Whether a point is inside a closed mesh (odd crossings straight up).
pub fn inside(m: &PMesh, bvh: &Bvh, p: DVec3) -> bool {
    let d = DVec3::new(0.000_123, 0.000_217, 1.0).normalize();
    let mut o = p;
    let mut crossings = 0;
    for _ in 0..64 {
        match bvh.ray(m, o, d, 1e-7, f64::INFINITY, None) {
            Some(h) => {
                crossings += 1;
                o += d * (h.t + 1e-6);
            }
            None => break,
        }
    }
    crossings % 2 == 1
}

/// Filament, cost and time, roughly: walls of `walls` lines, `infill` (0..1) inside, plus the support.
#[derive(Clone, Debug, Serialize)]
pub struct Estimate {
    pub grams: f64,
    pub meters: f64,
    pub cost: f64,
    pub minutes: f64,
}

pub fn estimate(f: &Findings, lim: &Limits, density: f64, price_per_kg: f64, infill: f64, walls: f64) -> Estimate {
    let shell = (f.area * walls * lim.nozzle * 1.1).min(f.volume);
    let inside = (f.volume - shell).max(0.0) * infill.clamp(0.0, 1.0);
    let support = f.support_volume * 0.15;
    let mm3 = shell + inside + support;
    let grams = mm3 / 1000.0 * density;
    let filament_area = std::f64::consts::PI * 0.875 * 0.875;
    // About 9 mm³/s on average once travel, small layers and slower outer walls are counted.
    let minutes = mm3 / 9.0 / 60.0 + f.height() / lim.layer * 4.0 / 60.0;
    Estimate { grams, meters: mm3 / filament_area / 1000.0, cost: grams / 1000.0 * price_per_kg, minutes }
}
