//! Which history step made each face and edge of a body, and how it looked then. The kernel numbers faces and edges
//! afresh after every change, so they are traced step by step: after each one, every face and edge of the bodies
//! it changed is matched with the one it was before, whose origin it takes. One that wasn't there before is the step's own.

use std::cell::LazyCell;
use std::collections::hash_map::{DefaultHasher, Entry};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use glam::DVec3;
use shapecraft_doc::{Body, Document, HistoryStep, ItemId, Origin, TopoRef, Twins};
use shapecraft_kernel::{EdgeCurve, Kernel, Mesh, SubShape};

use crate::Session;
use crate::history::{Replayed, replay_root};
use crate::paint;
use crate::refs::{look_in, record_origins, rel_in};

/// The most faces, and the most edges, of a body that is traced.
const MAX_TRACED: u32 = 5000;

/// How far apart two centers in "the same place" can be (millimeters), and two sizes, for each millimeter and one more.
const SAME: f64 = 1e-5;

/// How far off a shared line, circle, plane or tube can be (millimeters).
const ON: f64 = 1e-4;

/// The least two boxes share along an axis when they overlap there (millimeters): display triangles aren't exact.
const OVERLAP: f64 = 1e-3;

/// The most pairs of new and old ones that are looked at to tell which belong together: a bound for a damaged file.
const MAX_PAIRS: usize = 100_000_000;

/// The faces and edges of every body and where they come from.
#[derive(Clone, Default)]
pub(crate) struct Origins {
    bodies: BTreeMap<ItemId, Traced>,
    /// The meshes of those with too many to trace.
    skipped: BTreeMap<ItemId, Arc<Mesh>>,
    /// What each step made, by its number, also what later steps took away.
    births: BTreeMap<u32, Arc<[Born]>>,
}

/// A face or edge when its step made it.
pub(crate) struct Born {
    body: ItemId,
    edge: bool,
    center: DVec3,
    pub origin: Arc<Origin>,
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

/// The box around a face, or around the centers of several.
#[derive(Clone, Copy)]
struct Extent {
    lo: DVec3,
    hi: DVec3,
}

impl Extent {
    fn around(points: impl Iterator<Item = DVec3>) -> Self {
        let (lo, hi) = points.fold((DVec3::MAX, DVec3::MIN), |(lo, hi), p| (lo.min(p), hi.max(p)));
        Self { lo, hi }
    }

    /// Where `p` is in it (0–1 each way). Along an axis where it's flat, the kernel's rounding is no place.
    fn rel(&self, p: DVec3) -> DVec3 {
        (p - self.lo) / (self.hi - self.lo).max(DVec3::splat(SAME))
    }

    /// Whether `other` lies in it.
    fn holds(&self, other: &Extent) -> bool {
        (self.lo - other.lo).max(other.hi - self.hi).max_element() <= OVERLAP
    }

    /// Whether the boxes touch, and along how many axes they share more than that.
    fn shared(&self, other: &Extent) -> Option<usize> {
        let over = (self.hi.min(other.hi) - self.lo.max(other.lo)).to_array();
        over.iter().all(|x| *x >= -OVERLAP).then(|| over.iter().filter(|x| **x > OVERLAP).count())
    }
}

impl Traced {
    fn subs(&self, edge: bool) -> &[Sub] {
        if edge { &self.edges } else { &self.faces }
    }

    fn sub(&self, edge: bool, index: u32) -> Option<&Sub> {
        let subs = self.subs(edge);
        subs.get(subs.binary_search_by_key(&index, |s| s.form.look.index).ok()?)
    }

    fn origin(&self, edge: bool, index: u32) -> Option<&Origin> {
        self.sub(edge, index).map(|s| s.origin.as_ref()).filter(|o| o.usable())
    }

    fn look(&self, edge: bool, index: u32) -> Option<TopoRef> {
        let look = self.sub(edge, index)?.form.look.clone();
        Some(TopoRef { origin: self.origin(edge, index).cloned().map(Box::new), ..look })
    }
}

impl Origins {
    /// `None` when `body` isn't traced as it is now (its mesh isn't the one traced).
    #[cfg(test)]
    pub fn of(&self, body: &Body, edge: bool, index: u32) -> Option<&Origin> {
        self.traced(body)?.origin(edge, index)
    }

