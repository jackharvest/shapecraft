//! Which history step made each face and edge of a body, and how it looked then. The kernel numbers faces and edges
//! afresh after every change, so they are traced through a rebuild: after each step, every face and edge of the bodies
//! it changed is matched with the one it was before, whose origin it takes. One that wasn't there before is the step's own.

#![cfg_attr(not(test), expect(dead_code, reason = "the rebuild doesn't trace its steps yet"))]

use std::cell::LazyCell;
use std::collections::hash_map::{DefaultHasher, Entry};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use glam::DVec3;
use shapecraft_doc::{Body, Document, ItemId, Origin, TopoRef};
use shapecraft_kernel::{EdgeCurve, Kernel, Mesh, SubShape};

use crate::refs::{look_in, rel_in};

/// The most faces, and the most edges, of a body that is traced.
const MAX_TRACED: u32 = 5000;

/// How far apart two centers in "the same place" can be (millimeters), and two sizes, for each millimeter and one more.
const SAME: f64 = 1e-5;

/// How far off a shared line, circle, plane or tube can be (millimeters).
const ON: f64 = 1e-4;

/// The least two boxes share along an axis when they overlap there (millimeters): display triangles aren't exact.
const OVERLAP: f64 = 1e-3;

/// The faces and edges of every body and where they come from.
#[derive(Clone, Default)]
pub(crate) struct Origins {
    bodies: BTreeMap<ItemId, Traced>,
}

/// A body's faces and edges, by number.
#[derive(Clone)]
struct Traced {
    /// The body's mesh when it was traced: every change makes a new one.
    mesh: Arc<Mesh>,
    faces: Arc<[Sub]>,
    edges: Arc<[Sub]>,
}

/// A face or edge and its origin.
struct Sub {
    form: Form,
    origin: Arc<Origin>,
}

/// A face or edge as it is now.
struct Form {
    look: TopoRef,
    on: On,
    /// The two faces beside an edge, lower number first.
    sides: Option<[u32; 2]>,
    /// Its display triangles or polyline, hashed: one with the same hash looks the same.
    print: Option<u64>,
}

/// What a face or edge lies on, which stays when it's trimmed or grown, and how far it goes there.
#[derive(Clone, Copy)]
enum On {
    Line,
    /// `reach`: from the middle of an arc to its ends.
    Round {
        center: DVec3,
        radius: f64,
        mid: DVec3,
        reach: f64,
    },
    Flat(Extent),
    Tube {
        origin: DVec3,
        radius: f64,
        extent: Extent,
    },
    Other,
}

/// The box around a face.
#[derive(Clone, Copy)]
struct Extent {
    lo: DVec3,
    hi: DVec3,
}

impl Extent {
    /// Whether the boxes touch, and along how many axes they share more than that.
    fn shared(&self, other: &Extent) -> Option<usize> {
        let over = (self.hi.min(other.hi) - self.lo.max(other.lo)).to_array();
        over.iter().all(|x| *x >= -OVERLAP).then(|| over.iter().filter(|x| **x > OVERLAP).count())
    }
}

impl Origins {
    /// `None` when `body` isn't traced as it is now (its mesh isn't the one traced).
    pub fn of(&self, body: &Body, edge: bool, index: u32) -> Option<&Origin> {
        let traced = self.traced(body)?;
        let subs = if edge { &traced.edges } else { &traced.faces };
        let at = subs.binary_search_by_key(&index, |s| s.form.look.index).ok()?;
        subs.get(at).map(|s| s.origin.as_ref()).filter(|o| o.usable())
    }

    pub fn knows(&self, body: &Body) -> bool {
        self.traced(body).is_some()
    }

    fn traced(&self, body: &Body) -> Option<&Traced> {
        self.bodies.get(&body.id).filter(|t| Arc::ptr_eq(&t.mesh, &body.mesh))
    }

    /// Origins after step `number` turned the bodies traced in `self` into `bodies`.
    pub fn after(&self, kernel: &dyn Kernel, bodies: &[Body], number: u32) -> Origins {
        let prints = LazyCell::new(|| self.prints());
        let standing: BTreeSet<ItemId> = bodies.iter().filter(|b| self.knows(b)).map(|b| b.id).collect();
        let trace = |b: &Body| match self.traced(b) {
            Some(same) => Some(same.clone()),
            None => self.trace(kernel, b, number, &prints, &standing),
        };
        Origins { bodies: bodies.iter().filter_map(|b| Some((b.id, trace(b)?))).collect() }
    }

