//! The Print workspace: the bodies laid on a printer's plate in their print poses, painted where they'll need
//! support, bridge too far, start in mid-air, have walls too thin or gaps too narrow, or sit too close to each other;
//! a panel to pick the printer, find the best way down, fix holes and the base, match colours to real spools,
//! estimate filament and send it all to the slicer.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use glam::{DQuat, DVec3};
use serde_json::json;
use shapecraft_doc::{Appearance, Body, Decal, DecalImage, Document, ItemId, Pick};
use shapecraft_engine::print::analysis::{self, Clearance, Findings, Limits, SpanKind};
use shapecraft_engine::print::mesh::PMesh;
use shapecraft_engine::print::orient::{self, Pose};
use shapecraft_engine::print::printers::{self, Plate, Printer};
use shapecraft_engine::print::spools;
use shapecraft_kernel::Mesh;
use shapecraft_render::{Overlay, Rgba};

use super::Workspace;
use crate::settings::PrintPrefs;
use crate::theme::{self, Tokens, radius};

/// Ids the plate uses in the Print workspace's own scene (far from any real item, under bit 48: the renderer keys
/// bodies by id × 4).
pub const PLATE_BODY: ItemId = ItemId((1 << 46) + 101);
const PLATE_IMAGE: ItemId = ItemId((1 << 46) + 102);
const PLATE_DECAL: ItemId = ItemId((1 << 46) + 103);
/// Pixels per millimetre of the plate's picture.
const PLATE_PX: f64 = 3.0;

/// Filaments for the estimate: name, density (g/cm³).
pub const MATERIALS: &[(&str, f64)] =
    &[("PLA", 1.24), ("PETG", 1.27), ("ABS", 1.04), ("ASA", 1.07), ("TPU", 1.21), ("PA (Nylon)", 1.14), ("PC", 1.20), ("PLA-CF", 1.29)];

/// Gaps found between bodies: the pair and what was measured.
type Gaps = Arc<Vec<(ItemId, ItemId, Clearance)>>;
/// A picture: width, height, RGBA.
type Picture = Arc<(u32, u32, Vec<u8>)>;

/// The Print panel's pop-down lists.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum PrintMenu {
    Printer,
    Slicer,
    Material,
}

#[derive(Default)]
pub struct PrintWs {
    /// Picking a face to lay the selected body on.
    pub lay_on_face: bool,
    /// The best poses found for a body (its id and mesh), best first.
    pub poses: Option<(ItemId, usize, Vec<Pose>)>,
    /// A pose under the pointer in the list: shown on the plate until the pointer leaves.
    pub hover_pose: Option<(ItemId, DQuat)>,
    /// The pop-down open in the panel and the row it hangs from.
    pub menu: Option<(PrintMenu, Rect)>,
    pub limits_open: bool,
    /// Sections folded shut (by their title).
    pub closed: Vec<&'static str>,
    /// The camera was fitted to the plate since the workspace opened.
    pub framed: bool,
    pub(super) scene: Option<(u64, Arc<Document>)>,
    findings: HashMap<u64, Arc<Findings>>,
    clearances: Option<(u64, Gaps)>,
    holes: HashMap<(ItemId, u64), usize>,
    plate: Option<(u64, Picture)>,
    /// Where each body sits in the scene (its turn, then the shift onto the plate).
    placed: HashMap<ItemId, (DQuat, DVec3)>,
}

impl PrintWs {
    /// Drops everything worked out (the workspace was left).
    pub fn reset(&mut self) {
        let plate = self.plate.take();
        *self = PrintWs { plate, ..Default::default() };
    }
}

/// The printer the settings name.
pub fn printer(p: &PrintPrefs) -> Printer {
    printers::resolve(&p.printer, p.custom_size)
}

/// The limits the checks use.
pub fn limits(p: &PrintPrefs) -> Limits {
    let pr = printer(p);
    Limits { overhang: p.overhang, bridge: p.bridge, wall: p.wall, gap: p.gap, layer: p.layer, nozzle: pr.nozzle, bed: pr.size }.sanitized()
}

fn quat_key(q: DQuat) -> [u64; 4] {
    [q.x.to_bits(), q.y.to_bits(), q.z.to_bits(), q.w.to_bits()]
}

fn hash_of(v: impl Hash) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn limits_key(l: &Limits) -> u64 {
    hash_of([l.overhang, l.bridge, l.wall, l.gap, l.layer, l.nozzle, l.bed[0], l.bed[1], l.bed[2]].map(f64::to_bits))
}

/// A mesh moved by `d`.
fn shifted(m: &Mesh, d: DVec3) -> Mesh {
    let f = |p: &[f32; 3]| [p[0] + d.x as f32, p[1] + d.y as f32, p[2] + d.z as f32];
    Mesh {
        positions: m.positions.iter().map(f).collect(),
        normals: m.normals.clone(),
        indices: m.indices.clone(),
        triangle_faces: m.triangle_faces.clone(),
        edges: m.edges.iter().map(|l| l.iter().map(f).collect()).collect(),
        edge_ids: m.edge_ids.clone(),
        edge_faces: m.edge_faces.clone(),
        bounds_cache: Default::default(),
    }
}

/// The plate: a slab the size of the build area, 2 mm thick, its top at z = 0 (face 0 on top, 1 the rest).
fn plate_mesh(w: f64, d: f64) -> Mesh {
    let (w, d, t) = (w as f32, d as f32, 2.0f32);
    let mut m = Mesh::default();
    let mut quad = |pts: [[f32; 3]; 4], n: [f32; 3], face: u32| {
        let base = m.positions.len() as u32;
        m.positions.extend(pts);
        m.normals.extend([n; 4]);
        m.indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
        m.triangle_faces.extend([face, face]);
    };
    quad([[0.0, 0.0, 0.0], [w, 0.0, 0.0], [w, d, 0.0], [0.0, d, 0.0]], [0.0, 0.0, 1.0], 0);
    quad([[0.0, 0.0, -t], [0.0, d, -t], [w, d, -t], [w, 0.0, -t]], [0.0, 0.0, -1.0], 1);
    quad([[0.0, 0.0, -t], [w, 0.0, -t], [w, 0.0, 0.0], [0.0, 0.0, 0.0]], [0.0, -1.0, 0.0], 1);
    quad([[w, d, -t], [0.0, d, -t], [0.0, d, 0.0], [w, d, 0.0]], [0.0, 1.0, 0.0], 1);
    quad([[0.0, d, -t], [0.0, 0.0, -t], [0.0, 0.0, 0.0], [0.0, d, 0.0]], [-1.0, 0.0, 0.0], 1);
    quad([[w, 0.0, -t], [w, d, -t], [w, d, 0.0], [w, 0.0, 0.0]], [1.0, 0.0, 0.0], 1);
    m.edges = vec![vec![[0.0, 0.0, 0.0], [w, 0.0, 0.0], [w, d, 0.0], [0.0, d, 0.0], [0.0, 0.0, 0.0]]];
    m.edge_ids = vec![0];
    m.edge_faces = vec![[0, 1]];
    m
}