    /// How a face or edge looks now, with its origin; `None` when `body` isn't traced as it is now.
    pub fn look(&self, body: &Body, edge: bool, index: u32) -> Option<TopoRef> {
        self.traced(body)?.look(edge, index)
    }

    /// Every face or edge of `body` as it looks now, with its origin.
    pub fn looks<'a>(&'a self, body: &Body, edge: bool) -> Option<impl Iterator<Item = (&'a TopoRef, &'a Origin)> + Clone> {
        Some(self.traced(body)?.subs(edge).iter().map(|s| (&s.form.look, s.origin.as_ref())))
    }

    pub fn knows(&self, body: &Body) -> bool {
        self.traced(body).is_some()
    }

    /// Whether these are the origins in `bodies`.
    fn fits(&self, bodies: &[Body]) -> bool {
        let skips = |b: &Body| self.skipped.get(&b.id).is_some_and(|m| Arc::ptr_eq(m, &b.mesh));
        self.bodies.len() + self.skipped.len() == bodies.len() && bodies.iter().all(|b| self.knows(b) || skips(b))
    }

    /// How face or edge `index` of a body looked when it was traced, with its origin.
    pub fn last_look(&self, body: ItemId, edge: bool, index: u32) -> Option<TopoRef> {
        self.bodies.get(&body)?.look(edge, index)
    }

    /// The faces or edges that `origin`'s step made and that could be the one with this origin: those of `body`, if it made
    /// any there (they are placed among each other).
    pub fn births<'a>(&'a self, body: ItemId, edge: bool, origin: &'a Origin) -> impl Iterator<Item = &'a Born> {
        let made = self.births.get(&origin.step).map_or(&[][..], |b| b);
        let own = made.iter().any(|b| b.body == body && b.edge == edge);
        made.iter().filter(move |b| b.edge == edge && (!own || b.body == body) && unlike_born(origin, &b.origin).is_some())
    }

    /// The others that could be taken for the one with this origin.
    pub fn twins(&self, body: ItemId, edge: bool, origin: &Origin) -> Option<Twins> {
        let births: Vec<&Born> = self.births(body, edge, origin).collect();
        let own = births.iter().position(|b| *b.origin == *origin)?;
        let center = births.get(own)?.center;
        let others = births.iter().enumerate().filter(|(i, _)| *i != own);
        let gap = others.map(|(_, b)| b.center.distance(center)).min_by(f64::total_cmp).unwrap_or(0.0);
        Some(Twins { count: u32::try_from(births.len()).ok()?, gap })
    }

    /// Whether `body` has the same triangles here as in `other`; false when either doesn't have it.
    pub fn stands(&self, other: &Origins, body: ItemId) -> bool {
        self.bodies.get(&body).zip(other.bodies.get(&body)).is_some_and(|(a, b)| Arc::ptr_eq(&a.mesh, &b.mesh))
    }

    /// Whether the body was traced.
    pub fn has(&self, body: ItemId) -> bool {
        self.bodies.contains_key(&body)
    }