    /// Every face and edge by its print; `None` for a print that several have.
    fn prints(&self) -> HashMap<u64, Option<&Form>> {
        let mut out = HashMap::new();
        for sub in self.bodies.values().flat_map(|t| t.faces.iter().chain(t.edges.iter())) {
            match sub.form.print.map(|p| out.entry(p)) {
                Some(Entry::Occupied(mut e)) => _ = e.insert(None),
                Some(Entry::Vacant(e)) => _ = e.insert(Some(&sub.form)),
                None => {}
            }
        }
        out
    }

    /// The faces and edges of a body that step `number` made or changed; it left the bodies `standing` as they were.
    /// `None` when it has too many.
    fn trace(
        &self,
        kernel: &dyn Kernel,
        body: &Body,
        number: u32,
        prints: &HashMap<u64, Option<&Form>>,
        standing: &BTreeSet<ItemId>,
    ) -> Option<Traced> {
        let (faces, edges) = forms(kernel, body, prints)?;
        let (own_faces, own_edges): (&[Sub], &[Sub]) = self.bodies.get(&body.id).map_or((&[], &[]), |t| (&t.faces, &t.edges));
        // The same number for number: moved or turned as a whole (every size stays), or scaled (every place in its box does).
        let whole = |same: fn(&TopoRef, &TopoRef) -> bool| all_same(own_faces, &faces, same) && all_same(own_edges, &edges, same);
        let (from_faces, from_edges) = if whole(alike) || whole(same_rel) {
            (own_faces.iter().map(Some).collect(), own_edges.iter().map(Some).collect())
        } else {
            // A body that stands as it did wasn't cut or joined: what touches it doesn't come from it.
            let others = || self.bodies.iter().filter(|(id, _)| **id != body.id && !standing.contains(id)).map(|(_, t)| t);
            let other_faces = Before::new(others().flat_map(|t| t.faces.iter()));
            let other_edges = Before::new(others().flat_map(|t| t.edges.iter()));
            let (was, from_faces) = match_faces(&faces, own_faces, &other_faces);
            (from_faces, match_edges(&edges, own_edges, &was, &other_edges))
        };
        let born = Birth::new(&faces, &edges, &from_faces, &from_edges, number);
        let subs = |forms: Vec<Form>, from: Vec<Option<&Sub>>| -> Arc<[Sub]> {
            let origins: Vec<Arc<Origin>> =
                forms.iter().zip(from).map(|(f, from)| from.map_or_else(|| Arc::new(born.origin(f)), |s| s.origin.clone())).collect();
            forms.into_iter().zip(origins).map(|(form, origin)| Sub { form, origin }).collect()
        };
        let (faces, edges) = (subs(faces, from_faces), subs(edges, from_edges));
        Some(Traced { mesh: body.mesh.clone(), faces, edges })
    }
}

/// How a body's faces and edges look now. Those with the print of an old one aren't measured again: each question to the
/// kernel goes through the whole shape. `None` when there are too many.
fn forms(kernel: &dyn Kernel, body: &Body, prints: &HashMap<u64, Option<&Form>>) -> Option<(Vec<Form>, Vec<Form>)> {
    let faces = kernel.face_count(&body.shape).ok().filter(|n| *n <= MAX_TRACED)?;
    let edges = kernel.edge_count(&body.shape).ok().filter(|n| *n <= MAX_TRACED)?;
    let bb = kernel.bounds(&body.shape).ok()?;
    let drawn_faces = drawn_faces(&body.mesh);
    let drawn_edges = drawn_edges(&body.mesh);
    let form = |edge: bool, index: u32| {
        let (drawn, sides) = if edge { (None, drawn_edges.get(&index)) } else { (drawn_faces.get(&index), None) };
        let print = drawn.map(|d| d.print).or(sides.map(|s| s.0));
        let sides = sides.and_then(|s| s.1);
        if let Some(Some(old)) = print.and_then(|p| prints.get(&p)) {
            let rel = rel_in(&bb, DVec3::from(old.look.center)).to_array();
            return Some(Form { look: TopoRef { body: body.id, index, rel, ..old.look.clone() }, on: old.on, sides, print });
        }
        let look = look_in(kernel, body, edge, index, &bb)?;
        let on = if edge { edge_on(kernel, body, &look) } else { drawn.map_or(On::Other, |d| face_on(kernel, body, &look, d)) };
        Some(Form { look, on, sides, print })
    };
    Some(((0..faces).filter_map(|i| form(false, i)).collect(), (0..edges).filter_map(|i| form(true, i)).collect()))
}