/// The plate's picture: the sheet's texture, a 10 mm grid (50 mm bolder) and the printer's name at the front.
fn plate_picture(pr: &Printer, brand: bool) -> (u32, u32, Vec<u8>) {
    let (w, h) = ((pr.size[0] * PLATE_PX).round().clamp(16.0, 2400.0) as u32, (pr.size[1] * PLATE_PX).round().clamp(16.0, 2400.0) as u32);
    let px_mm = w as f64 / pr.size[0];
    let (base, speck, line, ink): ([f32; 3], [f32; 3], [f32; 3], [f32; 3]) = match pr.plate {
        Plate::TexturedDark => ([31.0, 31.0, 33.0], [84.0, 74.0, 54.0], [56.0, 56.0, 60.0], [128.0, 128.0, 136.0]),
        Plate::TexturedGold => ([120.0, 92.0, 48.0], [160.0, 128.0, 72.0], [140.0, 108.0, 60.0], [40.0, 28.0, 14.0]),
        Plate::SmoothBlack => ([24.0, 24.0, 26.0], [34.0, 34.0, 36.0], [52.0, 52.0, 56.0], [140.0, 140.0, 146.0]),
        Plate::Plain => ([58.0, 58.0, 60.0], [64.0, 64.0, 66.0], [78.0, 78.0, 82.0], [150.0, 150.0, 156.0]),
    };
    let textured = matches!(pr.plate, Plate::TexturedDark | Plate::TexturedGold);
    let mut px = vec![0u8; (w * h * 4) as usize];
    let mut seed: u32 = 0x9e37_79b9;
    for y in 0..h {
        for x in 0..w {
            // A cheap hash for the powder-coat speckle.
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let r = (seed & 0xffff) as f32 / 65535.0;
            // A fine even grain, with the odd brighter fleck of the powder coat.
            let t = if textured { (r - 0.5) * 0.18 + if r > 0.992 { 0.55 } else { 0.0 } } else { (r - 0.5) * 0.05 };
            let mut c = [0.0f32; 3];
            for k in 0..3 {
                c[k] = base[k] + (speck[k] - base[k]) * t.clamp(-0.3, 1.0);
            }
            // The grid, from the plate's front left corner.
            let (mx, my) = (x as f64 / px_mm, (h - 1 - y) as f64 / px_mm);
            let near = |v: f64, step: f64| {
                let f = v.rem_euclid(step);
                f.min(step - f) * px_mm
            };
            let major = near(mx, 50.0).min(near(my, 50.0)) < 0.9;
            let minor = near(mx, 10.0).min(near(my, 10.0)) < 0.5;
            // The printable area's rim, 3 mm in from the edge, like the line printed on real sheets.
            let (ex, ey) = (pr.size[0] - mx, pr.size[1] - my);
            let edge = [mx, my, ex, ey].into_iter().fold(f64::INFINITY, f64::min);
            let rim = ((edge - 3.0).abs() * px_mm) < 0.7;
            let a = if rim {
                0.75
            } else if major {
                0.42
            } else if minor {
                0.18
            } else {
                0.0
            };
            for k in 0..3 {
                c[k] += (line[k] - c[k]) * a;
            }
            let i = ((y * w + x) * 4) as usize;
            px[i] = c[0].clamp(0.0, 255.0) as u8;
            px[i + 1] = c[1].clamp(0.0, 255.0) as u8;
            px[i + 2] = c[2].clamp(0.0, 255.0) as u8;
            px[i + 3] = 255;
        }
    }
    if brand {
        // The printer's name in the app's own lettering, front and centre (where plates carry theirs).
        let name = if pr.brand.is_empty() {
            format!("{} × {} × {}", pr.size[0], pr.size[1], pr.size[2])
        } else {
            format!("{}  {}", pr.brand, pr.model)
        };
        let size_mm = (pr.size[0] / 20.0).clamp(6.0, 16.0);
        let outlines = shapecraft_doc::text::outlines(&name, glam::DVec2::ZERO, size_mm, 0.0);
        let (mut lo, mut hi) = (glam::DVec2::splat(f64::INFINITY), glam::DVec2::splat(f64::NEG_INFINITY));
        for p in outlines.iter().flatten() {
            lo = lo.min(*p);
            hi = hi.max(*p);
        }
        if lo.is_finite() {
            let at = glam::DVec2::new(pr.size[0] * 0.5 - (lo.x + hi.x) * 0.5, size_mm * 1.1 - lo.y);
            let to_px = |p: glam::DVec2| ((p.x + at.x) * px_mm, (h as f64) - (p.y + at.y) * px_mm);
            let polys: Vec<Vec<(f64, f64)>> = outlines.iter().map(|o| o.iter().map(|p| to_px(*p)).collect()).collect();
            fill_even_odd(&mut px, w, h, &polys, ink, 0.85);
        }
    }
    (w, h, px)
}

/// Fills polygons (even-odd, so letters keep their holes) into an RGBA picture, 4× sampled down each pixel row.
fn fill_even_odd(px: &mut [u8], w: u32, h: u32, polys: &[Vec<(f64, f64)>], ink: [f32; 3], alpha: f32) {
    let (mut y0, mut y1) = (f64::INFINITY, f64::NEG_INFINITY);
    for p in polys.iter().flatten() {
        y0 = y0.min(p.1);
        y1 = y1.max(p.1);
    }
    if !y0.is_finite() {
        return;
    }
    let (ya, yb) = ((y0.floor().max(0.0)) as u32, (y1.ceil().min(h as f64 - 1.0)) as u32);
    let mut cover = vec![0f32; w as usize];
    for y in ya..=yb {
        cover.iter_mut().for_each(|c| *c = 0.0);
        for sub in 0..4 {
            let sy = y as f64 + (sub as f64 + 0.5) / 4.0;
            let mut xs: Vec<f64> = Vec::new();
            for poly in polys {
                for i in 0..poly.len() {
                    let (a, b) = (poly[i], poly[(i + 1) % poly.len()]);
                    if (a.1 <= sy && b.1 > sy) || (b.1 <= sy && a.1 > sy) {
                        xs.push(a.0 + (sy - a.1) / (b.1 - a.1) * (b.0 - a.0));
                    }
                }
            }
            xs.sort_by(f64::total_cmp);
            for pair in xs.chunks(2) {
                let [a, b] = [pair[0], *pair.get(1).unwrap_or(&pair[0])];
                let (xa, xb) = (a.max(0.0), b.min(w as f64));
                let mut x = xa.floor() as i64;
                while (x as f64) < xb && x < w as i64 {
                    if x >= 0 {
                        let l = (x as f64).max(xa);
                        let r = ((x + 1) as f64).min(xb);
                        cover[x as usize] += ((r - l).max(0.0) / 4.0) as f32;
                    }
                    x += 1;
                }
            }
        }
        for (x, c) in cover.iter().enumerate() {
            if *c > 0.0 {
                let a = (c.min(1.0) * alpha).clamp(0.0, 1.0);
                let i = ((y * w + x as u32) * 4) as usize;
                for k in 0..3 {
                    px[i + k] = (f32::from(px[i + k]) * (1.0 - a) + ink[k] * a).round() as u8;
                }
            }
        }
    }
}

impl Workspace {
    /// Enters or leaves the Print workspace.
    pub(crate) fn toggle_print(&mut self) {
        self.printing = !self.printing;
        self.visualizing = false;
        self.drawings = None;
        self.tool = super::tools::Tool::Idle;
        self.print.reset();
        if self.printing {
            self.session.selection.retain(|p| matches!(p, Pick::Body { .. }));
        }
    }

    /// The pose a body shows with: one being previewed from the list, else its own.
    fn shown_pose(&self, id: ItemId) -> DQuat {
        match self.print.hover_pose {
            Some((b, q)) if b == id => q,
            _ => self.session.doc.print.pose(id),
        }
    }

    /// The plate is drawn: asked for, and the view looks down on it (from below it would hide the undersides, where
    /// the support goes).
    fn plate_shown(&self) -> bool {
        self.settings.print.plate && self.camera.eye().z >= 0.0
    }