    /// Every traced face: its body and number, its origin and its middle.
    pub fn faces(&self) -> impl Iterator<Item = (ItemId, u32, &Arc<Origin>, DVec3)> {
        self.bodies.iter().flat_map(|(id, t)| t.faces.iter().map(|s| (*id, s.form.look.index, &s.origin, DVec3::from(s.form.look.center))))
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
        let mut after = Origins { births: self.births.clone(), ..Origins::default() };
        for b in bodies {
            match trace(b) {
                Some(traced) => _ = after.bodies.insert(b.id, traced),
                None => _ = after.skipped.insert(b.id, b.mesh.clone()),
            }
        }
        let born = |body: ItemId, edge: bool, s: &Sub| Born { body, edge, center: s.form.look.center.into(), origin: s.origin.clone() };
        let made = after.bodies.iter().flat_map(|(id, t)| {
            let subs = t.faces.iter().map(|s| (false, s)).chain(t.edges.iter().map(|s| (true, s)));
            subs.filter(|(_, s)| s.origin.step == number).map(|(edge, s)| born(*id, edge, s))
        });
        let made: Arc<[Born]> = made.collect();
        after.births.insert(number, made);
        after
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
        // The same number for number: moved or turned as a whole, or scaled.
        let whole = same_sizes(own_faces, &faces) && same_sizes(own_edges, &edges);
        let (from_faces, from_edges) = if whole || scaled(own_faces, &faces, own_edges, &edges) {
            (own_faces.iter().map(Some).collect(), own_edges.iter().map(Some).collect())
        } else {
            // A body that stands as it did wasn't cut or joined: what touches it doesn't come from it.
            let others = || self.bodies.iter().filter(|(id, _)| **id != body.id && !standing.contains(id)).map(|(_, t)| t);
            let other_faces = Before::new(others().flat_map(|t| t.faces.iter()));
            let other_edges = Before::new(others().flat_map(|t| t.edges.iter()));
            let faces_beside = Beside { now: beside(edges.iter()), old: beside(own_edges.iter().map(|s| &s.form)) };
            let (was, from_faces) = match_faces(&faces, own_faces, &faces_beside, &other_faces);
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

/// As many of them, each with the same kind and size under the same number.
fn same_sizes(old: &[Sub], now: &[Form]) -> bool {
    old.len() == now.len() && old.iter().zip(now).all(|(o, n)| o.form.look.index == n.look.index && alike(&o.form.look, &n.look))
}

/// As many faces and edges, each edge between the same two faces, and each flat face and straight edge at the same place
/// among all of those. (The center of a round one doesn't stay in its place when it's scaled by axis.)
fn scaled(old_faces: &[Sub], faces: &[Form], old_edges: &[Sub], edges: &[Form]) -> bool {
    if old_faces.len() != faces.len() || old_edges.len() != edges.len() {
        return false;
    }
    let pairs = || old_faces.iter().zip(faces).chain(old_edges.iter().zip(edges)).map(|(o, n)| (&o.form, n));
    // Scaling by axis turns lines, circles and round faces into free curves and surfaces.
    let kind = |o: &TopoRef, n: &TopoRef| o.kind == n.kind || matches!(n.kind.as_str(), "curve" | "curved");
    if !pairs().all(|(o, n)| o.look.index == n.look.index && o.sides == n.sides && kind(&o.look, &n.look)) {
        return false;
    }
    let centers = || {
        let straight = pairs().filter(|(o, _)| matches!(o.look.kind.as_str(), "plane" | "line"));
        straight.map(|(o, n)| (DVec3::from(o.look.center), DVec3::from(n.look.center)))
    };
    let (from, to) = (Extent::around(centers().map(|c| c.0)), Extent::around(centers().map(|c| c.1)));
    let size = to.hi - to.lo;
    centers().all(|(o, n)| (to.lo + from.rel(o) * size).distance(n) < SAME * (1.0 + size.length()))
}

fn apart(a: &TopoRef, b: &TopoRef) -> f64 {
    DVec3::from(a.center).distance(DVec3::from(b.center))
}

/// Same kind and size at exactly the same place.
pub(crate) fn unmoved(a: &TopoRef, b: &TopoRef) -> bool {
    alike(a, b) && apart(a, b) < SAME
}

/// On the same line, circle, plane or tube, in a place where both are: one is the other trimmed or grown. Flat faces look
/// the same way, unless `either_way`.
fn trimmed(a: &Form, b: &Form, either_way: bool) -> bool {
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
            (either_way || d.dot(e) > 0.0) && between.dot(d).abs() < ON && x.shared(y).is_some_and(|n| n >= least)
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
        self.unmoved(form).or_else(|| self.grown(form))
    }

    fn grown(&self, form: &Form) -> Option<usize> {
        nearest(self.subs.iter().enumerate().filter(|(_, s)| trimmed(&s.form, form, false)).map(|(i, s)| (i, *s)), form)
    }

    /// The one of another body that `form` was. `Some(None)`: it was one of several, and there's no telling which.
    fn find_elsewhere(&self, form: &Form) -> Option<Option<&'a Sub>> {
        let get = |i: usize| self.subs.get(i).copied();
        if let Some(same) = self.unmoved(form).and_then(get) {
            return Some(Some(same));
        }
        self.cut_from(form).or_else(|| self.grown(form).and_then(get).map(Some))
    }

    /// The flat face that `form` is a piece of. A cut or a join only takes away from a tool's faces, and the walls it cuts
    /// look the other way than its own.
    fn cut_from(&self, form: &Form) -> Option<Option<&'a Sub>> {
        let On::Flat(piece) = &form.on else { return None };
        let holds = |s: &Sub| matches!(&s.form.on, On::Flat(whole) if whole.holds(piece)) && trimmed(&s.form, form, true);
        let wholes: Vec<(f64, &Sub)> = self.subs.iter().filter(|s| holds(s)).map(|s| (apart(&s.form.look, &form.look), *s)).collect();
        let (near, from) = *wholes.iter().min_by(|a, b| a.0.total_cmp(&b.0))?;
        let rival = wholes.iter().any(|(d, s)| *d < near + SAME && s.origin != from.origin);
        Some((!rival).then_some(from))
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
}

/// The cell of a grid much coarser than [`SAME`] that a point is in.
fn cell(p: DVec3) -> [i64; 3] {
    (p * 1e3).floor().to_array().map(|v| v as i64)
}

/// The faces that share an edge with each face, by number: in the body as it is, and before the step.
struct Beside {
    now: HashMap<u32, BTreeSet<u32>>,
    old: HashMap<u32, BTreeSet<u32>>,
}

fn beside<'a>(edges: impl Iterator<Item = &'a Form>) -> HashMap<u32, BTreeSet<u32>> {
    let mut out: HashMap<u32, BTreeSet<u32>> = HashMap::new();
    for [f, g] in edges.filter_map(|e| e.sides).filter(|[f, g]| f != g) {
        out.entry(f).or_default().insert(g);
        out.entry(g).or_default().insert(f);
    }
    out
}