/// A face's display triangles: their hash, the box around them and one of their corners.
struct Drawn {
    print: u64,
    extent: Extent,
    corner: DVec3,
}

fn drawn_faces(mesh: &Mesh) -> HashMap<u32, Drawn> {
    let mut out: HashMap<u32, (DefaultHasher, Extent, DVec3)> = HashMap::new();
    for (corners, face) in mesh.indices.as_chunks::<3>().0.iter().zip(&mesh.triangle_faces) {
        for p in corners.iter().filter_map(|i| mesh.positions.get(*i as usize)) {
            let at = DVec3::from(p.map(f64::from));
            let (hash, extent, _) = out.entry(*face).or_insert_with(|| {
                let mut hash = DefaultHasher::new();
                false.hash(&mut hash);
                (hash, Extent { lo: at, hi: at }, at)
            });
            p.map(f32::to_bits).hash(hash);
            *extent = Extent { lo: extent.lo.min(at), hi: extent.hi.max(at) };
        }
    }
    out.into_iter().map(|(face, (hash, extent, corner))| (face, Drawn { print: hash.finish(), extent, corner })).collect()
}

/// Each edge's polyline, hashed, and the faces beside it.
fn drawn_edges(mesh: &Mesh) -> HashMap<u32, (u64, Option<[u32; 2]>)> {
    let mut out = HashMap::with_capacity(mesh.edge_ids.len());
    for (k, (edge, line)) in mesh.edge_ids.iter().zip(&mesh.edges).enumerate() {
        let mut hash = DefaultHasher::new();
        true.hash(&mut hash);
        line.iter().for_each(|p| p.map(f32::to_bits).hash(&mut hash));
        let sides = mesh.edge_faces.get(k).map(|[f, g]| [*f.min(g), *f.max(g)]);
        out.entry(*edge).or_insert((hash.finish(), sides));
    }
    out
}

fn edge_on(kernel: &dyn Kernel, body: &Body, look: &TopoRef) -> On {
    if look.kind == "line" {
        return On::Line;
    }
    match kernel.edge_curve(&body.shape, look.index) {
        Ok(EdgeCurve::Circle { center, radius, .. }) => On::Round { center, radius, mid: center, reach: f64::INFINITY },
        Ok(EdgeCurve::Arc { a, mid, b }) => center_of(a, mid, b).map_or(On::Other, |center| On::Round {
            center,
            radius: center.distance(a),
            mid,
            reach: mid.distance(a).max(mid.distance(b)),
        }),
        _ => On::Other,
    }
}

fn face_on(kernel: &dyn Kernel, body: &Body, look: &TopoRef, drawn: &Drawn) -> On {
    match look.kind.as_str() {
        "plane" => On::Flat(drawn.extent),
        "round" => match kernel.axis_of(&body.shape, SubShape::Face(look.index)) {
            Ok(Some(axis)) => {
                let radius = (drawn.corner - axis.origin).reject_from_normalized(axis.dir.normalize_or_zero()).length();
                On::Tube { origin: axis.origin, radius, extent: drawn.extent }
            }
            _ => On::Other,
        },
        _ => On::Other,
    }
}

/// The center of the circle through three points; `None` when they're in line.
fn center_of(a: DVec3, b: DVec3, c: DVec3) -> Option<DVec3> {
    let (u, v) = (b - a, c - a);
    let w = u.cross(v);
    let center = a + (w.cross(u) * v.length_squared() + v.cross(w) * u.length_squared()) / (2.0 * w.length_squared());
    center.is_finite().then_some(center)
}