    /// What the Print workspace shows: each shown body turned to its pose and laid on the plate, and the plate.
    pub(crate) fn print_scene(&mut self) -> Arc<Document> {
        let prefs = self.settings.print.clone();
        let pr = printer(&prefs);
        let doc = &self.session.doc;
        let shown: Vec<&Body> = doc.bodies.iter().filter(|b| doc.item_shown(b.id)).collect();
        let key = hash_of((
            self.session.revision,
            shown.iter().map(|b| (b.id.0, Arc::as_ptr(&b.mesh) as usize, quat_key(self.shown_pose(b.id)))).collect::<Vec<_>>(),
            &prefs.printer,
            prefs.custom_size.map(f64::to_bits),
            self.plate_shown(),
            prefs.brand,
        ));
        if let Some((k, d)) = &self.print.scene
            && *k == key
        {
            return d.clone();
        }
        let posed: Vec<(&Body, DQuat, Mesh)> = shown
            .iter()
            .map(|b| {
                let q = self.shown_pose(b.id);
                (*b, q, shapecraft_engine::print::posed_mesh(&b.mesh, q, None))
            })
            .collect();
        let sizes: Vec<(f64, f64)> = posed
            .iter()
            .map(|(_, _, m)| m.bounds().map_or((0.0, 0.0), |(lo, hi)| (f64::from(hi[0] - lo[0]), f64::from(hi[1] - lo[1]))))
            .collect();
        let mut at = shapecraft_engine::print::arrange(&sizes, [pr.size[0], pr.size[1]], 8.0);
        // The group sits in the middle of the plate, as a slicer puts it.
        let (mut lo, mut hi) = (glam::DVec2::splat(f64::INFINITY), glam::DVec2::splat(f64::NEG_INFINITY));
        for ((x, y), (w, d)) in at.iter().zip(&sizes) {
            lo = lo.min(glam::DVec2::new(x - w * 0.5, y - d * 0.5));
            hi = hi.max(glam::DVec2::new(x + w * 0.5, y + d * 0.5));
        }
        if lo.is_finite() && hi.x <= pr.size[0] && hi.y <= pr.size[1] {
            let d = glam::DVec2::new(pr.size[0], pr.size[1]) * 0.5 - (lo + hi) * 0.5;
            for p in &mut at {
                p.0 += d.x;
                p.1 += d.y;
            }
        }
        let mut out = Document::new(doc.name.clone());
        out.visual = doc.visual.clone();
        self.print.placed.clear();
        for ((b, q, m), (x, y)) in posed.into_iter().zip(at) {
            let shift = m
                .bounds()
                .map_or(DVec3::ZERO, |(lo, hi)| DVec3::new(x - f64::from(lo[0] + hi[0]) * 0.5, y - f64::from(lo[1] + hi[1]) * 0.5, 0.0));
            // Turned about the origin and dropped onto the plate by posed_mesh, then moved: one shift in all.
            let drop = {
                let lowest = b
                    .mesh
                    .positions
                    .iter()
                    .map(|p| (q * DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))).z)
                    .fold(f64::INFINITY, f64::min);
                if lowest.is_finite() { -lowest } else { 0.0 }
            };
            self.print.placed.insert(b.id, (q, shift + DVec3::Z * drop));
            let mut body = (*b).clone();
            body.mesh = Arc::new(shifted(&m, shift));
            out.bodies.push(body);
        }
        if self.plate_shown() {
            let img_key = hash_of((&prefs.printer, prefs.custom_size.map(f64::to_bits), prefs.brand));
            let pixels = match &self.print.plate {
                Some((k, p)) if *k == img_key => p.clone(),
                _ => {
                    let p = Arc::new(plate_picture(&pr, prefs.brand));
                    self.print.plate = Some((img_key, p.clone()));
                    p
                }
            };
            if let Ok(shape) = self.session.kernel.empty() {
                let mesh = plate_mesh(pr.size[0], pr.size[1]);
                let points: Vec<DVec3> =
                    mesh.positions.iter().map(|p| DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]))).collect();
                let facets = shapecraft_doc::Facets::new(points, &mesh.indices).map(Arc::new);
                out.bodies.push(Body {
                    id: PLATE_BODY,
                    name: pr.name(),
                    shape,
                    mesh: Arc::new(mesh),
                    visible: true,
                    appearance: Some(Appearance {
                        name: "Plate".into(),
                        color: [0.18, 0.18, 0.19],
                        metal: 0.0,
                        gloss: 0.2,
                        ..Default::default()
                    }),
                    face_colors: Vec::new(),
                    facets,
                });
                out.decal_images.push(DecalImage {
                    id: PLATE_IMAGE,
                    name: "Plate".into(),
                    ext: "png".into(),
                    material: false,
                    sheet: false,
                    look: None,
                    file: Arc::new(Vec::new()),
                    pixels,
                });
                out.decals.push(Decal {
                    id: PLATE_DECAL,
                    image: PLATE_IMAGE,
                    body: PLATE_BODY,
                    face: 0,
                    center: DVec3::new(pr.size[0] * 0.5, pr.size[1] * 0.5, 0.0),
                    normal: DVec3::Z,
                    up: DVec3::Y,
                    size: pr.size[0],
                    scale: 1.0,
                    rotate: 0.0,
                    opacity: 1.0,
                    projection: Default::default(),
                    axis: None,
                    extend: false,
                });
            }
        }
        let d = Arc::new(out);
        self.print.scene = Some((key, d.clone()));
        d
    }

    /// The checks for every body on the plate (worked out once per body, pose and limits).
    fn print_findings(&mut self, scene: &Document) -> Vec<(ItemId, Arc<Findings>)> {
        let lim = limits(&self.settings.print);
        let lk = limits_key(&lim);
        let mut out = Vec::new();
        let mut keep = std::collections::HashSet::new();
        for b in scene.bodies.iter().filter(|b| b.id != PLATE_BODY) {
            let key = hash_of((Arc::as_ptr(&b.mesh) as usize, lk));
            keep.insert(key);
            let f = self
                .print
                .findings
                .entry(key)
                .or_insert_with(|| Arc::new(analysis::analyze(&PMesh::new(&b.mesh, DQuat::IDENTITY), &lim)))
                .clone();
            out.push((b.id, f));
        }
        self.print.findings.retain(|k, _| keep.contains(k));
        out
    }

    /// Gaps between bodies, in the model as designed.
    fn print_clearances(&mut self) -> Gaps {
        let gap = limits(&self.settings.print).gap;
        let key = hash_of((self.session.revision, gap.to_bits()));
        if let Some((k, c)) = &self.print.clearances
            && *k == key
        {
            return c.clone();
        }
        let doc = &self.session.doc;
        let shown: Vec<&Body> = doc.bodies.iter().filter(|b| doc.item_shown(b.id)).take(200).collect();
        let meshes: Vec<PMesh> = shown.iter().map(|b| PMesh::new(&b.mesh, DQuat::IDENTITY)).collect();
        let list: Vec<(ItemId, ItemId, Clearance)> = analysis::clearances(&meshes, gap.max(0.05), 1.0)
            .into_iter()
            .filter(|c| c.overlap || c.min < gap)
            .map(|c| (shown[c.a].id, shown[c.b].id, c))
            .collect();
        let c = Arc::new(list);
        self.print.clearances = Some((key, c.clone()));
        c
    }

    fn side_hole_count(&mut self, id: ItemId) -> usize {
        let key = (id, hash_of((self.session.revision, quat_key(self.session.doc.print.pose(id)))));
        if let Some(n) = self.print.holes.get(&key) {
            return *n;
        }
        let n = shapecraft_engine::print::side_holes(&self.session, id, 1.5).map_or(0, |h| h.len());
        self.print.holes.retain(|(b, _), _| *b != id);
        self.print.holes.insert(key, n);
        n
    }

    /// The checks painted on the bodies, the islands as dots, the build volume as lines.
    pub(crate) fn print_overlays(&mut self) -> Vec<Overlay> {
        let scene = self.print_scene();
        let prefs = self.settings.print.clone();
        let lim = limits(&prefs);
        let mut out = Vec::new();
        let found = self.print_findings(&scene);
        for (id, f) in &found {
            let Some(b) = scene.body(*id) else { continue };
            let pm = PMesh::new(&b.mesh, DQuat::IDENTITY);
            let tris = |list: &mut dyn Iterator<Item = u32>| -> Vec<[DVec3; 3]> { list.map(|t| pm.corners(t as usize)).collect() };
            let mut paint = |tris: Vec<[DVec3; 3]>, c: Rgba| {
                if !tris.is_empty() {
                    out.push(Overlay::Paint { tris, color: c });
                }
            };
            if prefs.overhangs {
                paint(tris(&mut f.steep.iter().copied()), Rgba(240, 170, 40, 120));
                let in_long: std::collections::HashSet<u32> = f
                    .spans
                    .iter()
                    .filter(|s| s.kind == SpanKind::Bridge && s.length > lim.bridge)
                    .flat_map(|s| s.tris.iter().copied())
                    .collect();
                paint(tris(&mut f.support.iter().copied().filter(|t| !in_long.contains(t))), Rgba(226, 58, 48, 165));
            }
            if prefs.bridges {
                for s in f.spans.iter().filter(|s| s.kind == SpanKind::Bridge) {
                    let c = if s.length > lim.bridge { Rgba(220, 60, 210, 170) } else { Rgba(70, 150, 255, 95) };
                    paint(tris(&mut s.tris.iter().copied()), c);
                }
            }
            if prefs.thin {
                paint(tris(&mut f.thin.iter().map(|x| x.0)), Rgba(150, 90, 255, 175));
            }
            if prefs.gaps {
                paint(tris(&mut f.narrow.iter().map(|x| x.0)), Rgba(40, 210, 230, 165));
            }
            if prefs.islands {
                for p in &f.islands {
                    out.push(Overlay::Dot { p: *p, color: Rgba(255, 70, 60, 255), size: 9.0 });
                }
            }
        }
        if prefs.clearances {
            let clear = self.print_clearances();
            for (a, b, c) in clear.iter() {
                for (id, list) in [(*a, &c.tris_a), (*b, &c.tris_b)] {
                    let (Some(src), Some((q, shift))) = (self.session.doc.body(id), self.print.placed.get(&id).copied()) else { continue };
                    let pm = PMesh::new(&src.mesh, DQuat::IDENTITY);
                    let tris: Vec<[DVec3; 3]> = list.iter().map(|(t, _)| pm.corners(*t as usize).map(|p| q * p + shift)).collect();
                    if !tris.is_empty() {
                        let col = if c.overlap { Rgba(255, 40, 40, 190) } else { Rgba(255, 128, 0, 180) };
                        out.push(Overlay::Paint { tris, color: col });
                    }
                }
            }
        }
        // The build volume.
        let [x, y, z] = printer(&prefs).size;
        let c = Rgba(120, 132, 156, 70);
        let corners = [DVec3::new(0.0, 0.0, 0.0), DVec3::new(x, 0.0, 0.0), DVec3::new(x, y, 0.0), DVec3::new(0.0, y, 0.0)];
        for i in 0..4 {
            let (a, b) = (corners[i], corners[(i + 1) % 4]);
            out.push(Overlay::Edge { a: a + DVec3::Z * z, b: b + DVec3::Z * z, color: c, width: 1.0 });
            out.push(Overlay::Edge { a, b: a + DVec3::Z * z, color: c, width: 1.0 });
            if !self.plate_shown() {
                out.push(Overlay::Edge { a, b, color: c, width: 1.2 });
            }
        }
        out
    }

    /// Fits the view to the plate, the first frame in the workspace.
    pub(crate) fn print_frame(&mut self) {
        if self.print.framed {
            return;
        }
        self.print.framed = true;
        let [x, y, z] = printer(&self.settings.print).size;
        let mut c = self.camera;
        c.fit(DVec3::new(0.0, 0.0, 0.0), DVec3::new(x, y, z * 0.35));
        self.animate_to(c);
    }

    /// A click in the Print workspace: lays the body on the face when asked, else picks the whole body.
    pub(crate) fn print_click(&mut self, at: egui::Pos2, shift: bool) {
        let pick = self.pick_at(at).map(|(p, _)| p).filter(|p| p.body() != Some(PLATE_BODY));
        if self.print.lay_on_face {
            self.print.lay_on_face = false;
            if let Some(Pick::Face { body, face }) = pick
                && let Some(b) = self.session.doc.body(body)
            {
                // The face's outward normal in the model (area-weighted over its triangles) goes down.
                let pm = PMesh::new(&b.mesh, DQuat::IDENTITY);
                let n: DVec3 = (0..pm.tris.len()).filter(|t| pm.faces[*t] == face).map(|t| pm.n[t] * pm.area[t]).sum();
                if n.length() > 1e-12 {
                    let d = n.normalize();
                    let _ = self.run("print_pose", json!({ "items": [body.0], "down": [d.x, d.y, d.z] }));
                    self.session.selection = vec![Pick::Body { body }];
                    return;
                }
            }
            self.toast("Click a flat face to lay the body on");
            return;
        }
        match pick.and_then(|p| p.body()) {
            Some(body) if shift => {
                if let Some(i) = self.session.selection.iter().position(|p| *p == Pick::Body { body }) {
                    self.session.selection.remove(i);
                } else {
                    self.session.selection.push(Pick::Body { body });
                }
            }
            Some(body) => self.session.selection = vec![Pick::Body { body }],
            None if !shift => self.session.selection.clear(),
            None => {}
        }
    }

    fn print_selected(&self) -> Option<ItemId> {
        self.session.selection.iter().find_map(Pick::body).filter(|b| *b != PLATE_BODY)
    }
}