/// The old faces that a body's new ones were: the numbers of its own (new to old), and for each new face the one whose
/// origin it takes.
fn match_faces<'a>(faces: &[Form], own: &'a [Sub], beside: &Beside, others: &Before<'a>) -> (BTreeMap<u32, u32>, Vec<Option<&'a Sub>>) {
    let before = Before::new(own.iter());
    let mut was: Vec<Option<usize>> = faces.iter().map(|f| before.find(f)).collect();
    let elsewhere: Vec<Option<Option<&Sub>>> =
        faces.iter().zip(&was).map(|(f, w)| if w.is_none() { others.find_elsewhere(f) } else { None }).collect();
    let numbers = |was: &[Option<usize>]| -> BTreeMap<u32, u32> {
        faces.iter().zip(was).filter_map(|(f, w)| Some((f.look.index, own.get((*w)?)?.form.look.index))).collect()
    };
    // Pushed along: one that looks the same way and isn't there any more, beside the same faces.
    pair_up(
        faces,
        own,
        &mut was,
        |k| elsewhere.get(k).is_some_and(Option::is_none),
        |was| {
            let numbers = numbers(was);
            move |face: &Form, old: &Form| {
                same_way(&old.look, &face.look).then(|| {
                    let (Some(now), Some(old)) = (beside.now.get(&face.look.index), beside.old.get(&old.look.index)) else { return 0 };
                    now.iter().filter_map(|f| numbers.get(f)).filter(|f| old.contains(f)).collect::<BTreeSet<_>>().len()
                })
            }
        },
    );
    let from = was.iter().zip(elsewhere).map(|(w, elsewhere)| w.and_then(|i| own.get(i)).or(elsewhere.flatten())).collect();
    (numbers(&was), from)
}

/// The best match so far for a new or an old one, and how far away the next one is that has as much in common with it.
#[derive(Default)]
struct Best {
    shared: usize,
    at: Option<usize>,
    apart: f64,
    next: f64,
}

impl Best {
    fn offer(&mut self, at: usize, shared: usize, apart: f64) {
        if self.at.is_none() || shared > self.shared {
            *self = Self { shared, at: Some(at), apart, next: f64::INFINITY };
        } else if shared == self.shared && apart < self.apart {
            *self = Self { shared, at: Some(at), apart, next: self.apart };
        } else if shared == self.shared {
            self.next = self.next.min(apart);
        }
    }