/// The same kind and size.
fn alike(a: &TopoRef, b: &TopoRef) -> bool {
    a.edge == b.edge && a.kind == b.kind && (a.size - b.size).abs() < SAME * (1.0 + a.size)
}

/// The same kind at the same place in the body's box. Scaling by axis turns lines, circles and round
/// faces into free curves and surfaces.
fn same_rel(old: &TopoRef, now: &TopoRef) -> bool {
    let kind = old.kind == now.kind || matches!(now.kind.as_str(), "curve" | "curved");
    old.edge == now.edge && kind && DVec3::from(old.rel).distance(DVec3::from(now.rel)) < SAME
}

/// As many of them, each the `same` under the same number.
fn all_same(old: &[Sub], now: &[Form], same: fn(&TopoRef, &TopoRef) -> bool) -> bool {
    old.len() == now.len() && old.iter().zip(now).all(|(o, n)| o.form.look.index == n.look.index && same(&o.form.look, &n.look))
}

fn apart(a: &TopoRef, b: &TopoRef) -> f64 {
    DVec3::from(a.center).distance(DVec3::from(b.center))
}

/// Same kind and size at exactly the same place.
pub(crate) fn unmoved(a: &TopoRef, b: &TopoRef) -> bool {
    alike(a, b) && apart(a, b) < SAME
}

/// On the same line, circle, plane or tube, in a place where both are: one is the other trimmed or grown.
fn trimmed(a: &Form, b: &Form) -> bool {
    let (Some(d), Some(e)) = (a.look.dir.map(DVec3::from), b.look.dir.map(DVec3::from)) else { return false };
    if d.dot(e).abs() < 1.0 - 1e-9 {
        return false;
    }
    let between = DVec3::from(b.look.center) - DVec3::from(a.look.center);
    match (&a.on, &b.on) {
        (On::Line, On::Line) => {
            between.reject_from_normalized(d).length() < ON && between.length() < (a.look.size + b.look.size) / 2.0 - OVERLAP
        }
        (On::Round { center, radius, mid, reach }, On::Round { center: c, radius: r, mid: m, reach: h }) => {
            center.distance(*c) < ON && (radius - r).abs() < ON && mid.distance(*m) < reach.max(*h)
        }
        // Sharing an edge isn't enough: a boss's side flush with the board's. (A slanted face's box says less.)
        (On::Flat(x), On::Flat(y)) => {
            let least = if d.abs().max_element() > 1.0 - 1e-6 { 2 } else { 0 };
            d.dot(e) > 0.0 && between.dot(d).abs() < ON && x.shared(y).is_some_and(|n| n >= least)
        }
        (On::Tube { origin, radius, extent }, On::Tube { origin: o, radius: r, extent: x }) => {
            (*o - *origin).reject_from_normalized(d).length() < ON
                && (radius - r).abs() < OVERLAP + 1e-6 * radius
                && extent.shared(x).is_some()
        }
        _ => false,
    }
}

/// The nearest of `subs` to `form`, by their centers.
fn nearest<'a>(subs: impl Iterator<Item = (usize, &'a Sub)>, form: &Form) -> Option<usize> {
    subs.map(|(i, s)| (i, apart(&s.form.look, &form.look))).min_by(|a, b| a.1.total_cmp(&b.1)).map(|(i, _)| i)
}

/// Faces or edges before the step, to be found by the place they're in.
struct Before<'a> {
    subs: Vec<&'a Sub>,
    /// By the cell their center is in.
    cells: HashMap<[i64; 3], Vec<usize>>,
}

impl<'a> Before<'a> {
    fn new(subs: impl Iterator<Item = &'a Sub>) -> Self {
        let subs: Vec<&Sub> = subs.collect();
        let mut cells: HashMap<[i64; 3], Vec<usize>> = HashMap::with_capacity(subs.len());
        for (i, s) in subs.iter().enumerate() {
            cells.entry(cell(DVec3::from(s.form.look.center))).or_default().push(i);
        }
        Self { subs, cells }
    }