// ---- the panel ----

/// A section's title as Visualization draws them: a hairline above, bold white, a chevron that folds it. Returns
/// whether it's open.
fn section(ws: &mut Workspace, ui: &mut Ui, title: &'static str) -> bool {
    let w = ui.available_width();
    ui.add_space(8.0);
    let (line, _) = ui.allocate_exact_size(vec2(w, 9.0), Sense::hover());
    ui.painter()
        .line_segment([pos2(line.left(), line.top() + 0.5), pos2(line.right(), line.top() + 0.5)], Stroke::new(1.0, theme::c(0x3e3d3e)));
    heading_row(ws, ui, title)
}

/// The first section's title (no line above it).
fn heading_row(ws: &mut Workspace, ui: &mut Ui, title: &'static str) -> bool {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, 22.0), Sense::click());
    let open = !ws.print.closed.contains(&title);
    let p = ui.painter();
    p.text(pos2(r.left() + 2.0, r.center().y), Align2::LEFT_CENTER, crate::i18n::tr_s(title), theme::strong(13.5), Tokens::text_strong());
    let chev = Rect::from_center_size(pos2(r.right() - 8.0, r.center().y), vec2(9.0, 9.0));
    let icon = if open { crate::icons::Icon::ChevronDown } else { crate::icons::Icon::ChevronRight };
    crate::icons::paint(p, chev, icon, if resp.hovered() { Tokens::text() } else { Tokens::text_dim() });
    if resp.clicked() {
        if open {
            ws.print.closed.push(title);
        } else {
            ws.print.closed.retain(|t| *t != title);
        }
    }
    ui.add_space(4.0);
    !ws.print.closed.contains(&title)
}

/// Rows grouped on a rounded card, as Visualization's lists sit.
fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) -> R {
    egui::Frame::NONE
        .fill(theme::c(0x2e2e30))
        .stroke(Stroke::new(1.0, theme::c(0x39393b)))
        .corner_radius(radius(8))
        .inner_margin(egui::Margin::symmetric(4, 4))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = 0.0;
            add(ui)
        })
        .inner
}

/// A quiet line in a card where there's nothing to show yet.
fn hint(ui: &mut Ui, text: &str) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
    ui.painter().text(r.center(), Align2::CENTER_CENTER, crate::i18n::tr_s(text), theme::body(12.0), Tokens::text_faint());
}

/// A figure on its own small card: a dim label over a big value.
fn stat(ui: &mut Ui, r: Rect, label: &str, value: &str, sub: &str) {
    let p = ui.painter();
    p.rect_filled(r, radius(8), theme::c(0x2e2e30));
    p.rect_stroke(r, radius(8), Stroke::new(1.0, theme::c(0x39393b)), StrokeKind::Inside);
    p.text(pos2(r.left() + 10.0, r.top() + 13.0), Align2::LEFT_CENTER, crate::i18n::tr_s(label), theme::body(10.5), Tokens::text_dim());
    p.text(pos2(r.left() + 10.0, r.top() + 33.0), Align2::LEFT_CENTER, value, theme::strong(16.0), Tokens::text_strong());
    if !sub.is_empty() {
        p.text(pos2(r.left() + 10.0, r.bottom() - 11.0), Align2::LEFT_CENTER, sub, theme::body(10.5), Tokens::text_faint());
    }
}

/// A row: a swatch, a label, a value at the right and a switch when `on` is given. Returns whether the switch was
/// clicked.
fn check_row(ui: &mut Ui, swatch: Option<Color32>, label: &str, value: &str, warn: bool, on: Option<bool>) -> bool {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
    let p = ui.painter();
    if resp.hovered() && on.is_some() {
        p.rect_filled(r, radius(5), Tokens::row_hover());
    }
    let mut x = r.left() + 6.0;
    if let Some(c) = swatch {
        let faded = on == Some(false);
        p.circle_filled(pos2(x + 6.0, r.center().y), 5.0, if faded { c.gamma_multiply(0.3) } else { c });
        x += 18.0;
    }
    p.text(pos2(x, r.center().y), Align2::LEFT_CENTER, crate::i18n::tr_s(label), theme::body(12.5), Tokens::text());
    let vx = if on.is_some() { r.right() - 40.0 } else { r.right() - 6.0 };
    let col = if warn { theme::c(0xff8a65) } else { Tokens::text_dim() };
    p.text(pos2(vx, r.center().y), Align2::RIGHT_CENTER, crate::i18n::tr_s(value), theme::body(12.0), col);
    if let Some(on) = on {
        let t = Rect::from_center_size(pos2(r.right() - 18.0, r.center().y), vec2(26.0, 15.0));
        p.rect_filled(t, radius(8), if on { Tokens::accent() } else { theme::c(0x4a4a4c) });
        let knob = if on { t.right() - 7.5 } else { t.left() + 7.5 };
        p.circle_filled(pos2(knob, t.center().y), 5.8, Color32::WHITE);
    }
    on.is_some() && resp.clicked()
}

fn button(ui: &mut Ui, label: &str, primary: bool, enabled: bool) -> bool {
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, 26.0), if enabled { Sense::click() } else { Sense::hover() });
    let p = ui.painter();
    let fill = match (primary, enabled, resp.hovered()) {
        (_, false, _) => theme::c(0x333234),
        (true, _, true) => theme::c(0x3a62e8),
        (true, _, false) => theme::c(0x2f55d4),
        (false, _, true) => Tokens::button_hover(),
        (false, _, false) => theme::c(0x3a393b),
    };
    p.rect_filled(r, radius(6), fill);
    let ink = if enabled { Color32::WHITE } else { Tokens::text_faint() };
    p.text(r.center(), Align2::CENTER_CENTER, crate::i18n::tr_s(label), theme::body(12.5), ink);
    ui.add_space(4.0);
    enabled && resp.clicked()
}

fn number(ui: &mut Ui, label: &str, unit: &str, v: &mut f64, lo: f64, hi: f64, id: &str) -> bool {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
    ui.painter().text(pos2(r.left() + 6.0, r.center().y), Align2::LEFT_CENTER, crate::i18n::tr_s(label), theme::body(12.5), Tokens::text());
    let field = Rect::from_min_max(pos2(r.right() - 92.0, r.top() + 2.0), pos2(r.right() - 30.0, r.bottom() - 2.0));
    ui.painter().rect_filled(field, radius(4), theme::c(0x2a2a2c));
    ui.painter().rect_stroke(field, radius(4), Stroke::new(1.0, theme::c(0x3a3a3c)), StrokeKind::Inside);
    ui.painter().text(pos2(r.right() - 6.0, r.center().y), Align2::RIGHT_CENTER, unit, theme::body(11.5), Tokens::text_dim());
    let key = ui.scope_id().with(("print-num", id));
    let mut text: String = ui.ctx().data(|d| d.get_temp::<String>(key)).unwrap_or_else(|| trim(*v));
    let resp = ui.put(
        field.shrink2(vec2(5.0, 1.0)),
        egui::TextEdit::singleline(&mut text).frame(egui::Frame::NONE).font(theme::body(12.0)).align(egui::Align2::RIGHT_CENTER),
    );
    let mut changed = false;
    if resp.has_focus() {
        ui.ctx().data_mut(|d| d.insert_temp(key, text.clone()));
    } else {
        ui.ctx().data_mut(|d| d.remove::<String>(key));
    }
    if resp.changed()
        && let Ok(n) = text.trim().replace(',', ".").parse::<f64>()
        && n.is_finite()
    {
        let n = n.clamp(lo, hi);
        if (n - *v).abs() > 1e-12 {
            *v = n;
            changed = true;
        }
    }
    changed
}