    /// The only one, or by far the nearest.
    fn is_clear(&self) -> bool {
        self.apart < self.next / 2.0
    }
}

/// Finds which old one each new one was (`was`) among those that `open` lets through and that nothing was found for yet.
/// `common` makes, from what's known so far, the function that says how much two have in common (`None`: not the same
/// one). Two belong together when each is the other's best match: first those without a rival, as each pair can settle
/// the next ones, then those much nearer than any rival. The numbers of the faces and edges play no part.
fn pair_up<C: Fn(&Form, &Form) -> Option<usize>>(
    now: &[Form],
    own: &[Sub],
    was: &mut [Option<usize>],
    open: impl Fn(usize) -> bool,
    common: impl Fn(&[Option<usize>]) -> C,
) {
    let mut looked_at = 0;
    loop {
        let used: BTreeSet<usize> = was.iter().flatten().copied().collect();
        let gone: Vec<(usize, &Sub)> = own.iter().enumerate().filter(|(i, _)| !used.contains(i)).collect();
        let left: Vec<(usize, &Form)> =
            now.iter().enumerate().zip(was.iter()).filter(|((k, _), w)| w.is_none() && open(*k)).map(|(n, _)| n).collect();
        looked_at += gone.len() * left.len();
        if looked_at > MAX_PAIRS {
            return;
        }
        let shared = common(was);
        let (mut of_new, mut of_old): (BTreeMap<usize, Best>, BTreeMap<usize, Best>) = Default::default();
        for (k, new) in &left {
            for (i, old) in &gone {
                if let Some(shared) = shared(new, &old.form) {
                    let apart = apart(&old.form.look, &new.look);
                    of_new.entry(*k).or_default().offer(*i, shared, apart);
                    of_old.entry(*i).or_default().offer(*k, shared, apart);
                }
            }
        }
        // (New, old, and whether neither has a rival.)
        let pairs = of_new.iter().filter_map(|(k, best)| {
            let i = best.at?;
            let back = of_old.get(&i).filter(|b| b.at == Some(*k) && b.is_clear() && best.is_clear())?;
            Some((*k, i, best.next.is_infinite() && back.next.is_infinite()))
        });
        let pairs: Vec<(usize, usize, bool)> = pairs.collect();
        if pairs.is_empty() {
            return;
        }
        let certain = pairs.iter().any(|p| p.2);
        for (k, i, _) in pairs.into_iter().filter(|p| p.2 || !certain) {
            if let Some(slot) = was.get_mut(k) {
                *slot = Some(i);
            }
        }
    }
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
    let mut was: Vec<Option<usize>> = edges.iter().map(|e| before.find(e)).collect();
    let old_face = |f: u32| if f == u32::MAX { Some(f) } else { faces.get(&f).copied() };
    let old_sides = |[f, g]: [u32; 2]| {
        let (f, g) = (old_face(f)?, old_face(g)?);
        Some([f.min(g), f.max(g)])
    };
    // Between the same two faces as one that isn't there any more.
    pair_up(
        edges,
        own,
        &mut was,
        |_| true,
        |_| |edge: &Form, old: &Form| (old.sides.is_some() && edge.sides.and_then(old_sides) == old.sides).then_some(0),
    );
    edges.iter().zip(was).map(|(e, was)| was.and_then(|i| own.get(i)).or_else(|| others.find_elsewhere(e).flatten())).collect()
}

/// What the faces and edges that a step made in a body have in common.
struct Birth {
    step: u32,
    /// The box around their centers.
    extent: Extent,
    /// The directions of the body's faces.
    dirs: HashMap<u32, [f64; 3]>,
}

impl Birth {
    fn new(faces: &[Form], edges: &[Form], from_faces: &[Option<&Sub>], from_edges: &[Option<&Sub>], step: u32) -> Self {
        let made = faces.iter().zip(from_faces).chain(edges.iter().zip(from_edges)).filter(|(_, from)| from.is_none());
        let extent = Extent::around(made.map(|(f, _)| DVec3::from(f.look.center)));
        Self { step, extent, dirs: faces.iter().filter_map(|f| Some((f.look.index, f.look.dir?))).collect() }
    }