    /// The one `form` was: in the same place, else trimmed or grown.
    fn find(&self, form: &Form) -> Option<usize> {
        self.unmoved(form)
            .or_else(|| nearest(self.subs.iter().enumerate().filter(|(_, s)| trimmed(&s.form, form)).map(|(i, s)| (i, *s)), form))
    }

    fn unmoved(&self, form: &Form) -> Option<usize> {
        let center = DVec3::from(form.look.center);
        // (A center by the wall of its cell can have its match in the next one.)
        let (lo, hi) = (cell(center - SAME), cell(center + SAME));
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let here = self.cells.get(&[x, y, z]).into_iter().flatten();
                    let same = here.copied().find(|i| self.subs.get(*i).is_some_and(|s| unmoved(&s.form.look, &form.look)));
                    if same.is_some() {
                        return same;
                    }
                }
            }
        }
        None
    }

    fn get(&self, form: &Form) -> Option<&'a Sub> {
        self.find(form).and_then(|i| self.subs.get(i)).copied()
    }
}

/// The cell of a grid much coarser than [`SAME`] that a point is in.
fn cell(p: DVec3) -> [i64; 3] {
    (p * 1e3).floor().to_array().map(|v| v as i64)
}

/// The old faces that a body's new ones were: the numbers of its own (new to old), and for each new face the one whose
/// origin it takes.
fn match_faces<'a>(faces: &[Form], own: &'a [Sub], others: &Before<'a>) -> (BTreeMap<u32, u32>, Vec<Option<&'a Sub>>) {
    let before = Before::new(own.iter());
    let mut was: Vec<Option<usize>> = faces.iter().map(|f| before.find(f)).collect();
    let mut used: BTreeSet<usize> = was.iter().flatten().copied().collect();
    let mut from = Vec::with_capacity(faces.len());
    for (face, was) in faces.iter().zip(&mut was) {
        let elsewhere = if was.is_none() { others.get(face) } else { None };
        if was.is_none() && elsewhere.is_none() {
            // Pushed along: one that looks the same way and isn't there any more.
            let gone = own.iter().enumerate().filter(|(i, o)| !used.contains(i) && same_way(&o.form.look, &face.look));
            *was = nearest(gone, face);
            used.extend(*was);
        }
        from.push(was.and_then(|i| own.get(i)).or(elsewhere));
    }
    let numbers = faces.iter().zip(&was).filter_map(|(f, w)| Some((f.look.index, own.get((*w)?)?.form.look.index))).collect();
    (numbers, from)
}

/// The same kind and direction.
fn same_way(a: &TopoRef, b: &TopoRef) -> bool {
    a.kind == b.kind
        && match (a.dir, b.dir) {
            (Some(x), Some(y)) => {
                let dot = DVec3::from(x).dot(DVec3::from(y));
                // A flat face's normal says which side it faces; an axis runs either way.
                (if a.kind == "plane" { dot } else { dot.abs() }) > 1.0 - 1e-6
            }
            (x, y) => x.is_none() && y.is_none(),
        }
}

/// The old edge that each of a body's new ones was; `faces`: the numbers of its faces, new to old.
fn match_edges<'a>(edges: &[Form], own: &'a [Sub], faces: &BTreeMap<u32, u32>, others: &Before<'a>) -> Vec<Option<&'a Sub>> {
    let before = Before::new(own.iter());
    let was: Vec<Option<usize>> = edges.iter().map(|e| before.find(e)).collect();
    let mut used: BTreeSet<usize> = was.iter().flatten().copied().collect();
    let mut between: HashMap<[u32; 2], Vec<(usize, &Sub)>> = HashMap::new();
    for (i, o) in own.iter().enumerate() {
        if let Some(sides) = o.form.sides {
            between.entry(sides).or_default().push((i, o));
        }
    }
    let old_face = |f: u32| if f == u32::MAX { Some(f) } else { faces.get(&f).copied() };
    let old_sides = |[f, g]: [u32; 2]| {
        let (f, g) = (old_face(f)?, old_face(g)?);
        Some([f.min(g), f.max(g)])
    };
    let mut find = |edge: &Form, was: Option<usize>| {
        // Between the same two faces as one that isn't there any more.
        let was = was.or_else(|| {
            let there = between.get(&old_sides(edge.sides?)?)?;
            let found = nearest(there.iter().filter(|(i, _)| !used.contains(i)).copied(), edge);
            used.extend(found);
            found
        });
        was.and_then(|i| own.get(i)).or_else(|| others.get(edge))
    };
    edges.iter().zip(was).map(|(e, was)| find(e, was)).collect()
}