fn trim(v: f64) -> String {
    let s = format!("{v:.3}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

fn swatch_of(rgb: [f32; 3]) -> Color32 {
    Color32::from_rgb((rgb[0] * 255.0).round() as u8, (rgb[1] * 255.0).round() as u8, (rgb[2] * 255.0).round() as u8)
}

/// Height of the panel's foot: Printer and Slicer rows, Send, Exit.
const FOOT_H: f32 = 136.0;

/// The Print panel (in the right-hand column): the checks and tools scroll; the printer, the slicer and Send stay at
/// the foot.
pub(super) fn sidebar(ws: &mut Workspace, ui: &mut Ui, r: Rect) {
    let _ = super::panels::panel(ui, r, ws.glass());
    let title = Rect::from_min_size(r.min + vec2(14.0, 10.0), vec2(r.width() - 28.0, 22.0));
    ui.painter().text(title.left_center(), Align2::LEFT_CENTER, crate::i18n::tr_s("Print"), theme::strong(15.0), Tokens::text_strong());
    let foot = Rect::from_min_max(pos2(r.left() + 12.0, r.bottom() - 8.0 - FOOT_H), pos2(r.right() - 14.0, r.bottom() - 8.0));
    let body = Rect::from_min_max(pos2(r.left() + 12.0, title.bottom() + 6.0), pos2(r.right() - 6.0, foot.top() - 6.0));
    let mut child = ui.new_child(egui::UiBuilder::new().max_rect(body));
    let scrolled = egui::ScrollArea::vertical().id_salt("print-scroll").show(&mut child, |ui| {
        ui.set_width(body.width() - 8.0);
        if printer_card(ws, ui) {
            printer_section(ws, ui);
        }
        checks_section(ws, ui);
        orient_section(ws, ui);
        fixes_section(ws, ui);
        colours_section(ws, ui);
        estimate_section(ws, ui);
        ui.add_space(10.0);
    });
    // A list hanging from a row that scrolled away closes.
    if let Some((_, at)) = ws.print.menu
        && body.contains(at.center())
        && !scrolled.inner_rect.intersects(at)
    {
        ws.print.menu = None;
    }
    ui.painter()
        .line_segment([pos2(foot.left(), foot.top() - 3.0), pos2(foot.right(), foot.top() - 3.0)], Stroke::new(1.0, Tokens::divider()));
    let mut f = ui.new_child(egui::UiBuilder::new().max_rect(foot.shrink2(vec2(0.0, 4.0))));
    foot_rows(ws, &mut f);
    menus(ws, ui, r);
}

/// The foot: where it prints, which slicer opens it, and Send.
fn foot_rows(ws: &mut Workspace, ui: &mut Ui) {
    let pr = printer(&ws.settings.print);
    let slicer = super::slicers::pick(&ws.settings.slicer);
    if let Some(at) = picker_row(ui, "Printer", &pr.name(), "", ws.print.menu.is_some_and(|m| m.0 == PrintMenu::Printer)) {
        toggle_menu(ws, PrintMenu::Printer, at);
    }
    if let Some(at) = picker_row(ui, "Slicer", &crate::i18n::tr_s(&slicer), "", ws.print.menu.is_some_and(|m| m.0 == PrintMenu::Slicer)) {
        toggle_menu(ws, PrintMenu::Slicer, at);
    }
    ui.add_space(4.0);
    let label = crate::i18n::tr_s(format!("Send to {}", crate::i18n::tr_s(&slicer)));
    if button(ui, &label, true, !ws.session.doc.bodies.is_empty()) {
        ws.settings.slicer = slicer;
        ws.app_request = Some(crate::menubar::AppAction::SendToSlicer);
    }
    if button(ui, "Exit Print", false, true) {
        ws.toggle_print();
    }
}

fn toggle_menu(ws: &mut Workspace, which: PrintMenu, at: Rect) {
    ws.print.menu = if ws.print.menu.is_some_and(|m| m.0 == which && m.1 == at) { None } else { Some((which, at)) };
}

/// A row with a label at the left and a pop-down button holding the choice (and a quieter detail). Returns the
/// button's rect when it was clicked.
fn picker_row(ui: &mut Ui, label: &str, choice: &str, detail: &str, open: bool) -> Option<Rect> {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
    ui.painter().text(
        pos2(r.left() + 2.0, r.center().y),
        Align2::LEFT_CENTER,
        crate::i18n::tr_s(label),
        theme::body(12.5),
        Tokens::text_dim(),
    );
    let field = Rect::from_min_max(pos2(r.left() + 62.0, r.top() + 2.0), pos2(r.right(), r.bottom() - 2.0));
    let resp = ui.interact(field, ui.scope_id().with(("print-pick", label)), Sense::click());
    let fill = if open {
        theme::c(0x2f55d4)
    } else if resp.hovered() {
        Tokens::button_hover()
    } else {
        theme::c(0x343335)
    };
    let p = ui.painter();
    p.rect_filled(field, radius(6), fill);
    p.text(pos2(field.right() - 10.0, field.center().y), Align2::RIGHT_CENTER, "▾", theme::body(11.0), Tokens::text());
    let mut right = field.right() - 24.0;
    if !detail.is_empty() {
        let g = p.layout_no_wrap(detail.to_string(), theme::body(11.0), if open { Tokens::text() } else { Tokens::text_dim() });
        right -= g.size().x;
        p.galley(pos2(right, field.center().y - g.size().y / 2.0), g, Tokens::text_dim());
        right -= 8.0;
    }
    let room = (right - field.left() - 10.0).max(20.0);
    let g = p.layout(choice.to_string(), theme::strong(12.5), Tokens::text_strong(), f32::INFINITY);
    let g =
        if g.size().x > room { p.layout(elide(choice, room, ui), theme::strong(12.5), Tokens::text_strong(), f32::INFINITY) } else { g };
    p.galley(pos2(field.left() + 10.0, field.center().y - g.size().y / 2.0), g, Tokens::text_strong());
    resp.clicked().then_some(field)
}

/// `text` cut to fit `room` points, ending in "…".
fn elide(text: &str, room: f32, ui: &Ui) -> String {
    let fits = |t: &str| ui.painter().layout_no_wrap(t.to_string(), theme::strong(12.5), Color32::WHITE).size().x <= room;
    let chars: Vec<char> = text.chars().collect();
    (1..chars.len()).rev().map(|n| format!("{}…", chars[..n].iter().collect::<String>())).find(|t| fits(t)).unwrap_or_else(|| "…".into())
}

/// One line of a pop-down: a group heading, or a choice with a quieter detail at the right.
enum Entry {
    Head(String),
    Item { label: String, detail: String, current: bool },
}

/// The open pop-down, floating over the panel (nothing under it moves): below its row when it fits, else above,
/// else on the roomier side with a scroll; always inside the window.
fn menus(ws: &mut Workspace, ui: &mut Ui, panel: Rect) {
    let Some((which, at)) = ws.print.menu else { return };
    let (entries, ids): (Vec<Entry>, Vec<String>) = match which {
        PrintMenu::Printer => {
            let mut e = Vec::new();
            let mut ids = Vec::new();
            let mut brand = "";
            for p in printers::PRINTERS.iter().map(Some).chain([None]) {
                let (b, label, id, detail) = match p {
                    Some(p) => (p.brand, p.model.to_string(), p.id, format!("{}×{}×{}", p.size[0], p.size[1], p.size[2])),
                    None => ("Other", crate::i18n::tr_s("Custom size"), "custom", String::new()),
                };
                if b != brand {
                    brand = b;
                    e.push(Entry::Head(crate::i18n::tr_s(b)));
                    ids.push(String::new());
                }
                let current = ws.settings.print.printer == id || (id == "custom" && printers::find(&ws.settings.print.printer).is_none());
                e.push(Entry::Item { label, detail, current });
                ids.push(id.to_string());
            }
            (e, ids)
        }
        PrintMenu::Slicer => {
            let now = super::slicers::pick(&ws.settings.slicer);
            let names = super::slicers::choices();
            let e = names.iter().map(|n| Entry::Item { label: crate::i18n::tr_s(n), detail: String::new(), current: *n == now }).collect();
            (e, names.iter().map(|n| (*n).to_string()).collect())
        }
        PrintMenu::Material => {
            let now = &ws.settings.print.material;
            let e = MATERIALS
                .iter()
                .map(|(n, d)| Entry::Item { label: (*n).to_string(), detail: format!("{d:.2} g/cm³"), current: n == now })
                .collect();
            (e, MATERIALS.iter().map(|(n, _)| (*n).to_string()).collect())
        }
    };
    let width = at.width().max(panel.width() - 24.0).max(220.0);
    let bounds = ui.ctx().content_rect().shrink(8.0);
    let (picked, close) = dropdown(ui, which, at, width, bounds, &entries);
    if let Some(i) = picked
        && let Some(id) = ids.get(i).cloned()
    {
        ws.print.menu = None;
        match which {
            PrintMenu::Printer => {
                ws.settings.print.printer = id;
                ws.print.framed = false;
                ws.print_frame();
            }
            PrintMenu::Slicer => ws.settings.slicer = id,
            PrintMenu::Material => {
                if let Some((n, d)) = MATERIALS.iter().find(|(n, _)| *n == id) {
                    ws.settings.print.material = (*n).to_string();
                    ws.settings.print.density = *d;
                }
            }
        }
    } else if close {
        ws.print.menu = None;
    }
}

/// Where a pop-down of `height` goes for a row at `at`: its rect, inside `bounds`.
fn drop_rect(at: Rect, width: f32, height: f32, bounds: Rect) -> Rect {
    let below = bounds.bottom() - at.bottom() - 4.0;
    let above = at.top() - bounds.top() - 4.0;
    let (top, h) = if height <= below {
        (at.bottom() + 4.0, height)
    } else if height <= above {
        (at.top() - 4.0 - height, height)
    } else if below >= above {
        (at.bottom() + 4.0, below)
    } else {
        (bounds.top(), above)
    };
    let left = at.left().min(bounds.right() - width).max(bounds.left());
    Rect::from_min_size(pos2(left, top), vec2(width.min(bounds.width()), h.max(40.0)))
}

/// Draws the pop-down; returns the clicked entry and whether it should close (a click outside, Escape).
fn dropdown(ui: &mut Ui, which: PrintMenu, at: Rect, width: f32, bounds: Rect, entries: &[Entry]) -> (Option<usize>, bool) {
    const ROW: f32 = 24.0;
    const HEAD: f32 = 22.0;
    let height: f32 = entries.iter().map(|e| if matches!(e, Entry::Head(_)) { HEAD } else { ROW }).sum::<f32>() + 10.0;
    let rect = drop_rect(at, width, height, bounds);
    let id = ui.scope_id().with(("print-menu", format!("{which:?}")));
    let first = ui.ctx().data_mut(|d| {
        let seen = d.get_temp::<Rect>(id) == Some(at);
        d.insert_temp(id, at);
        !seen
    });
    let mut picked = None;
    let shown = egui::Area::new(id).fixed_pos(rect.min).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
        let (frame, _) = ui.allocate_exact_size(rect.size(), Sense::hover());
        ui.painter().rect_filled(frame, radius(8), Tokens::banner());
        ui.painter().rect_stroke(frame, radius(8), Stroke::new(1.0, Tokens::chip_border()), StrokeKind::Inside);
        let inner = frame.shrink(5.0);
        let mut list = ui.new_child(egui::UiBuilder::new().max_rect(inner));
        egui::ScrollArea::vertical().id_salt(("print-menu-scroll", format!("{which:?}"))).max_height(inner.height()).show(
            &mut list,
            |ui| {
                ui.set_width(inner.width());
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, e) in entries.iter().enumerate() {
                    match e {
                        Entry::Head(t) => {
                            let (r, _) = ui.allocate_exact_size(vec2(inner.width(), HEAD), Sense::hover());
                            ui.painter().text(
                                pos2(r.left() + 8.0, r.bottom() - 6.0),
                                Align2::LEFT_BOTTOM,
                                t,
                                theme::strong(11.0),
                                Tokens::text_faint(),
                            );
                        }
                        Entry::Item { label, detail, current } => {
                            let (r, resp) = ui.allocate_exact_size(vec2(inner.width(), ROW), Sense::click());
                            let p = ui.painter();
                            if resp.hovered() {
                                p.rect_filled(r, radius(5), theme::c(0x2453c9));
                            }
                            if *current {
                                p.text(
                                    pos2(r.left() + 8.0, r.center().y),
                                    Align2::LEFT_CENTER,
                                    "✓",
                                    theme::body(12.5),
                                    Tokens::text_strong(),
                                );
                                if first {
                                    resp.scroll_to_me(Some(egui::Align::Center));
                                }
                            }
                            p.text(
                                pos2(r.left() + 26.0, r.center().y),
                                Align2::LEFT_CENTER,
                                label,
                                theme::body(12.5),
                                Tokens::text_strong(),
                            );
                            if !detail.is_empty() {
                                let ink = if resp.hovered() { Tokens::text() } else { Tokens::text_faint() };
                                p.text(pos2(r.right() - 8.0, r.center().y), Align2::RIGHT_CENTER, detail, theme::body(11.0), ink);
                            }
                            if resp.clicked() {
                                picked = Some(i);
                            }
                        }
                    }
                }
            },
        );
    });
    crate::motion::include(ui.ctx(), shown.response.layer_id);
    let menu = shown.response.rect;
    let outside =
        !first && ui.input(|i| i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|q| !menu.contains(q) && !at.contains(q)));
    let escape = ui.input(|i| i.key_pressed(egui::Key::Escape));
    if picked.is_some() || outside || escape {
        ui.ctx().data_mut(|d| d.remove::<Rect>(id));
    }
    (picked, outside || escape)
}