    fn origin(&self, form: &Form) -> Origin {
        let [f, g] = form.sides.unwrap_or([u32::MAX; 2]).map(|f| self.dirs.get(&f).copied().unwrap_or_default());
        let rel = self.extent.rel(DVec3::from(form.look.center));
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

/// Gives every step without a number one that no step and no record names. 0 is none, and so is one that an earlier step
/// has too: only a damaged file holds those.
pub(crate) fn number_steps(doc: &mut Document) {
    let mut seen = BTreeSet::from([0]);
    for step in doc.history.iter_mut().chain(&mut doc.future) {
        step.number = step.number.filter(|n| seen.insert(*n));
    }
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

/// Origins after `step` turned the bodies traced in `before` into `bodies`. `None` when there's no telling: the bodies
/// before it weren't traced, it has no number yet, or tracing failed inside.
pub(crate) fn after_step(kernel: &dyn Kernel, before: Option<&Origins>, step: &HistoryStep, bodies: &[Body]) -> Option<Origins> {
    let (before, number) = (before?, step.number.filter(|n| *n > 0)?);
    // (This runs outside the commands, which are guarded themselves.)
    let after = catch_unwind(AssertUnwindSafe(|| before.after(kernel, bodies, number)));
    after.inspect_err(|_| log::error!("the faces and edges of {} couldn't be traced (see crash.log)", step.label)).ok()
}

/// How many of a step's commands picked in the model just before it: only those of a sketch leave the bodies alone.
fn recorded(step: &HistoryStep) -> usize {
    if step.sketch.is_some() { step.entries.len() } else { 1 }
}

fn lacks_origin(r: &TopoRef) -> bool {
    !r.origin.as_ref().is_some_and(|o| o.usable()) || r.sides.iter().flat_map(|s| &s.faces).any(lacks_origin)
}

/// The origins in the document as it stands, and the numbers of the steps that made it.
#[derive(Clone, Default)]
pub(crate) struct Live {
    pub origins: Origins,
    steps: Vec<Option<u32>>,
}

impl Live {
    /// `origins` after the last step of `doc`; `None`: not known.
    pub fn new(origins: Option<Origins>, doc: &Document) -> Self {
        origins.map(|origins| Self { origins, steps: numbers(doc) }).unwrap_or_default()
    }

    /// The origins, when these are the ones in `doc`.
    pub fn of(&self, doc: &Document) -> Option<&Origins> {
        (self.steps == numbers(doc) && self.origins.fits(&doc.bodies)).then_some(&self.origins)
    }
}

fn numbers(doc: &Document) -> Vec<Option<u32>> {
    doc.history.iter().map(|h| h.number).collect()
}

#[cfg(test)]
thread_local! {
    /// Makes filling in origins panic.
    pub(crate) static FAIL_INSIDE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// What was worked out to fill in origins.
#[derive(Default)]
pub(crate) struct Fills {
    /// The last History that ran once more for it, until an edit is made: the models are the session's own then.
    pub last: Mutex<Option<Filled>>,
    /// The picks (hashed) that a replay found no origin for: they aren't tried again.
    tried: Mutex<HashSet<u64>>,
}

/// A History without some of its origins, with them, and the models after its steps.
pub(crate) struct Filled {
    /// The settings it ran with, hashed.
    root: u64,
    before: Vec<HistoryStep>,
    after: Vec<HistoryStep>,
    replayed: Arc<Vec<Replayed>>,
}

fn locked<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The picks of a step in the model that have no origin, hashed. One that is suppressed or failed has none: it gets its
/// origins when it runs again.
fn lacking(step: &HistoryStep) -> impl Iterator<Item = u64> + '_ {
    let ran = !step.suppressed && step.error.is_none();
    let refs = step.entries.iter().take(if ran { recorded(step) } else { 0 }).flat_map(|e| &e.refs);
    refs.filter(|r| lacks_origin(r)).map(|r| {
        let mut hash = DefaultHasher::new();
        step.number.hash(&mut hash);
        serde_json::to_string(r).unwrap_or_default().hash(&mut hash);
        hash.finish()
    })
}

impl Session {
    /// Whether the origins in the document are known. Drops those of another one. (While a sketch is edited in the past they
    /// are those at the sketch, not of the bodies shown.)
    pub(crate) fn check_live(&mut self) -> bool {
        let known = if self.editing_past() { self.live.steps == numbers(&self.doc) } else { self.live.of(&self.doc).is_some() };
        if !known {
            self.live = Live::default();
        }
        known
    }

    /// After a command was recorded, when the origins before it were known: its step gets its number and its picks their
    /// origins, its bodies are traced, and what was painted `before` it stays on its faces.
    pub(crate) fn trace_step(&mut self, before: &Document) {
        number_steps(&mut self.doc);
        let Some(step) = self.doc.history.last_mut() else { return };
        fill_step(step, &self.live.origins);
        if self.editing_past() {
            self.live.steps = numbers(&self.doc);
        } else if let Some(step) = self.doc.history.last() {
            let after = after_step(self.kernel.as_ref(), Some(&self.live.origins), step, &self.doc.bodies);
            if let Some(after) = &after {
                let painted = paint::painted(before);
                paint::follow(&mut self.doc, &painted, &self.live.origins, after);
                paint::follow_decals(&mut self.doc.decals, &self.live.origins, after);
            }
            self.live = Live::new(after, &self.doc);
        }
    }

    /// Numbers the steps and records the origin of every pick that has none in the steps from the one at `first` on, before a
    /// change that rebuilds those on another model: after it, what a pick was may be gone.
    pub(crate) fn fill_origins(&mut self, first: usize) {
        let was = (self.doc.history.clone(), self.doc.future.clone(), self.replayed.clone());
        if catch_unwind(AssertUnwindSafe(|| self.fill_from(first))).is_err() {
            log::error!("the origins of the History's picks couldn't be filled in (see crash.log)");
            (self.doc.history, self.doc.future, self.replayed) = was;
        }
    }

    fn fill_from(&mut self, first: usize) {
        #[cfg(test)]
        assert!(!FAIL_INSIDE.get());
        number_steps(&mut self.doc);
        let last = {
            let tried = locked(&self.fills.tried);
            let steps = self.doc.history.iter().enumerate().skip(first);
            steps.filter(|(_, h)| lacking(h).any(|pick| !tried.contains(&pick))).map(|(i, _)| i).next_back()
        };
        let Some(last) = last else { return };
        if self.trace_kept(last) {
            self.note_tried();
            return;
        }
        // No models to read them from: the steps run once more as they are, and each finds its own.
        let fills = self.fills.clone();
        let mut filled = locked(&fills.last);
        let root = replay_root(&self.doc);
        if filled.as_ref().is_none_or(|f| f.root != root || f.before != self.doc.history) {
            let mut fork = self.fork();
            // (What it finds nothing for only counts once it's used.)
            fork.fills = Arc::default();
            let stops = self.kernel.stops();
            let ran = fork.replay(self.doc.history.clone());
            let mut steps = self.doc.history.iter().zip(&fork.doc.history);
            // Stopped halfway, or a step that worked doesn't any more: that isn't the model as it is.
            if ran.is_err() || self.kernel.stops() != stops || steps.any(|(was, now)| was.error.is_none() && now.error.is_some()) {
                return;
            }
            *filled = Some(Filled { root, before: self.doc.history.clone(), after: fork.doc.history, replayed: fork.replayed });
        }
        if let Some(filled) = filled.as_ref() {
            self.doc.history.clone_from(&filled.after);
            self.replayed = filled.replayed.clone();
        }
        self.note_tried();
    }

    /// After an edit: the session keeps the models itself. (A preview that is at it goes on; it doesn't wait for that.)
    pub(crate) fn free_filled(&self) {
        if let Ok(mut last) = self.fills.last.try_lock() {
            *last = None;
        }
    }

    /// Takes note of the picks that have no origin now that all have been looked for.
    pub(crate) fn note_tried(&self) {
        locked(&self.fills.tried).extend(self.doc.history.iter().flat_map(lacking));
    }
}

/// Records the origins that `step` lacks, from those in the model just before it.
pub(crate) fn fill_step(step: &mut HistoryStep, origins: &Origins) {
    let recorded = recorded(step);
    for r in step.entries.iter_mut().take(recorded).flat_map(|e| &mut e.refs) {
        record_origins(r, origins);
    }
}