/// What the faces and edges that a step made in a body have in common.
struct Birth {
    step: u32,
    /// The box around their centers.
    lo: DVec3,
    hi: DVec3,
    /// The directions of the body's faces.
    dirs: HashMap<u32, [f64; 3]>,
}

impl Birth {
    fn new(faces: &[Form], edges: &[Form], from_faces: &[Option<&Sub>], from_edges: &[Option<&Sub>], step: u32) -> Self {
        let made = faces.iter().zip(from_faces).chain(edges.iter().zip(from_edges)).filter(|(_, from)| from.is_none());
        let centers = made.map(|(f, _)| DVec3::from(f.look.center));
        let (lo, hi) = centers.fold((DVec3::MAX, DVec3::MIN), |(lo, hi), c| (lo.min(c), hi.max(c)));
        Self { step, lo, hi, dirs: faces.iter().filter_map(|f| Some((f.look.index, f.look.dir?))).collect() }
    }

    fn origin(&self, form: &Form) -> Origin {
        let [f, g] = form.sides.unwrap_or([u32::MAX; 2]).map(|f| self.dirs.get(&f).copied().unwrap_or_default());
        // (Along an axis where all of them are level, the kernel's rounding is no place.)
        let rel = (DVec3::from(form.look.center) - self.lo) / (self.hi - self.lo).max(DVec3::splat(SAME));
        Origin { step: self.step, kind: form.look.kind.clone(), dirs: [form.look.dir.unwrap_or_default(), f, g], rel: rel.to_array() }
    }
}

/// How unlike two were at birth; `None` when they can't be the same one.
pub(crate) fn unlike_born(a: &Origin, b: &Origin) -> Option<f64> {
    // Within 45°: an edit upstream can have turned it a little, while its siblings mostly are further off.
    const NEAR: f64 = 0.7;
    if !a.usable() || !b.usable() {
        return None;
    }
    let along = |x: [f64; 3], y: [f64; 3]| {
        let (x, y) = (DVec3::from(x).normalize_or_zero(), DVec3::from(y).normalize_or_zero());
        if x == DVec3::ZERO && y == DVec3::ZERO { 1.0 } else { x.dot(y) }
    };
    let ([own_a, f, g], [own_b, h, k]) = (a.dirs, b.dirs);
    // A flat face's normal says which side it faces; lines and axes run either way.
    let own = along(own_a, own_b);
    let own = if a.kind == "plane" { own } else { own.abs() };
    let sides = [[along(f, h), along(g, k)], [along(f, k), along(g, h)]];
    let sides = sides.iter().filter(|s| s.iter().all(|d| *d >= NEAR)).map(|s| s[0] + s[1]).max_by(f64::total_cmp)?;
    let kind = if a.kind == b.kind { 0.0 } else { 1.0 };
    (own >= NEAR).then(|| 5.0 * (3.0 - own - sides) + kind + DVec3::from(a.rel).distance(DVec3::from(b.rel)))
}

/// Gives every step without a number one that no step and no record names.
pub(crate) fn number_steps(doc: &mut Document) {
    let steps = || doc.history.iter().chain(&doc.future);
    let refs = steps().flat_map(|h| &h.entries).flat_map(|e| &e.refs);
    let origins = refs.flat_map(|r| std::iter::once(r).chain(r.sides.iter().flat_map(|s| &s.faces))).filter_map(|r| r.origin.as_ref());
    let named: BTreeSet<u32> = steps().filter_map(|h| h.number).chain(origins.map(|o| o.step)).collect();
    // After the highest one; a damaged file can name the very last number, then those left out.
    let last = named.last().copied().unwrap_or(0);
    let mut free = (last.saturating_add(1)..=u32::MAX).chain(1..last).filter(|n| !named.contains(n));
    for step in doc.history.iter_mut().chain(&mut doc.future).filter(|h| h.number.is_none()) {
        step.number = free.next();
    }
}