/// The printer, up top where the panel starts: big enough to see what the checks are measured against, and a
/// click away from changing it.
fn printer_card(ws: &mut Workspace, ui: &mut Ui) -> bool {
    let pr = printer(&ws.settings.print);
    let shown = heading_row(ws, ui, "Printer");
    let w = ui.available_width();
    let (r, resp) = ui.allocate_exact_size(vec2(w, 46.0), Sense::click());
    let open = ws.print.menu.is_some_and(|m| m.0 == PrintMenu::Printer && m.1 == r);
    let p = ui.painter();
    p.rect_filled(r, radius(8), if resp.hovered() || open { Tokens::button_hover() } else { theme::c(0x343335) });
    p.rect_stroke(r, radius(8), Stroke::new(1.0, if open { Tokens::accent() } else { theme::c(0x4a4a4c) }), StrokeKind::Inside);
    p.text(pos2(r.left() + 12.0, r.top() + 15.0), Align2::LEFT_CENTER, pr.name(), theme::strong(14.0), Tokens::text_strong());
    p.text(
        pos2(r.left() + 12.0, r.bottom() - 12.0),
        Align2::LEFT_CENTER,
        format!("{} × {} × {} mm", pr.size[0], pr.size[1], pr.size[2]),
        theme::body(11.5),
        Tokens::text_dim(),
    );
    p.text(
        pos2(r.right() - 12.0, r.center().y),
        Align2::RIGHT_CENTER,
        format!("{} ▾", crate::i18n::tr_s("Change")),
        theme::body(12.0),
        Tokens::accent(),
    );
    if resp.clicked() {
        toggle_menu(ws, PrintMenu::Printer, r);
    }
    ui.add_space(6.0);
    shown
}

fn printer_section(ws: &mut Workspace, ui: &mut Ui) {
    if printers::find(&ws.settings.print.printer).is_none() {
        let mut s = ws.settings.print.custom_size;
        let mut changed = false;
        for (k, label) in ["Width", "Depth", "Height"].iter().enumerate() {
            changed |= number(ui, label, "mm", &mut s[k], 10.0, 2000.0, &format!("size{k}"));
        }
        if changed {
            ws.settings.print.custom_size = s;
        }
    }
    let p = &mut ws.settings.print;
    card(ui, |ui| {
        if check_row(ui, None, "Show Plate", "", false, Some(p.plate)) {
            p.plate = !p.plate;
        }
        if p.plate && check_row(ui, None, "Printer Name on Plate", "", false, Some(p.brand)) {
            p.brand = !p.brand;
        }
        if check_row(ui, None, "Layer Lines", &format!("{} mm", trim(p.layer)), false, Some(p.layers)) {
            p.layers = !p.layers;
        }
    });
}

fn checks_section(ws: &mut Workspace, ui: &mut Ui) {
    let scene = ws.print_scene();
    let found = ws.print_findings(&scene);
    let lim = limits(&ws.settings.print);
    let clear = ws.print_clearances();
    let (mut support, mut long, mut longest, mut islands, mut thin, mut thinnest, mut narrow, mut misfits) =
        (0.0, 0usize, 0.0f64, 0usize, 0usize, f64::INFINITY, 0usize, 0usize);
    for (_, f) in &found {
        support += f.support_area;
        long += f.long_bridges(&lim);
        longest = f.spans.iter().filter(|s| s.kind == SpanKind::Bridge).map(|s| s.length).fold(longest, f64::max);
        islands += f.islands.len();
        thin += usize::from(!f.thin.is_empty());
        thinnest = f.thin.iter().map(|x| x.1).fold(thinnest, f64::min);
        narrow += usize::from(!f.narrow.is_empty());
        misfits += usize::from(!f.fits);
    }
    let overlaps = clear.iter().filter(|c| c.2.overlap).count();
    let issues = usize::from(support >= 1.0)
        + usize::from(long > 0)
        + usize::from(islands > 0)
        + usize::from(thin > 0)
        + usize::from(narrow > 0)
        + usize::from(!clear.is_empty())
        + usize::from(misfits > 0);
    if !found.is_empty() {
        ui.add_space(8.0);
        status_banner(ui, issues);
    }
    if !section(ws, ui, "Checks") {
        return;
    }
    let p = &mut ws.settings.print;
    let limits_open = ws.print.limits_open;
    let toggled = card(ui, |ui| {
        let support_text = if support < 1.0 { crate::i18n::tr_s("None") } else { format!("{:.1} cm²", support / 100.0) };
        if check_row(ui, Some(theme::c(0xe23a30)), "Needs Support", &support_text, support >= 1.0, Some(p.overhangs)) {
            p.overhangs = !p.overhangs;
        }
        let bridge_text = match long {
            0 if longest > 0.0 => crate::i18n::tr_s(format!("OK, longest {:.0} mm", longest)),
            0 => crate::i18n::tr_s("None"),
            n => crate::i18n::tr_s(format!("{n} over {:.0} mm", lim.bridge)),
        };
        if check_row(ui, Some(theme::c(0xdc3cd2)), "Long Bridges", &bridge_text, long > 0, Some(p.bridges)) {
            p.bridges = !p.bridges;
        }
        let islands_text = if islands == 0 { crate::i18n::tr_s("None") } else { format!("{islands}") };
        if check_row(ui, Some(theme::c(0xff463c)), "Starts in Mid-Air", &islands_text, islands > 0, Some(p.islands)) {
            p.islands = !p.islands;
        }
        let thin_text = if thin == 0 { crate::i18n::tr_s("None") } else { format!("{:.2} mm", thinnest) };
        if check_row(ui, Some(theme::c(0x965aff)), "Thin Walls", &thin_text, thin > 0, Some(p.thin)) {
            p.thin = !p.thin;
        }
        let narrow_text = if narrow == 0 { crate::i18n::tr_s("None") } else { format!("{narrow}") };
        if check_row(ui, Some(theme::c(0x28d2e6)), "Gaps That Close", &narrow_text, narrow > 0, Some(p.gaps)) {
            p.gaps = !p.gaps;
        }
        let clear_text = match (clear.len(), overlaps) {
            (0, _) => crate::i18n::tr_s("None"),
            (n, 0) => crate::i18n::tr_s(format!("{n} under {} mm", trim(lim.gap))),
            (n, o) => crate::i18n::tr_s(format!("{n} ({o} overlap)")),
        };
        if check_row(ui, Some(theme::c(0xff8000)), "Tight Fits", &clear_text, !clear.is_empty(), Some(p.clearances)) {
            p.clearances = !p.clearances;
        }
        let fit_text = if misfits == 0 { crate::i18n::tr_s("Fits") } else { crate::i18n::tr_s(format!("{misfits} too big")) };
        check_row(ui, None, "Plate", &fit_text, misfits > 0, None);
        let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), 26.0), Sense::click());
        if resp.hovered() {
            ui.painter().rect_filled(r, radius(5), Tokens::row_hover());
        }
        ui.painter().text(
            pos2(r.left() + 6.0, r.center().y),
            Align2::LEFT_CENTER,
            crate::i18n::tr_s("Limits"),
            theme::body(12.5),
            Tokens::text(),
        );
        let chev = Rect::from_center_size(pos2(r.right() - 12.0, r.center().y), vec2(9.0, 9.0));
        let icon = if limits_open { crate::icons::Icon::ChevronDown } else { crate::icons::Icon::ChevronRight };
        crate::icons::paint(ui.painter(), chev, icon, Tokens::text_dim());
        if limits_open {
            number(ui, "Overhang", "°", &mut p.overhang, 0.0, 89.0, "overhang");
            number(ui, "Bridge", "mm", &mut p.bridge, 0.0, 500.0, "bridge");
            number(ui, "Thinnest Wall", "mm", &mut p.wall, 0.0, 20.0, "wall");
            number(ui, "Narrowest Gap", "mm", &mut p.gap, 0.0, 5.0, "gap");
            number(ui, "Layer Height", "mm", &mut p.layer, 0.04, 1.0, "layer");
            ui.add_space(3.0);
        }
        resp.clicked()
    });
    if toggled {
        ws.print.limits_open = !ws.print.limits_open;
    }
}

/// The verdict over the checks: green when nothing needs a look, amber with how many do.
fn status_banner(ui: &mut Ui, issues: usize) {
    let w = ui.available_width();
    let (r, _) = ui.allocate_exact_size(vec2(w, 40.0), Sense::hover());
    let (fill, edge, ink, text) = if issues == 0 {
        (theme::c(0x1d3326), theme::c(0x2d5a3d), theme::c(0x4cd07d), crate::i18n::tr_s("Ready to print"))
    } else if issues == 1 {
        (theme::c(0x3a2e1a), theme::c(0x66502a), theme::c(0xffb340), crate::i18n::tr_s("1 thing to check"))
    } else {
        (theme::c(0x3a2e1a), theme::c(0x66502a), theme::c(0xffb340), crate::i18n::tr_s(format!("{issues} things to check")))
    };
    let p = ui.painter();
    p.rect_filled(r, radius(8), fill);
    p.rect_stroke(r, radius(8), Stroke::new(1.0, edge), StrokeKind::Inside);
    let c = pos2(r.left() + 20.0, r.center().y);
    p.circle_filled(c, 9.0, ink);
    if issues == 0 {
        let s = Stroke::new(2.0, fill);
        p.line_segment([c + vec2(-4.0, 0.2), c + vec2(-1.2, 3.0)], s);
        p.line_segment([c + vec2(-1.2, 3.0), c + vec2(4.2, -3.2)], s);
    } else {
        p.text(c, Align2::CENTER_CENTER, "!", theme::strong(13.0), fill);
    }
    p.text(pos2(r.left() + 38.0, r.center().y), Align2::LEFT_CENTER, text, theme::strong(13.0), Tokens::text_strong());
}

fn orient_section(ws: &mut Workspace, ui: &mut Ui) {
    if !section(ws, ui, "Orientation") {
        return;
    }
    let Some(id) = ws.print_selected() else {
        card(ui, |ui| hint(ui, "Select a body to lay it down another way"));
        return;
    };
    let Some(b) = ws.session.doc.body(id) else { return };
    let mesh_key = Arc::as_ptr(&b.mesh) as usize;
    let posed = ws.session.doc.print.has_pose(id);
    let name = b.name.clone();
    card(ui, |ui| {
        let w = ui.available_width();
        let (r, _) = ui.allocate_exact_size(vec2(w, 30.0), Sense::hover());
        let p = ui.painter();
        crate::icons::paint(
            p,
            Rect::from_center_size(pos2(r.left() + 14.0, r.center().y), vec2(14.0, 14.0)),
            crate::icons::Icon::Body,
            Tokens::text_dim(),
        );
        p.text(pos2(r.left() + 30.0, r.center().y), Align2::LEFT_CENTER, name, theme::strong(12.5), Tokens::text_strong());
        let state = if posed { crate::i18n::tr_s("Turned for printing") } else { crate::i18n::tr_s("As modelled") };
        p.text(pos2(r.right() - 8.0, r.center().y), Align2::RIGHT_CENTER, state, theme::body(11.0), Tokens::text_faint());
    });
    ui.add_space(6.0);
    let have = matches!(&ws.print.poses, Some((p, k, _)) if *p == id && *k == mesh_key);
    if !have && button(ui, "Find Best Orientation", true, true) {
        let lim = limits(&ws.settings.print);
        let pm = PMesh::new(&b.mesh, DQuat::IDENTITY);
        // Mirror images of one pose (a symmetric part) read the same in the list: one of each.
        let mut list: Vec<Pose> = Vec::new();
        for p in orient::best_poses(&pm, &lim, 16) {
            let same = |q: &Pose| {
                (q.support_area - p.support_area).abs() < 0.5 && (q.height - p.height).abs() < 0.05 && (q.contact - p.contact).abs() < 0.5
            };
            if !list.iter().any(same) && list.len() < 5 {
                list.push(p);
            }
        }
        ws.print.poses = Some((id, mesh_key, list));
    }
    let mut hovered = None;
    let mut apply = None;
    if let Some((p, k, list)) = &ws.print.poses
        && *p == id
        && *k == mesh_key
    {
        let current = ws.session.doc.print.pose(id);
        for (i, pose) in list.iter().enumerate() {
            let w = ui.available_width();
            let (r, resp) = ui.allocate_exact_size(vec2(w, 40.0), Sense::click());
            let q = orient::quat(pose);
            let on = q.angle_between(current) < 1e-3;
            let pp = ui.painter();
            pp.rect_filled(
                r,
                radius(8),
                if on {
                    theme::c(0x213cb0)
                } else if resp.hovered() {
                    theme::c(0x3a3a3c)
                } else {
                    theme::c(0x2e2e30)
                },
            );
            if !on {
                pp.rect_stroke(r, radius(8), Stroke::new(1.0, theme::c(0x39393b)), StrokeKind::Inside);
            }
            let what = if pose.support_area < 1.0 {
                crate::i18n::tr_s("No support")
            } else {
                crate::i18n::tr_s(format!("{:.1} cm² support", pose.support_area / 100.0))
            };
            pp.text(
                pos2(r.left() + 12.0, r.top() + 13.0),
                Align2::LEFT_CENTER,
                format!("{}. {what}", i + 1),
                theme::body(12.5),
                Tokens::text_strong(),
            );
            let fits = if pose.fits { String::new() } else { format!(" · {}", crate::i18n::tr_s("too big")) };
            pp.text(
                pos2(r.left() + 12.0, r.top() + 28.0),
                Align2::LEFT_CENTER,
                format!("{}{fits}", crate::i18n::tr_s(format!("height {:.0} mm · on plate {:.1} cm²", pose.height, pose.contact / 100.0))),
                theme::body(11.0),
                Tokens::text_dim(),
            );
            ui.add_space(3.0);
            if resp.hovered() {
                hovered = Some((id, q));
            }
            if resp.clicked() {
                apply = Some(pose.down);
            }
        }
    }
    ws.print.hover_pose = hovered;
    if let Some(d) = apply {
        let _ = ws.run("print_pose", json!({ "items": [id.0], "down": [d.x, d.y, d.z] }));
    }
    if button(ui, if ws.print.lay_on_face { "Click a Face…" } else { "Lay on Face" }, false, true) {
        ws.print.lay_on_face = !ws.print.lay_on_face;
    }
    if posed && button(ui, "As Modelled", false, true) {
        let _ = ws.run("print_pose", json!({ "items": [id.0], "reset": true }));
    }
}

fn fixes_section(ws: &mut Workspace, ui: &mut Ui) {
    if !section(ws, ui, "Fixes") {
        return;
    }
    let sel = ws.print_selected().filter(|id| ws.session.doc.body(*id).is_some_and(|b| !b.is_mesh()));
    match sel {
        Some(id) => {
            let holes = ws.side_hole_count(id);
            let label = match holes {
                0 => crate::i18n::tr_s("No Holes on Their Side"),
                1 => crate::i18n::tr_s("Teardrop 1 Hole"),
                n => crate::i18n::tr_s(format!("Teardrop {n} Holes")),
            };
            if button(ui, &label, false, holes > 0) {
                let _ = ws.run("print_teardrop", json!({ "body": id.0, "all": true }));
            }
            if button(ui, "Chamfer the Base (Elephant's Foot)", false, true) {
                let _ = ws.run("print_base_chamfer", json!({ "body": id.0, "distance": 0.4 }));
            }
        }
        None => {
            card(ui, |ui| hint(ui, "Select a body for its fixes"));
            ui.add_space(6.0);
        }
    }
    if button(ui, "Make a Fit Test", false, true) {
        let _ = ws.run("print_fit_test", json!({}));
    }
}

fn colours_section(ws: &mut Workspace, ui: &mut Ui) {
    let mut used: Vec<[f32; 3]> = Vec::new();
    for b in &ws.session.doc.bodies {
        let own = b.appearance.as_ref().map(|a| a.color);
        for c in own.into_iter().chain(b.face_colors.iter().map(|f| f.1)) {
            if !used.iter().any(|u| spools::delta_e(*u, c) < 0.3) {
                used.push(c);
            }
        }
    }
    if used.is_empty() {
        return;
    }
    if !section(ws, ui, "Colors") {
        return;
    }
    let mut off = 0;
    card(ui, |ui| {
        for c in used.iter().take(16) {
            let (sp, d) = spools::nearest(*c);
            let w = ui.available_width();
            let (r, _) = ui.allocate_exact_size(vec2(w, 24.0), Sense::hover());
            let p = ui.painter();
            p.circle_filled(pos2(r.left() + 13.0, r.center().y), 7.0, swatch_of(*c));
            let exact = d <= spools::EXACT;
            let near = d <= spools::SLIGHTLY_OFF;
            if near && !exact {
                off += 1;
                p.text(pos2(r.left() + 24.0, r.center().y), Align2::LEFT_CENTER, "→", theme::body(12.0), Tokens::text_dim());
                p.circle_filled(pos2(r.left() + 41.0, r.center().y), 7.0, swatch_of(sp.color()));
            }
            let label = if exact {
                sp.label()
            } else if near {
                format!("{} ({:.0} ΔE)", sp.label(), d)
            } else {
                crate::i18n::tr_s("Custom color")
            };
            p.text(
                pos2(r.left() + if near && !exact { 54.0 } else { 26.0 }, r.center().y),
                Align2::LEFT_CENTER,
                theme::elide(p, &label, theme::body(12.0), w - 60.0),
                theme::body(12.0),
                if exact { Tokens::text() } else { Tokens::text_dim() },
            );
        }
    });
    ui.add_space(6.0);
    if off > 0 && button(ui, "Snap to Spool Colors", false, true) {
        let items: Vec<u64> = ws.session.doc.bodies.iter().map(|b| b.id.0).collect();
        let _ = ws.run("print_snap_colors", json!({ "items": items }));
    }
}

fn estimate_section(ws: &mut Workspace, ui: &mut Ui) {
    let scene = ws.print_scene();
    let found = ws.print_findings(&scene);
    if found.is_empty() {
        return;
    }
    if !section(ws, ui, "Estimate") {
        return;
    }
    let lim = limits(&ws.settings.print);
    let pp = &ws.settings.print;
    let (mut g, mut m, mut cost, mut min) = (0.0, 0.0, 0.0, 0.0);
    for (_, f) in &found {
        let e = analysis::estimate(f, &lim, pp.density, pp.price, pp.infill, 2.0);
        g += e.grams;
        m += e.meters;
        cost += e.cost;
        min += e.minutes;
    }
    let time =
        if min >= 60.0 { format!("{}h {:02}m", (min / 60.0).floor(), (min % 60.0).round()) } else { format!("{:.0}m", min.max(1.0)) };
    // Three figures side by side, then what they're worked out from.
    let w = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(w, 62.0), Sense::hover());
    let tile = (w - 12.0) / 3.0;
    let at = |k: f32| Rect::from_min_size(pos2(row.left() + k * (tile + 6.0), row.top()), vec2(tile, row.height()));
    stat(ui, at(0.0), "Filament", &format!("{g:.0} g"), &format!("{m:.1} m"));
    stat(ui, at(1.0), "Cost", &format!("{cost:.2}"), &pp.material);
    stat(ui, at(2.0), "Time (rough)", &format!("≈ {time}"), "");
    ui.add_space(6.0);
    let menu_open = ws.print.menu.is_some_and(|m| m.0 == PrintMenu::Material);
    let material = ws.settings.print.material.clone();
    let clicked = card(ui, |ui| {
        let w = ui.available_width();
        let (r, resp) = ui.allocate_exact_size(vec2(w, 26.0), Sense::click());
        let p = ui.painter();
        if resp.hovered() || menu_open {
            p.rect_filled(r, radius(5), Tokens::row_hover());
        }
        p.text(pos2(r.left() + 6.0, r.center().y), Align2::LEFT_CENTER, crate::i18n::tr_s("Material"), theme::body(12.5), Tokens::text());
        p.text(
            pos2(r.right() - 8.0, r.center().y),
            Align2::RIGHT_CENTER,
            format!("{material} ▾"),
            theme::strong(12.5),
            Tokens::text_strong(),
        );
        let pp = &mut ws.settings.print;
        number(ui, "Price", "/kg", &mut pp.price, 0.0, 10_000.0, "price");
        let mut infill = pp.infill * 100.0;
        if number(ui, "Infill", "%", &mut infill, 0.0, 100.0, "infill") {
            pp.infill = infill / 100.0;
        }
        resp.clicked().then_some(r)
    });
    if let Some(r) = clicked {
        toggle_menu(ws, PrintMenu::Material, r);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_plate_picture_has_its_grid_and_name() {
        let pr = *printers::find("bambu-a1-mini").unwrap();
        let (w, h, px) = plate_picture(&pr, true);
        assert_eq!((w, h), (540, 540));
        assert_eq!(px.len(), (w * h * 4) as usize);
        // Lettering near the front, lighter than the sheet around it (when the font is there).
        if shapecraft_doc::text::available() {
            let row = h - (pr.size[0] / 20.0 * 1.5 * PLATE_PX) as u32;
            let bright = (0..w).map(|x| px[((row * w + x) * 4) as usize]).max().unwrap();
            assert!(bright > 100, "{bright}");
        }
    }

    #[test]
    fn even_odd_fill_keeps_holes() {
        let (w, h) = (20u32, 20u32);
        let mut px = vec![0u8; (w * h * 4) as usize];
        let outer = vec![(2.0, 2.0), (18.0, 2.0), (18.0, 18.0), (2.0, 18.0)];
        let inner = vec![(8.0, 8.0), (12.0, 8.0), (12.0, 12.0), (8.0, 12.0)];
        fill_even_odd(&mut px, w, h, &[outer, inner], [255.0, 255.0, 255.0], 1.0);
        let at = |x: u32, y: u32| px[((y * w + x) * 4) as usize];
        assert_eq!(at(4, 4), 255);
        assert_eq!(at(10, 10), 0);
        assert_eq!(at(0, 0), 0);
    }
}
