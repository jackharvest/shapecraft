//! The History sidebar as observed: a parametric timeline. Each step is a row (feature icon, bold name, chevron);
//! hovering shows a ⋯ button (Insert Breakpoint, Suppress, Rename, Delete), the chevron opens the step's parameters
//! inline, and changing one rebuilds the model. A breakpoint is a grey row the steps after it wait behind; failing
//! steps carry a red ⚠ (observed s14).

use std::collections::{HashMap, HashSet};

use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, channel};
use std::time::{Duration, Instant};

use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use glam::Vec3;
use serde_json::json;
use shapecraft_doc::{HistoryStep, Sketch, format_length};
use shapecraft_engine::history::{self, BREAKPOINT, FieldKind};

use super::Workspace;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens, radius};

/// The step whose parameters are open, and the field being typed into.
#[derive(Default)]
pub struct HistoryUi {
    /// How far the list of steps is scrolled (points), and the most it can be (from the last frame's layout).
    pub scroll: f32,
    pub scroll_max: f32,
    pub open: Option<usize>,
    /// The step whose card opened and the undo depth then: Escape takes it back to that.
    pub open_depth: Option<(usize, usize)>,
    /// A step's row was clicked last, and the canvas not used since.
    pub focused: bool,
    /// The step whose ⋯ menu is open, and where.
    pub menu: Option<(usize, egui::Pos2)>,
    pub editing: Option<(usize, &'static str, String, bool)>,
    /// "Related to Selection": the steps found for a selection at a revision (cached, it replays the history).
    related: Option<(u64, Vec<shapecraft_doc::Pick>, Option<Vec<bool>>)>,
    /// What each step makes or changes, for the history as it was then (`None` when it can't be replayed): found by a
    /// [`Job::Touches`]; selections are then looked up in it.
    touches: Option<(Replayed, Option<Touches>)>,
    /// The revision at which the history was last compared with the one `touches` is for.
    touches_checked: u64,
    /// The one job working on the history on another thread.
    running: Option<Running>,
    /// The models jobs made for the history as it is.
    made: MadeModels,
    /// The step that waits for the model before it, at which content revision, and since when.
    waiting: Option<(usize, u64, Instant)>,
    /// The content revision the models were last made again for, whatever came of it: tried once per revision.
    models_tried: Option<u64>,
    /// The selection whose filter was cleared.
    cleared: Option<Vec<shapecraft_doc::Pick>>,
    /// Merge Modeling Steps' popover under the header: keep sketches, keep variables, and when it opened.
    pub merge: Option<(bool, bool, f64)>,
    /// The step being renamed in place: its index, the text, and whether it still has to take the focus.
    pub renaming: Option<(usize, String, bool)>,
    /// The "Search Steps" text under the header: only steps whose name has it are listed.
    pub search: String,
    /// The breakpoint is being dragged.
    bp_drag: bool,
    /// The step being dragged to another place (or into a group).
    step_drag: Option<usize>,
    /// The Import step whose Shapr3D steps are listed out.
    shapr_open: Option<usize>,
    /// The filter picked from the filter button's menu (Related to Selection also comes on by itself with a selection).
    pub filter: Option<StepFilter>,
    /// The filter button's menu is open here.
    filter_menu: Option<egui::Pos2>,
    /// The step under the pointer, and the frame that saw it: the view shows what that step made.
    pub hovered: Option<(usize, f64)>,
    /// The steps' looks and the content revision each was worked out at, once per step and model. An empty one: the step
    /// has none, or the models it comes from aren't kept.
    pub(crate) looks: std::collections::HashMap<usize, (u64, StepLook)>,
    /// The hovered row that waits for its look, at which content revision, and since when.
    preparing: Option<(usize, u64, Instant)>,
    /// History groups shown open (a new group starts closed).
    pub open_groups: std::collections::BTreeSet<u32>,
    /// The group whose row was clicked (drawn blue; its chevron opens it).
    pub picked_group: Option<u32>,
    /// Steps picked with ⌘/⇧-click, for New Group with Selection.
    pub picked: std::collections::BTreeSet<usize>,
    /// The group whose menu is open, and where.
    group_menu: Option<(u32, egui::Pos2)>,
    /// The group being renamed in place: its id, the text, and whether it still has to take the focus.
    renaming_group: Option<(u32, String, bool)>,
}

/// How a hovered step that took material away is shown (as observed): the faces it made green, what it took a
/// dark see-through ghost. A pattern: its copies green (joined on: only faintly), the bodies it repeated
/// green once it joins, cuts or intersects, and the bodies an Intersect worked on as they were, see-through. A turn
/// made with Rotate Around Axis: what it turned as it was, see-through, and the turned bodies green. A mirror: what it
/// made green, and without a copy what it moved as it was, see-through. An Offset Face: the bodies it changed green, all
/// over, the faces it moved outlined where they were.
#[derive(Clone, Debug, Default)]
pub(crate) struct StepLook {
    pub made: Vec<[glam::DVec3; 3]>,
    pub gone: Vec<[glam::DVec3; 3]>,
    /// Drawn like `made`, much fainter.
    pub faint: Vec<[glam::DVec3; 3]>,
    /// Bodies, or parts of them, as they were before the step, drawn in their grey, see-through.
    pub was: Vec<[glam::DVec3; 3]>,
    /// The edges of the solid a step made, drawn over everything like its faces.
    pub outline: Vec<[glam::DVec3; 2]>,
    /// The plane an Offset Plane step made, as it made it.
    pub plane: Option<shapecraft_doc::ConstructionPlane>,
    /// For each line of `outline`, the ways the surfaces on its two sides look: it is drawn while one of them looks at the
    /// viewer. With none given, always.
    pub beside: Vec<[glam::DVec3; 2]>,
}

impl StepLook {
    /// Nothing the view would draw as the step's own.
    fn is_empty(&self) -> bool {
        self.made.is_empty() && self.gone.is_empty() && self.plane.is_none()
    }
}

pub(in crate::workspace) fn triangles(m: &shapecraft_kernel::Mesh) -> impl Iterator<Item = (usize, [glam::DVec3; 3])> + '_ {
    let at = |i: u32| m.positions.get(i as usize).map(|p| glam::DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2])));
    m.indices.as_chunks::<3>().0.iter().enumerate().filter_map(move |(k, t)| Some((k, [at(t[0])?, at(t[1])?, at(t[2])?])))
}

/// The closest distance from `p` to triangle `t`.
fn to_triangle(p: glam::DVec3, t: &[glam::DVec3; 3]) -> f64 {
    let [a, b, c] = *t;
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let n = ab.cross(ac);
    if n.length_squared() < 1e-24 {
        return a.distance(p).min(b.distance(p)).min(c.distance(p));
    }
    // Inside the triangle seen along its normal: the distance to its plane.
    let inside = [(a, b), (b, c), (c, a)].iter().all(|(u, v)| (*v - *u).cross(p - *u).dot(n) >= 0.0);
    if inside {
        return (ap.dot(n) / n.length()).abs();
    }
    let seg = |u: glam::DVec3, v: glam::DVec3| {
        let d = v - u;
        let s = ((p - u).dot(d) / d.length_squared().max(1e-24)).clamp(0.0, 1.0);
        (u + d * s).distance(p)
    };
    seg(a, b).min(seg(b, c)).min(seg(c, a))
}

type Meshes = [std::sync::Arc<shapecraft_kernel::Mesh>];

fn all_triangles(ms: &Meshes) -> Vec<[glam::DVec3; 3]> {
    ms.iter().flat_map(|m| triangles(m).map(|(_, t)| t)).collect()
}

pub(in crate::workspace) fn all_edges(ms: &Meshes) -> Vec<[glam::DVec3; 2]> {
    let at = |p: &[f32; 3]| glam::DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
    ms.iter().flat_map(|m| m.edges.iter()).flat_map(|e| e.windows(2).map(|w| [at(&w[0]), at(&w[1])])).collect()
}

/// The lines around `faces` and the two faces beside each: a line between two of them comes twice, once for each. A line
/// with the same face on both sides (a round wall's seam) isn't one of them.
pub(in crate::workspace) fn borders<'a>(
    m: &'a shapecraft_kernel::Mesh,
    faces: &'a HashSet<u32>,
) -> impl Iterator<Item = (&'a [[f32; 3]], [u32; 2])> {
    let apart = m.edges.iter().zip(&m.edge_faces).filter(|(_, [f, g])| f != g);
    apart.flat_map(|(l, sides)| sides.iter().filter(|f| faces.contains(f)).map(move |_| (l.as_slice(), *sides)))
}

/// The straight pieces of the lines around `faces`, and for each the ways the surfaces on its two sides look (zero where
/// there is none).
fn face_edges(m: &shapecraft_kernel::Mesh, faces: &HashSet<u32>) -> (Vec<[glam::DVec3; 2]>, Vec<[glam::DVec3; 2]>) {
    let near: HashSet<u32> = borders(m, faces).flat_map(|(_, sides)| sides).collect();
    let mut corners: HashMap<u32, Vec<u32>> = HashMap::new();
    for (f, t) in m.triangle_faces.iter().zip(m.indices.as_chunks::<3>().0).filter(|(f, _)| near.contains(f)) {
        corners.entry(*f).or_default().extend(t);
    }
    let points = |mut own: Vec<u32>| -> Vec<(Vec3, Vec3)> {
        own.sort_unstable();
        own.dedup();
        let point = |i: u32| Some((Vec3::from(*m.positions.get(i as usize)?), Vec3::from(*m.normals.get(i as usize)?)));
        own.into_iter().filter_map(point).collect()
    };
    let points: HashMap<u32, Vec<(Vec3, Vec3)>> = corners.into_iter().map(|(f, own)| (f, points(own))).collect();
    // The way a face looks at each point of a line: as at its own point nearest to that. The triangles can be split at
    // other places along a round edge than the line.
    let ways = |face: u32, line: &[[f32; 3]]| -> Vec<Vec3> {
        let (lo, hi) = line.iter().fold((Vec3::MAX, Vec3::MIN), |(l, h), p| (l.min(Vec3::from(*p)), h.max(Vec3::from(*p))));
        let room = Vec3::splat(lo.distance(hi) * 0.1);
        let (lo, hi) = (lo - room, hi + room);
        let own = points.get(&face).into_iter().flatten().filter(|(p, _)| p.cmpge(lo).all() && p.cmple(hi).all());
        let own: Vec<_> = own.collect();
        let nearest = |p: &[f32; 3]| {
            let far = |q: Vec3| q.distance_squared(Vec3::from(*p));
            own.iter().min_by(|a, b| far(a.0).total_cmp(&far(b.0))).map_or(Vec3::ZERO, |(_, n)| *n)
        };
        line.iter().map(nearest).collect()
    };
    let (mut lines, mut beside) = (Vec::new(), Vec::new());
    for (line, sides) in borders(m, faces) {
        let [one, other] = sides.map(|f| ways(f, line));
        lines.extend(line.windows(2).map(|w| [w[0], w[1]].map(|p| Vec3::from(p).as_dvec3())));
        beside.extend(one.windows(2).zip(other.windows(2)).map(|(a, b)| [a[0] + a[1], b[0] + b[1]].map(|n| n.as_dvec3())));
    }
    (lines, beside)
}

/// An Offset Face: every body it changed green, all of it, and the edges of the faces it moved where they were before
/// it, but for those on the far side of the body from before. `None` for any other step, or when the models aren't kept.
fn offset_look(s: &shapecraft_engine::Session, step: usize) -> Option<StepLook> {
    let h = s.doc.history.get(step).filter(|h| h.kind == "offset_face")?;
    let result = s.step_result(step)?;
    let before = s.model_before(step)?;
    let mut look = StepLook { made: all_triangles(&result), ..Default::default() };
    for (body, faces) in super::offset_face::by_body(super::offset_face::step_faces(h)) {
        if let Some(b) = before.body(body) {
            let (lines, beside) = face_edges(&b.mesh, &faces);
            look.outline.extend(lines);
            look.beside.extend(beside);
        }
    }
    Some(look)
}

/// A turn made with Rotate Around Axis: the turned bodies green, and what turned as it was before, see-through and
/// outlined (none with Copy, which leaves it there). `None` for any other step, or when the models aren't kept.
fn rotate_look(s: &shapecraft_engine::Session, step: usize) -> Option<StepLook> {
    let turned_from = s.step_turned_from(step)?;
    let result = s.step_result(step).filter(|m| !m.is_empty())?;
    let copies = s.doc.history.get(step)?.entries.iter().any(|e| e.params.get("copy").and_then(serde_json::Value::as_bool) == Some(true));
    let was = if copies { Vec::new() } else { turned_from };
    Some(StepLook { made: all_triangles(&result), was: all_triangles(&was), outline: all_edges(&was), ..Default::default() })
}

/// A mirror of bodies or faces: what it made green, and without a copy what it moved as it was before, see-through, both
/// outlined. `None` for any other step, or when the models aren't kept.
fn mirror_look(s: &shapecraft_engine::Session, step: usize) -> Option<StepLook> {
    let m = s.step_mirrored(step)?;
    let mut outline = all_edges(&m.made);
    outline.extend(all_edges(&m.was));
    Some(StepLook { made: all_triangles(&m.made), was: all_triangles(&m.was), outline, ..Default::default() })
}

/// A pattern of bodies (linear or circular), by its Result. New Body: the copies green. Union: the copies faint. Subtract:
/// what they cut away a dark ghost, outlined. Intersect: the bodies worked on, as they were, see-through, the
/// pieces left of them outlined. All but New Body: the bodies repeated green. `None` for any other step, a
/// pattern of faces, or when the models aren't kept.
fn pattern_look(s: &shapecraft_engine::Session, step: usize) -> Option<StepLook> {
    let p = &s.doc.history.get(step)?.entries.iter().find(|e| matches!(e.command.as_str(), "pattern_circular" | "pattern"))?.params;
    let copies = s.step_made(step).filter(|m| !m.is_empty())?;
    let sources = s.step_sources(step)?;
    let merged = p.get("merge").and_then(serde_json::Value::as_bool).unwrap_or(false);
    let result = p.get("result").and_then(serde_json::Value::as_str).unwrap_or(if merged { "union" } else { "new" });
    let mut look = StepLook::default();
    if result == "new" {
        look.made = all_triangles(&copies);
        look.outline = all_edges(&copies);
        return Some(look);
    }
    look.made = all_triangles(&sources);
    look.outline = all_edges(&sources);
    match result {
        "union" => {
            look.faint = all_triangles(&copies);
            look.outline.extend(all_edges(&copies));
        }
        "intersect" => {
            let before = s.step_changed_before(step)?;
            look.was = all_triangles(&before);
            look.outline.extend(all_edges(&before));
            // The pieces left, inside the see-through bodies.
            look.outline.extend(all_edges(&s.step_result(step)?));
        }
        _ => {
            let cut = s.step_removed(step)?;
            look.gone = all_triangles(&cut);
            look.outline.extend(all_edges(&cut));
        }
    }
    Some(look)
}

/// The plane the Offset Plane step at `step` made, as it was right after it. `None` when the models around the step
/// aren't kept, or it made none.
pub(super) fn plane_made(s: &shapecraft_engine::Session, step: usize) -> Option<shapecraft_doc::ConstructionPlane> {
    let steps = &s.doc.history;
    if steps.get(step)?.kind != "offset_plane" {
        return None;
    }
    let before = if step == 0 { None } else { Some(s.model_before(step)?) };
    let after = if step + 1 == steps.len() { s.doc.clone() } else { s.model_before(step + 1)? };
    new_plane(before.as_ref(), after)
}

/// The plane that `after` has and the model `before` the step (`None`: an empty one) hasn't.
pub(super) fn new_plane(
    before: Option<&shapecraft_doc::Document>,
    after: shapecraft_doc::Document,
) -> Option<shapecraft_doc::ConstructionPlane> {
    after.planes.into_iter().find(|p| before.is_none_or(|b| b.plane(p.id).is_none()))
}

/// What a step took away, and the faces of its result that lie on that (the ones it made). `None` when it took
/// nothing away, so the step's whole result is shown. Slow on a big step, so never on the window's thread.
pub(crate) fn step_look(s: &shapecraft_engine::Session, step: usize) -> Option<StepLook> {
    if let Some(plane) = plane_made(s, step) {
        return Some(StepLook { plane: Some(plane), ..Default::default() });
    }
    let own = pattern_look(s, step).or_else(|| rotate_look(s, step)).or_else(|| mirror_look(s, step));
    if let Some(look) = own.or_else(|| offset_look(s, step)) {
        return Some(look);
    }
    let removed = s.step_removed(step)?;
    let gone: Vec<[glam::DVec3; 3]> = removed.iter().flat_map(|m| triangles(m).map(|(_, t)| t)).collect();
    if gone.is_empty() {
        // Nothing taken: the solid it made goes green, all of it, inside a body it runs through too; else what it
        // added to a body already there. Not the whole body (#118).
        let solid = s.step_made(step).filter(|m| !m.is_empty()).or_else(|| s.step_added(step))?;
        let made: Vec<[glam::DVec3; 3]> = solid.iter().flat_map(|m| triangles(m).map(|(_, t)| t)).collect();
        let at = |p: &[f32; 3]| glam::DVec3::new(f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
        let outline = solid.iter().flat_map(|m| m.edges.iter()).flat_map(|e| e.windows(2).map(|w| [at(&w[0]), at(&w[1])])).collect();
        return (!made.is_empty()).then_some(StepLook { made, gone, outline, ..Default::default() });
    }
    let (lo, hi) =
        gone.iter().flatten().fold((glam::DVec3::splat(f64::MAX), glam::DVec3::splat(f64::MIN)), |(l, h), p| (l.min(*p), h.max(*p)));
    let tol = (hi - lo).length() * 1e-3 + 1e-5;
    let mut made = Vec::new();
    for m in s.step_result(step).unwrap_or_default() {
        // One sample per face: its largest triangle's middle.
        let mut best: std::collections::HashMap<u32, (f64, glam::DVec3)> = std::collections::HashMap::new();
        for (k, t) in triangles(&m) {
            let face = m.triangle_faces.get(k).copied().unwrap_or(u32::MAX);
            let area = (t[1] - t[0]).cross(t[2] - t[0]).length();
            let mid = (t[0] + t[1] + t[2]) / 3.0;
            let e = best.entry(face).or_insert((area, mid));
            if area > e.0 {
                *e = (area, mid);
            }
        }
        let new: std::collections::HashSet<u32> =
            best.into_iter().filter(|(_, (_, mid))| gone.iter().any(|t| to_triangle(*mid, t) < tol)).map(|(f, _)| f).collect();
        made.extend(triangles(&m).filter(|(k, _)| m.triangle_faces.get(*k).is_some_and(|f| new.contains(f))).map(|(_, t)| t));
    }
    Some(StepLook { made, gone, ..Default::default() })
}

impl Workspace {
    /// The History step whose look the view shows: the one under the pointer, else the one open (its card, or its
    /// handles on the canvas) while History shows in Modeling, unless that one's picks are edited on the model from
    /// before it. Only a step that can have a look.
    pub(in crate::workspace) fn shown_step(&self) -> Option<usize> {
        let modeling =
            self.show_history && self.drawings.is_none() && !self.visualizing && !self.printing && self.session.active_sketch.is_none();
        let open = self
            .tool
            .opened_step()
            .map(|(i, _)| i)
            .or(self.history.open.filter(|_| matches!(self.tool, super::tools::Tool::Idle)))
            .filter(|_| modeling && self.edited_before().is_none());
        let step = self.hovered_row().or(open)?;
        self.can_have_look(step).then_some(step)
    }

    /// Never a sketch, a suppressed or failed step, or one after the breakpoint.
    fn can_have_look(&self, step: usize) -> bool {
        self.session.doc.history.get(step).is_some_and(|h| h.kind != "sketch" && !h.suppressed && h.error.is_none())
    }

    /// The sketch of the History row under the pointer: the view draws its curves, hidden or not. None with a
    /// sketch open, or for a suppressed or failed step.
    pub(in crate::workspace) fn hovered_sketch(&self) -> Option<&Sketch> {
        let h = self.session.doc.history.get(self.hovered_row()?)?;
        let shows = h.kind == "sketch" && !h.suppressed && h.error.is_none() && self.session.active_sketch.is_none();
        self.session.doc.sketch(h.sketch.filter(|_| shows)?)
    }

    /// The History row under the pointer.
    fn hovered_row(&self) -> Option<usize> {
        self.history.hovered.filter(|(_, seen)| self.now - seen < 0.1).map(|(i, _)| i)
    }

    /// The shown step and the look the view draws for it, once it is there: from the rebuild of its pull while one is
    /// shown, else as worked out for the model as it is.
    pub(in crate::workspace) fn shown_look(&self) -> Option<(usize, &StepLook)> {
        let step = self.shown_step()?;
        if let Some((s, l)) = self.preview.as_ref().and_then(|p| p.look.as_ref()).filter(|(s, _)| *s == step) {
            return Some((*s, l));
        }
        self.look_kept(step).map(|l| (step, l))
    }

    /// Step `step`'s look as worked out for the model as it is.
    fn look_kept(&self, step: usize) -> Option<&StepLook> {
        self.history.looks.get(&step).filter(|(r, _)| *r == self.session.content_revision).map(|(_, l)| l)
    }

    /// Sees to the shown step's look, once per step and model (a selection doesn't change it), before the view draws it.
    pub(in crate::workspace) fn refresh_step_look(&mut self, ctx: &egui::Context) {
        self.take_job(ctx);
        let rev = self.session.content_revision;
        self.history.looks.retain(|_, (r, _)| *r == rev);
        let asked = Instant::now();
        let shown = self.shown_step();
        let waits = shown.filter(|&step| self.look_to_come(step));
        self.history.preparing = waits.filter(|&step| self.hovered_row() == Some(step)).map(|step| {
            let since = self.history.preparing.filter(|(s, r, _)| (*s, *r) == (step, rev)).map_or(asked, |(.., since)| since);
            (step, rev, since)
        });
        if self.history.preparing.is_some() {
            // (The pointer counts as gone from its row after 0.1 s without a frame.)
            ctx.request_repaint();
        }
        // No look of its own: its models are made again (look_to_come), and if they can't be, the bodies it touched stand
        // in, found by History's filter replay.
        if shown.is_some_and(|step| self.look_kept(step).is_some_and(StepLook::is_empty) && self.session.step_result(step).is_none()) {
            touches_found(self, ctx);
        }
    }

    /// Whether step `step`'s look is still to come: it's being worked out, or the models it comes from, not kept in a
    /// project just opened, are made again first (started here, once per revision whatever comes of it). Not for a step
    /// that shows no look, nor for one whose models are kept (a body too big to work out quickly has none either).
    pub(in crate::workspace) fn look_to_come(&mut self, step: usize) -> bool {
        let Some(look) = self.look_ready(step) else { return true };
        if !look.is_empty() || !self.can_have_look(step) || self.session.step_result(step).is_some() {
            return false;
        }
        // The model before it was made and couldn't be kept (it doesn't fit the history as saved, or is past the ones kept):
        // the models made again wouldn't be either.
        if matches!(self.model_before_made(step), Some(Some(_))) && self.session.model_before(step).is_none() {
            return false;
        }
        let rev = self.session.content_revision;
        if self.history.models_tried != Some(rev) {
            self.start_job(Job::Models);
        }
        self.history.models_tried != Some(rev) || matches!(self.job_running(), Some((Job::Models, _)))
    }

    /// Step `step`'s look for the model as it is, empty when it has none. `None` while it's being worked out on another
    /// thread, or has to wait for the job that runs there.
    pub(in crate::workspace) fn look_ready(&mut self, step: usize) -> Option<&StepLook> {
        if self.look_kept(step).is_none() {
            if self.session.step_result(step).is_some() {
                self.start_job(Job::Look(step));
            } else {
                // Looks come from the models kept: without them there is none until they're made again.
                self.history.looks.insert(step, (self.session.content_revision, StepLook::default()));
            }
        }
        self.look_kept(step)
    }

    /// The row under the pointer once it has waited longer than a moment for its look: the card names it.
    pub(in crate::workspace) fn preparing_step(&self) -> Option<(usize, Instant)> {
        let (step, rev, since) = self.history.preparing?;
        let waits = rev == self.session.content_revision && self.hovered_row() == Some(step) && since.elapsed() >= self.heavy_wait;
        waits.then_some((step, since))
    }

    /// Starts `job` on another thread unless one is running, and waits a moment for its answer, so a quick one is taken
    /// in at once. `false` when it didn't start: another one runs, the open step's own model goes first, or there is
    /// no thread for it (then it counts as having found nothing).
    pub(in crate::workspace) fn start_job(&mut self, job: Job) -> bool {
        let own = matches!(job, Job::Before(_));
        if self.history.running.is_some() || (!own && super::step_card::awaits_model(self)) {
            return false;
        }
        let rev = self.session.content_revision;
        let wait = match job {
            Job::Before(_) => self.heavy_wait,
            Job::Touches | Job::Look(_) => self.heavy_wait.min(super::working::PREVIEW_INLINE),
            Job::Models => Duration::ZERO,
        };
        if job == Job::Models {
            self.history.models_tried = Some(rev);
        }
        let replayed = (job == Job::Touches).then(|| Replayed::of(&self.session));
        let fork = self.session.fork();
        let (tx, rx) = channel();
        // Counted from before the thread starts, so quitting can't miss one that hasn't run yet.
        let busy = shapecraft_kernels::busy();
        let spawned = std::thread::Builder::new().name("history".into()).spawn(move || {
            // Dropped in reverse: the fork frees its shapes while this still counts.
            let _busy = busy;
            let fork = fork;
            // (Nobody waits for an answer once a project closes.)
            let _ = tx.send(Answer::of(&fork, job));
        });
        let running = Running { job, rev, replayed, started: Instant::now(), rx };
        if let Err(e) = spawned {
            log::warn!("couldn't start working on the history: {e}");
            self.take_answer(running, Answer::default());
            return false;
        }
        // (With no wait the answer always comes with a later frame, however quick the job was.)
        let answered = if wait.is_zero() { Err(RecvTimeoutError::Timeout) } else { running.rx.recv_timeout(wait) };
        match answered {
            Err(RecvTimeoutError::Timeout) => self.history.running = Some(running),
            // (A thread that ended without an answer found nothing.)
            got => self.take_answer(running, got.unwrap_or_default()),
        }
        true
    }

    /// Takes in the answer of a job that has ended.
    pub(in crate::workspace) fn take_job(&mut self, ctx: &egui::Context) {
        self.made_models();
        // A wait that is over doesn't lend its start to the next one.
        if self.waiting_step().is_none() {
            self.history.waiting = None;
        }
        let Some(running) = self.history.running.take() else { return };
        match running.rx.try_recv() {
            Err(TryRecvError::Empty) => self.history.running = Some(running),
            got => {
                self.take_answer(running, got.unwrap_or_default());
                ctx.request_repaint();
            }
        }
    }

    /// Keeps the models a job made as far as they fit the history as it is now, and what else it found if the history
    /// is still the one it worked on.
    fn take_answer(&mut self, running: Running, answer: Answer) {
        if running.rev == self.session.content_revision {
            let made = self.made_models();
            // (A job makes them only when the last ones don't reach far enough.)
            if answer.models.is_some() {
                made.after.clone_from(&answer.models);
            }
            if let Job::Before(i) = running.job
                && made.before(i).is_none()
            {
                made.others.insert(i, answer.before);
            }
        }
        if answer.models.is_some_and(|k| self.session.keep_models(k)) {
            // Steps that had no look may have one now.
            self.history.looks.retain(|_, (_, l)| !l.is_empty());
        }
        let waits = self.waiting_step().map(|(i, _)| i);
        // (A tool can need the model after its step too, the one before the next.)
        let opens = matches!(running.job, Job::Before(n) if self.history.open.is_some_and(|i| i == n || i + 1 == n));
        if (waits.is_some() || opens) && matches!(self.tool, super::tools::Tool::Idle) {
            self.card.step_tool_for = None;
        }
        match running.job {
            Job::Before(i) if running.rev == self.session.content_revision && waits == Some(i) => self.history.waiting = None,
            Job::Touches => {
                self.history.touches = running.replayed.filter(|r| *r == Replayed::of(&self.session)).map(|r| (r, answer.touches))
            }
            Job::Look(i) if running.rev == self.session.content_revision => {
                self.history.looks.insert(i, (running.rev, answer.look));
            }
            Job::Before(_) | Job::Look(_) | Job::Models => {}
        }
    }

    /// The models jobs made for the history as it is; the ones for an earlier one are let go of.
    fn made_models(&mut self) -> &mut MadeModels {
        let rev = self.session.content_revision;
        if self.history.made.rev != rev {
            self.history.made = MadeModels { rev, ..Default::default() };
        }
        &mut self.history.made
    }

    /// The job running on another thread, and since when.
    pub(in crate::workspace) fn job_running(&self) -> Option<(&Job, Instant)> {
        self.history.running.as_ref().map(|r| (&r.job, r.started))
    }

    /// The model before step `i`: the one kept, or made by a job for the model as it is. Otherwise it's asked for,
    /// `None` comes back and the step waits for it ([`Workspace::waiting_step`]), unless it can't be made
    /// ([`Workspace::model_before_failed`]).
    pub(in crate::workspace) fn model_before_ready(&mut self, i: usize) -> Option<shapecraft_doc::Document> {
        let asked = Instant::now();
        let mut found = self.session.model_before(i);
        if found.is_none() && !self.model_before_failed(i) && self.model_before_made(i).is_none() {
            self.start_job(Job::Before(i));
        }
        found = found.or_else(|| self.model_before_made(i).flatten().cloned());
        self.history.waiting = if found.is_some() || self.model_before_failed(i) {
            None
        } else {
            let since = self.waiting_step().filter(|(s, _)| *s == i).map_or(asked, |(_, since)| since);
            Some((i, self.session.content_revision, since))
        };
        found
    }

    /// The model right after open step `i`, asked for as in [`Workspace::model_before_ready`]: the one before the next step,
    /// or the model as it is for the last one. `None` while the step waits for it, or when it can't be made.
    pub(in crate::workspace) fn model_after_ready(&mut self, i: usize) -> Option<shapecraft_doc::Document> {
        let (asked, next) = (Instant::now(), i + 1);
        if next >= self.session.doc.history.len() {
            return Some(self.session.doc.clone());
        }
        let mut found = self.session.model_before(next);
        if found.is_none() && self.model_before_made(next).is_none() {
            self.start_job(Job::Before(next));
        }
        found = found.or_else(|| self.model_before_made(next).flatten().cloned());
        if found.is_none() && !self.model_before_failed(next) {
            let since = self.waiting_step().filter(|(s, _)| *s == i).map_or(asked, |(_, since)| since);
            self.history.waiting = Some((i, self.session.content_revision, since));
        }
        found
    }

    /// What jobs made of the model before step `i` for the model as it is: `Some(None)` when it can't be made, `None` when
    /// no job has got to it yet.
    pub(in crate::workspace) fn model_before_made(&self, i: usize) -> Option<Option<&shapecraft_doc::Document>> {
        let made = &self.history.made;
        // (The models go on to the one after the last step, which is before none.)
        if made.rev != self.session.content_revision || i >= self.session.doc.history.len() {
            return None;
        }
        made.before(i)
    }

    /// Whether the model before step `i` can't be made: a job tried for the model as it is, or the step is behind the
    /// breakpoint, where there is none.
    pub(in crate::workspace) fn model_before_failed(&self, i: usize) -> bool {
        i >= self.session.doc.history.len() || matches!(self.model_before_made(i), Some(None))
    }

    /// The open step that waits for the model before it, and since when. The wait is over when the model comes or can't
    /// be made, when the step closes or another opens, and when the model changes.
    pub(in crate::workspace) fn waiting_step(&self) -> Option<(usize, Instant)> {
        let (i, rev, since) = self.history.waiting?;
        (rev == self.session.content_revision && self.history.open == Some(i)).then_some((i, since))
    }

    /// The waiting step once it has waited longer than a moment: the Working card names it.
    pub(in crate::workspace) fn opening_step(&self) -> Option<(usize, Instant)> {
        self.waiting_step().filter(|(_, since)| since.elapsed() >= self.heavy_wait)
    }
}

/// Whether `at` lies on what step `step` shows: the faces it made (a pattern: its copies, what it cut and
/// the bodies it worked on too), else its whole result. A step that shows nothing has nothing to be on, nor has one whose
/// look isn't there yet ([`Workspace::look_ready`]).
pub(crate) fn on_step(ws: &mut Workspace, step: usize, at: glam::DVec3) -> bool {
    let Some(l) = ws.look_ready(step) else { return false };
    let shown: Vec<[glam::DVec3; 3]> = [&l.made, &l.faint, &l.was, &l.gone].into_iter().flatten().copied().collect();
    let tris = if shown.is_empty() { all_triangles(&ws.session.step_result(step).unwrap_or_default()) } else { shown };
    let (lo, hi) =
        tris.iter().flatten().fold((glam::DVec3::splat(f64::MAX), glam::DVec3::splat(f64::MIN)), |(l, h), p| (l.min(*p), h.max(*p)));
    let tol = (hi - lo).length() * 1e-3 + 1e-5;
    tris.iter().any(|t| to_triangle(at, t) < tol)
}

/// Whether a tool holds a result not yet applied (Cancel / Done showing).
fn holds_result(ws: &Workspace) -> bool {
    ws.is_live() && !matches!(ws.tool, super::tools::Tool::Idle)
}

/// Whether the filter and the steps are dimmed: while a tool holds a result, and from the moment a modeling tool is
/// started, before any pull; not for a tool merely predicted for the selection.
pub(super) fn rows_busy(ws: &Workspace) -> bool {
    // (A step opened on the canvas from History leaves it as it is, its row lit, until what an Offset Plane
    // step is measured from is edited.)
    let step_open = ws.tool.opened_step().is_some() && !matches!(&ws.tool, super::tools::Tool::OffsetPlane(t) if t.editing);
    let started = !matches!(ws.tool, super::tools::Tool::Idle | super::tools::Tool::PickPlane { .. })
        && !step_open
        && !ws.tool.is_sketch_tool()
        && !ws.predicted;
    holds_result(ws) || started
}

impl HistoryUi {
    /// A job takes the slot and doesn't end until what comes back is dropped.
    #[cfg(test)]
    pub(in crate::workspace) fn hold_slot(&mut self) -> Box<dyn std::any::Any> {
        let (tx, rx) = channel::<Answer>();
        self.running = Some(Running { job: Job::Before(usize::MAX), rev: u64::MAX, replayed: None, started: Instant::now(), rx });
        Box::new(tx)
    }

    /// The bodies a step made or changed, as they are now (when the models after each step aren't kept): from the
    /// touches History found for its filter.
    pub(crate) fn touched_now(&self, step: usize, doc: &shapecraft_doc::Document) -> Option<Vec<std::sync::Arc<shapecraft_kernel::Mesh>>> {
        let Some((_, Some(touches))) = &self.touches else { return None };
        let ids = touches.get(step)?;
        Some(doc.bodies.iter().filter(|b| ids.contains(&b.id)).map(|b| b.mesh.clone()).collect())
    }
}

/// What History can be narrowed to (the filter button's "Filter by:" menu, as observed).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepFilter {
    /// Steps whose values follow a variable.
    Variables,
    /// Steps that made or changed the isolated bodies.
    Isolated,
    /// Steps that made or changed what's selected.
    Related,
}

impl StepFilter {
    fn label(self) -> &'static str {
        match self {
            StepFilter::Variables => "Variables",
            StepFilter::Isolated => "Isolated Items",
            StepFilter::Related => "Related to Selection",
        }
    }
}

/// Whether any value a step was given follows one of the variables.
fn uses_variables(step: &HistoryStep, vars: &[shapecraft_doc::Variable]) -> bool {
    fn walk(v: &serde_json::Value, vars: &[shapecraft_doc::Variable]) -> bool {
        match v {
            serde_json::Value::String(t) => shapecraft_doc::expr::uses_variables(t, vars),
            serde_json::Value::Array(a) => a.iter().any(|x| walk(x, vars)),
            serde_json::Value::Object(o) => o.values().any(|x| walk(x, vars)),
            _ => false,
        }
    }
    !vars.is_empty() && step.entries.iter().any(|e| walk(&e.params, vars))
}

/// The filter in force and which steps it keeps (`None` while that's still being worked out: everything is listed).
/// A filter picked from the menu stays until cleared; without one, a selection narrows the list to its steps.
fn step_filter(ws: &mut Workspace, busy: bool, ctx: &egui::Context) -> Option<(StepFilter, Option<Vec<bool>>)> {
    match ws.history.filter {
        Some(StepFilter::Variables) => {
            let vars = ws.session.doc.variables.clone();
            let keep = ws.session.doc.history.iter().chain(&ws.session.doc.future).map(|h| uses_variables(h, &vars)).collect();
            Some((StepFilter::Variables, Some(keep)))
        }
        Some(StepFilter::Isolated) => {
            let doc = &ws.session.doc;
            let shown = doc.bodies.iter().map(|b| b.id).chain(doc.sketches.iter().map(|s| s.id)).chain(doc.images.iter().map(|i| i.id));
            let bodies: Vec<_> = if ws.isolated.is_some() { shown.filter(|i| ws.isolation_shows(*i)).collect() } else { Vec::new() };
            if bodies.is_empty() {
                return Some((StepFilter::Isolated, Some(vec![false; ws.session.doc.history.len()])));
            }
            if !touches_found(ws, ctx) {
                return Some((StepFilter::Isolated, None));
            }
            let keep = match &ws.history.touches {
                Some((_, Some(touches))) => Some(ws.session.related_among(touches, &bodies, &[])),
                _ => None,
            };
            Some((StepFilter::Isolated, keep))
        }
        Some(StepFilter::Related) => {
            let keep = related_filter(ws, busy, ctx).unwrap_or_else(|| vec![false; ws.session.doc.history.len()]);
            Some((StepFilter::Related, Some(keep)))
        }
        // A Mirror step's picks are selected while they are edited; its row stays listed.
        None if ws.edits_mirror_step() => None,
        None => related_filter(ws, busy, ctx).map(|keep| (StepFilter::Related, Some(keep))),
    }
}

/// What each step makes or changes.
type Touches = Vec<Vec<shapecraft_doc::ItemId>>;

/// What a replay of the history depends on. A change of selection is a revision too, but replays the same.
#[derive(PartialEq)]
struct Replayed {
    steps: Vec<HistoryStep>,
    variables: Vec<shapecraft_doc::Variable>,
    editing_past: bool,
}

impl Replayed {
    fn of(s: &shapecraft_engine::Session) -> Self {
        Self { steps: s.doc.history.clone(), variables: s.doc.variables.clone(), editing_past: s.editing_past() }
    }
}

/// Work on the history that takes as long as its steps did (an import reads its file again, which can take a minute),
/// so it's done on another thread, one job at a time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::workspace) enum Job {
    /// The model before a step, for its canvas tool.
    Before(usize),
    /// The models after each step (a project just opened keeps none).
    Models,
    /// What each step makes or changes, for History's filters.
    Touches,
    /// A step's look, from the models kept.
    Look(usize),
}

/// The models jobs made for the history at one content revision, found by a step's place.
#[derive(Default)]
struct MadeModels {
    rev: u64,
    /// The models after each step from the last job that made them, also when they don't fit the history as saved and the
    /// session doesn't take them ([`shapecraft_engine::Session::keep_models`]).
    after: Option<shapecraft_engine::KeptModels>,
    /// The models before the steps those don't reach; `None` where none could be made.
    others: std::collections::BTreeMap<usize, Option<shapecraft_doc::Document>>,
}

impl MadeModels {
    /// The model before step `i`; `Some(None)` when it can't be made.
    fn before(&self, i: usize) -> Option<Option<&shapecraft_doc::Document>> {
        let kept = self.after.as_ref().and_then(|m| m.before(i)).map(Some);
        kept.or_else(|| self.others.get(&i).map(Option::as_ref))
    }
}

/// A job that hasn't answered yet.
struct Running {
    job: Job,
    /// The content revision it was started at.
    rev: u64,
    /// The history a [`Job::Touches`] replays.
    replayed: Option<Replayed>,
    started: Instant,
    rx: Receiver<Answer>,
}

/// What a job found; empty when it found nothing.
#[derive(Default)]
struct Answer {
    models: Option<shapecraft_engine::KeptModels>,
    before: Option<shapecraft_doc::Document>,
    touches: Option<Touches>,
    look: StepLook,
}

impl Answer {
    /// Does the job on `fork`: slow, so never on the window's thread.
    fn of(fork: &shapecraft_engine::Session, job: Job) -> Self {
        match job {
            Job::Before(i) => {
                let (before, models) = fork.before_rebuilt(i).unzip();
                Self { models, before, ..Self::default() }
            }
            Job::Models => Self { models: fork.models_rebuilt(), ..Self::default() },
            Job::Touches => Self { touches: fork.step_touches(), ..Self::default() },
            Job::Look(i) => Self { look: step_look(fork, i).unwrap_or_default(), ..Self::default() },
        }
    }
}

/// How soon a frame looks again whether a job that couldn't start yet can.
const JOB_RETRY: Duration = Duration::from_millis(200);

/// Whether the steps' touches are found for the history as it is now, starting the search when they aren't.
fn touches_found(ws: &mut Workspace, ctx: &egui::Context) -> bool {
    let rev = ws.session.revision;
    if ws.history.touches_checked != rev {
        ws.history.touches_checked = rev;
        if ws.history.touches.as_ref().is_some_and(|(was, _)| *was != Replayed::of(&ws.session)) {
            ws.history.touches = None;
        }
    }
    if ws.history.touches.is_none() {
        ws.start_job(Job::Touches);
    }
    let found = ws.history.touches.is_some();
    if !found {
        ctx.request_repaint_after(JOB_RETRY);
    }
    found
}

/// Measured (s14-005): the breakpoint's grey row and the dimmed steps after it.
fn bp_row() -> Color32 {
    theme::c(0x454548)
}
fn bp_grip() -> Color32 {
    theme::c(0xababac)
}
/// A bar nearly as tall as a step, 10 pt in from both sides, #454548, a 12×4 grip
/// in the icon column; it always closes the list (dragged up from there it becomes a breakpoint).
const BP_H: f32 = 22.0;
/// The red panel of a failing step (s14-010).
fn error_panel() -> Color32 {
    theme::c(0x54302f)
}
const ERROR_H: f32 = 46.0;

/// With something selected, History lists only the steps that made it (as observed); `None` shows everything.
fn related_filter(ws: &mut Workspace, busy: bool, ctx: &egui::Context) -> Option<Vec<bool>> {
    use shapecraft_doc::Pick;
    // While a result waits for Done the filter stays as it was when the tool began, dimmed: the
    // live step and whatever the tool did to the selection don't change it.
    if busy {
        return ws.history.related.as_ref().and_then(|(_, _, r)| r.clone()).filter(|r| r.iter().any(|x| *x));
    }
    let sel = &ws.session.selection;
    if sel.is_empty() || ws.history.cleared.as_ref() == Some(sel) {
        return None;
    }
    let rev = ws.session.revision;
    let fresh = matches!(&ws.history.related, Some((r, s, _)) if *r == rev && s == sel);
    if !fresh {
        let mut bodies: Vec<_> = sel.iter().filter_map(Pick::body).collect();
        bodies.dedup();
        let sketches: Vec<_> = sel
            .iter()
            .filter_map(|p| match *p {
                Pick::Sketch { sketch } | Pick::Region { sketch, .. } | Pick::SketchEntity { sketch, .. } => Some(sketch),
                _ => None,
            })
            .collect();
        let rel = if bodies.is_empty() && sketches.is_empty() {
            None
        } else {
            // Until the steps' touches are found, everything is listed.
            if !touches_found(ws, ctx) {
                return None;
            }
            match &ws.history.touches {
                Some((_, Some(touches))) => Some(ws.session.related_among(touches, &bodies, &sketches)),
                _ => None,
            }
        };
        ws.history.related = Some((rev, ws.session.selection.clone(), rel));
    }
    ws.history.related.as_ref().and_then(|(_, _, r)| r.clone()).filter(|r| r.iter().any(|x| *x))
}

/// Clear on the filter's row: a picked filter goes, and so does the one a selection brought (for that selection).
fn clear_filter(ws: &mut Workspace) {
    ws.history.filter = None;
    ws.history.cleared = Some(ws.session.selection.clone());
}

/// Rows 24.5 pt apart, no lines between them, the icon centred 44.5 pt in (a disclosure
/// column for groups sits left of it) and the name from 60 pt.
const ROW_H: f32 = 24.0;
const ROW_PITCH: f32 = 24.5;
const ICON_X: f32 = 46.5;
const TEXT_X: f32 = 61.0;
const FIELD_PITCH: f32 = 32.0;
/// The gray of the reference's pop-up buttons.
fn pill() -> Color32 {
    theme::c(0x555559)
}

/// Our kind of step for a Shapr3D operation, for its icon.
fn shapr_kind(op: &str) -> &'static str {
    match op {
        "Extrude" | "Extrusion" => "extrude",
        "OffsetFace" => "offset_face",
        "Fillet" => "fillet",
        "Chamfer" => "chamfer",
        "Boolean" => "union",
        "Delete" => "delete",
        "Transform" | "Movement" => "translate",
        "Scale" => "scale",
        "Revolve" => "revolve",
        "Loft" => "loft",
        "Sweep" => "sweep",
        "Shell" => "shell",
        "Mirror" => "mirror",
        "Pattern" | "CircularPattern" | "LinearPattern" => "pattern",
        "SplitBody" | "Split" => "split_body",
        "MaterializeImportedBodies" => "import_file",
        o if o.contains("Sketch") => "sketch",
        o if o.contains("Plane") => "offset_plane",
        o if o.contains("Axis") => "axis_2points",
        _ => "",
    }
}

fn icon_for(step: &HistoryStep) -> Icon {
    match step.kind.as_str() {
        "sketch" => Icon::Sketch,
        "merged" => Icon::Merged,
        "primitive" => Icon::Body,
        "extrude" => Icon::Extrude,
        "revolve" => Icon::Revolve,
        "loft" => Icon::Loft,
        "sweep" => Icon::Sweep,
        "fillet" | "chamfer" => Icon::Fillet,
        "shell" => Icon::Shell,
        "union" => Icon::Union,
        "subtract" => Icon::Subtract,
        "intersect" => Icon::Intersect,
        "offset_face" => Icon::OffsetFace,
        "replace_face" => Icon::ReplaceFace,
        "thread" => Icon::Thread,
        "wrap_emboss" => Icon::WrapEmboss,
        "project_edge" => Icon::ProjectEdge,
        "scale" => Icon::Scale,
        "translate" => Icon::Translate,
        "unlinked_copy" => Icon::Body,
        "rotate" => Icon::RotateAxis,
        "mirror" => Icon::Mirror,
        "align" => Icon::Align,
        "pattern" | "pattern_circular" => Icon::Pattern,
        "split_body" => Icon::SplitBody,
        "offset_plane" | "midplane" | "plane_3points" | "plane_through_edge" | "plane_on_curve" => Icon::Plane,
        "axis_perp_face" | "axis_along_edge" | "axis_cylinder" | "axis_2points" => Icon::Axis,
        "import_file" => Icon::Import,
        "insert_image" | "image_settings" => Icon::Insert,
        "delete" => Icon::Delete,
        _ => Icon::Body,
    }
}

fn show_value(kind: FieldKind, v: f64, units: shapecraft_doc::Units) -> String {
    match kind {
        FieldKind::Length => format_length(v, units),
        FieldKind::Angle => {
            let s = format_length(v, shapecraft_doc::Units::Millimeter);
            format!("{}°", s.trim_end_matches(" mm"))
        }
        FieldKind::Count => format!("{}", v.round() as i64),
        FieldKind::Factor => format_length(v, shapecraft_doc::Units::Millimeter).trim_end_matches(" mm").to_string(),
    }
}

/// What a step's field gets from typed text: a number (lengths in mm), or the expression itself when it uses a
/// variable, so the step follows the variable. A length without a unit is in the project's unit; stored expressions
/// get that unit written in, so they mean the same however the project's unit changes later.
pub(super) fn parse_value(
    kind: FieldKind,
    text: &str,
    units: shapecraft_doc::Units,
    vars: &[shapecraft_doc::Variable],
) -> Option<serde_json::Value> {
    use shapecraft_doc::{VarKind, expr};
    let t = text.trim().trim_start_matches('×');
    let want = match kind {
        FieldKind::Length => VarKind::Length,
        FieldKind::Angle => VarKind::Angle,
        FieldKind::Count | FieldKind::Factor => VarKind::Number,
    };
    let v = expr::eval_as(t, vars, want, units.scale()).ok()?;
    if matches!(kind, FieldKind::Count) && v < 1.0 {
        return None;
    }
    if expr::uses_variables(t, vars) {
        return expr::with_units(t, vars, want, units.scale(), units.suffix()).ok().map(|s| json!(s));
    }
    Some(if matches!(kind, FieldKind::Count) { json!(v.round() as i64) } else { json!(v) })
}

/// A read-only choice, drawn like the reference's pop-up buttons (text on a gray pill, blue stepper square).
fn choice(p: &egui::Painter, right: f32, y: f32, text: &str) {
    let galley = p.layout_no_wrap(crate::i18n::tr_s(text), theme::body(12.0), Tokens::text_strong());
    let w = galley.size().x + 32.0;
    let r = Rect::from_min_max(pos2(right - w, y - 10.0), pos2(right, y + 10.0));
    p.rect_filled(r, radius(5), pill());
    p.galley(pos2(r.left() + 9.0, y - galley.size().y / 2.0), galley, Tokens::text_strong());
    let knob = Rect::from_center_size(pos2(r.right() - 9.5, y), vec2(14.0, 15.0));
    p.rect_filled(knob, radius(4), Tokens::accent());
    icons::paint(p, Rect::from_center_size(knob.center() - vec2(0.0, 2.5), vec2(7.0, 7.0)), Icon::ChevronUp, Color32::WHITE);
    icons::paint(p, Rect::from_center_size(knob.center() + vec2(0.0, 2.5), vec2(7.0, 7.0)), Icon::ChevronDown, Color32::WHITE);
}

/// Extrusion's fixed settings as the reference lists them (only Distance and Draft Angle are editable here).
fn extrude_result(step: &HistoryStep) -> &'static str {
    let Some(e) = step.entries.first() else { return "New Body" };
    let on_face = e.params.get("face").is_some() || e.selection.iter().any(|p| matches!(p, shapecraft_doc::Pick::Face { .. }));
    let d = e.params.get("distance").and_then(serde_json::Value::as_f64).unwrap_or(0.0);
    match (on_face, d < 0.0) {
        (false, _) => "New Body",
        (true, false) => "Union",
        (true, true) => "Subtract",
    }
}

pub(super) fn sidebar(ws: &mut Workspace, ui: &mut Ui, r: Rect) {
    let _ = super::panels::panel(ui, r, ws.glass());
    let p = ui.painter().clone();
    // The footer (as the Items one): a rule 42 above the foot and a New Group button. It groups
    // the steps ⌘/⇧-clicked; with none, it says how (ours keeps no empty groups).
    p.line_segment([pos2(r.left(), r.bottom() - 41.5), pos2(r.right(), r.bottom() - 41.5)], Stroke::new(1.0, Tokens::divider()));
    let new_group = Rect::from_center_size(pos2(r.left() + 20.0, r.bottom() - 20.5), vec2(20.0, 20.0));
    if super::panels::icon_button(ui, new_group, Icon::NewFolder, "history-new-group") {
        if ws.history.picked.is_empty() {
            ws.toast(crate::i18n::tr("⌘-click History steps to pick them, then group them here"));
        } else {
            let steps: Vec<usize> = ws.history.picked.iter().copied().collect();
            let _ = ws.run("group_steps", json!({ "steps": steps }));
            ws.history.picked.clear();
        }
    }
    let r = Rect::from_min_max(r.min, pos2(r.right(), r.bottom() - 42.0));
    // One panel colour, no header band; the title 10 pt in.
    let title = p.text(
        pos2(r.left() + 10.0, r.top() + 18.5),
        Align2::LEFT_CENTER,
        crate::i18n::tr("History"),
        theme::strong(13.5),
        theme::c(0xa1a0a0),
    );
    let chevron = pos2(title.right() + 9.0, r.top() + 18.5);
    icons::paint(&p, Rect::from_center_size(chevron, vec2(10.0, 10.0)), Icon::ChevronDown, theme::c(0xa1a0a0));
    // The title opens Merge Modeling Steps (as observed, L16).
    let head = Rect::from_min_max(pos2(title.left() - 4.0, r.top() + 6.0), pos2(chevron.x + 8.0, r.top() + 31.0));
    if ui.interact(head, ui.scope_id().with("history-head"), Sense::click()).clicked() {
        ws.history.merge = if ws.history.merge.is_some() { None } else { Some((false, true, ws.now)) };
    }
    if ws.history.merge.is_some() {
        merge_popover(ws, ui, pos2(chevron.x, r.top() + 31.0));
    }
    // "Search Steps" under the header with the filter icon at its right, and a rule below.
    let field = Rect::from_min_max(pos2(r.left() + 11.0, r.top() + 37.5), pos2(r.right() - 53.0, r.top() + 56.5));
    super::panels::sidebar_search(ui, field, &mut ws.history.search, "Search Steps", "history");
    // The filter button: a light disc while a filter is on (as observed); its menu picks one.
    let fb = Rect::from_center_size(pos2(r.right() - 27.0, field.center().y), vec2(18.0, 18.0));
    let fresp = ui.interact(fb.expand(3.0), ui.scope_id().with("history-filter"), Sense::click());
    let filtered =
        ws.history.filter.is_some() || (!ws.session.selection.is_empty() && ws.history.cleared.as_ref() != Some(&ws.session.selection));
    if filtered {
        p.circle_filled(fb.center(), 7.5, theme::c(0xdedede));
        for (dy, half) in [(-2.4, 3.6), (0.0, 2.5), (2.4, 1.3)] {
            p.line_segment([fb.center() + vec2(-half, dy), fb.center() + vec2(half, dy)], Stroke::new(1.2, theme::c(0x2b2a2b)));
        }
    } else {
        icons::paint(&p, fb.shrink(2.0), Icon::Filter, if fresp.hovered() { Tokens::text() } else { Tokens::text_dim() });
    }
    if fresp.clicked() {
        ws.history.filter_menu = if ws.history.filter_menu.is_some() { None } else { Some(pos2(fb.left() - 6.0, fb.bottom() + 6.0)) };
        ws.popup_opened_at = ws.now;
    }
    if let Some(at) = ws.history.filter_menu {
        let rows = [
            ("Filter by:", None, false),
            ("Variables", None, !ws.session.doc.variables.is_empty()),
            ("Isolated Items", None, ws.isolated.as_ref().is_some_and(|b| !b.is_empty())),
            ("Related to Selection", None, !ws.session.selection.is_empty()),
        ];
        let (picked, rect) = super::popover::native_menu_with(ui, "history-filter-menu", at, 170.0, ui.ctx().content_rect(), &rows);
        let outside =
            !ws.just_opened() && ui.input(|i| i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|q| !rect.contains(q)));
        if picked.is_some() || outside || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            ws.history.filter_menu = None;
        }
        ws.history.filter = match picked {
            Some(1) => Some(StepFilter::Variables),
            Some(2) => Some(StepFilter::Isolated),
            Some(3) => {
                ws.history.cleared = None;
                Some(StepFilter::Related)
            }
            _ => ws.history.filter,
        };
    }
    // The rule under the header: lower when a filter's bar sits above it (drawn where that's known).
    let divider = |p: &egui::Painter, y: f32| {
        p.line_segment([pos2(r.left() + 1.0, r.top() + y), pos2(r.right() - 1.0, r.top() + y)], Stroke::new(1.0, Tokens::divider()))
    };
    let search = ws.history.search.trim().to_string();
    // Steps set aside while a sketch is edited in the past come after a marker, greyed out; steps held back by a
    // breakpoint come after its row, dimmed.
    let past = ws.session.doc.history.len();
    let at_bp = ws.session.at_breakpoint();
    let all_count = past + ws.session.doc.future.len();
    let bp_index = at_bp.then_some(past);
    // How many steps (without the breakpoint) come before the one at `i`.
    let plain = |i: usize| i - usize::from(bp_index.is_some_and(|b| b < i));
    let mut gaps: Vec<(f32, usize)> = Vec::new();
    // Where a dragged step can land: the line's height, the step it goes before, and the group it goes into.
    let mut drops: Vec<(f32, usize, Option<u32>)> = Vec::new();
    // Group rows a dragged step can be dropped on (it goes in last).
    let mut group_rows: Vec<(Rect, u32)> = Vec::new();
    // In a sketch: its step isn't listed until something is drawn in it; then its own row is lit grey. The steps dim only
    // while a tool such as Trim or Mirror runs, not while drawing.
    let sketching = ws.session.active_sketch;
    let empty_sketch = sketching.filter(|&k| ws.session.doc.sketch(k).is_some_and(|sk| sk.entities.is_empty()));
    let held = holds_result(ws);
    let busy = rows_busy(ws);
    let live = held && past > 0;
    let steps: Vec<(usize, HistoryStep)> = ws
        .session
        .doc
        .history
        .iter()
        .chain(&ws.session.doc.future)
        .cloned()
        .enumerate()
        .filter(|(_, h)| !h.quiet && !(h.kind == "sketch" && empty_sketch.is_some() && h.sketch == empty_sketch))
        // A result waiting for Done isn't a step yet (26.202, s40-010, s40-014: Extrude, Fillet).
        .filter(|(i, _)| !(live && *i + 1 == past))
        // A search keeps the steps whose name has the text (the breakpoint stays, it marks where the model stops).
        .filter(|(_, h)| h.kind == BREAKPOINT || super::panels::search_matches(&h.label, &search))
        .collect();
    let mut edit_sketch: Option<usize> = None;
    let mut marked = false;
    if steps.is_empty() && !search.is_empty() {
        divider(&p, 66.5);
        p.text(r.center(), Align2::CENTER_CENTER, crate::i18n::tr("No matching steps"), theme::strong(12.0), Tokens::text_dim());
        return;
    }
    // An empty History shows only the bar that ends the list.
    let units = ws.session.doc.units;
    let mut y = r.top() + 81.0 - ROW_H / 2.0;
    let left = r.left() + 10.0;
    let right = r.right() - 10.0;
    let shown = step_filter(ws, busy, ui.ctx());
    let filter = shown.as_ref().and_then(|(_, keep)| keep.clone());
    let rule = if shown.is_some() { 98.5 } else { 66.5 };
    divider(&p, rule);
    if let Some((kind, _)) = shown {
        // The filter's row, above the rule: #2a3554 in a #38415c edge, a blue filter badge, the
        // title, and Clear on the right.
        let bar = Rect::from_min_size(pos2(left, r.top() + 66.0), vec2(right - left, 24.0));
        p.rect_filled(bar, radius(6), theme::c(0x2a3554));
        p.rect_stroke(bar, radius(6), Stroke::new(1.0, theme::c(0x38415c)), StrokeKind::Inside);
        let dot = pos2(bar.left() + 12.0, bar.center().y);
        // Text #dfe0e5; the badge #2e68ff with its funnel cut out in the bar's own colour.
        let (badge, ink, link) = if busy {
            (theme::c(0x2e4276), theme::c(0x747c90), theme::c(0x3a4a78))
        } else {
            (theme::c(0x2e68ff), theme::c(0xdfe0e5), theme::c(0x3a7bf7))
        };
        p.circle_filled(dot, 6.5, badge);
        for (dy, half) in [(-2.2, 3.4), (0.0, 2.4), (2.2, 1.3)] {
            p.line_segment([dot + vec2(-half, dy), dot + vec2(half, dy)], Stroke::new(1.6, theme::c(0x2a3554)));
        }
        p.text(pos2(bar.left() + 25.0, bar.center().y), Align2::LEFT_CENTER, crate::i18n::tr(kind.label()), theme::strong(12.5), ink);
        let clear =
            p.text(pos2(bar.right() - 6.0, bar.center().y), Align2::RIGHT_CENTER, crate::i18n::tr("Clear"), theme::body(12.5), link);
        if !busy && ui.interact(clear.expand(4.0), ui.scope_id().with("history-clear"), Sense::click()).clicked() {
            clear_filter(ws);
        }
        y += 34.5;
        // Nothing left to list: say so in the middle, with a way out (as observed).
        let none = filter.as_ref().is_some_and(|f| steps.iter().all(|(i, h)| h.kind == BREAKPOINT || !f.get(*i).copied().unwrap_or(false)));
        if none && (ws.history.filter.is_some() || kind != StepFilter::Related) {
            let c = pos2(r.center().x, r.center().y - 12.0);
            p.circle_filled(c, 34.0, theme::c(0x5f5e5f));
            for (dy, half) in [(-10.0, 22.0), (0.0, 15.5), (10.0, 10.5)] {
                p.line_segment([c + vec2(-half, dy), c + vec2(half, dy)], Stroke::new(3.6, theme::c(0x292829)));
            }
            for (k, line) in ["No history step matches", "your filter"].into_iter().enumerate() {
                p.text(
                    c + vec2(0.0, 64.0 + 16.0 * k as f32),
                    Align2::CENTER_CENTER,
                    crate::i18n::tr(line),
                    theme::strong(12.5),
                    Tokens::text_strong(),
                );
            }
            let label = crate::i18n::tr("Clear Filter");
            let w = p.layout_no_wrap(label.to_string(), theme::body(12.5), Color32::WHITE).size().x + 16.0;
            let button = Rect::from_center_size(c + vec2(0.0, 114.0), vec2(w, 19.0));
            let resp = ui.interact(button, ui.scope_id().with("history-clear-filter"), Sense::click());
            p.rect_filled(button, radius(5), if resp.hovered() { theme::c(0x939293) } else { theme::c(0x858485) });
            p.text(button.center(), Align2::CENTER_CENTER, label, theme::body(12.5), Color32::WHITE);
            if resp.clicked() {
                clear_filter(ws);
            }
            return;
        }
    }
    // The steps scroll under the title, search and filter bar once they don't all fit: the wheel (or a trackpad)
    // over the list moves it, clipped to the list (as Items does). Rows out of view are clipped, their clicks too.
    let list = Rect::from_min_max(pos2(r.left(), r.top() + rule + 1.0), r.max);
    let list_top = y;
    let mut wheel_y = 0.0_f32;
    ui.input(|i| {
        for ev in &i.events {
            if let egui::Event::MouseWheel { delta, unit, modifiers, .. } = ev {
                if modifiers.command || modifiers.ctrl {
                    continue; // pinch / ctrl-scroll is a zoom, not a list scroll
                }
                wheel_y += if *unit == egui::MouseWheelUnit::Point { delta.y } else { delta.y * ROW_PITCH };
            }
        }
    });
    let over = ui.input(|i| i.pointer.hover_pos()).is_some_and(|q| list.contains(q));
    if over && wheel_y != 0.0 && ws.history.scroll_max > 0.0 {
        ws.history.scroll -= wheel_y;
    }
    ws.history.scroll = ws.history.scroll.clamp(0.0, ws.history.scroll_max);
    let scroll = ws.history.scroll;
    y -= scroll;
    let unclipped = ui.clip_rect();
    ui.set_clip_rect(list.intersect(unclipped));
    let p = p.with_clip_rect(list.intersect(unclipped));
    let mut hidden = 0usize;
    // A run of steps the filter hides shows as its count, small and dim, where it was.
    // A run of steps the filter hides: its count in the icon column on a dotted rule.
    let hidden_run = |n: &mut usize, y: &mut f32| {
        if *n > 0 {
            let cy = *y + 7.5;
            let t = p.text(pos2(r.left() + ICON_X, cy), Align2::CENTER_CENTER, format!("({n})"), theme::strong(10.5), theme::c(0x5e5d5e));
            let mut x = left;
            while x < right {
                if x + 2.0 < t.left() - 6.0 || x > t.right() + 6.0 {
                    p.line_segment([pos2(x, cy), pos2(x + 2.0, cy)], Stroke::new(1.0, theme::c(0x3e3d3e)));
                }
                x += 4.0;
            }
            *y += 14.5;
            *n = 0;
        }
    };
    let mut commit: Option<(usize, &'static str, serde_json::Value)> = None;
    let mut fix: Option<usize> = None;
    let mut rename: Option<(usize, String)> = None;
    let mut groups_seen: Vec<u32> = Vec::new();
    let mut group_rename: Option<(u32, String)> = None;
    let mut group_clicked = false;
    for (i, step) in &steps {
        let i = *i;
        // (The breakpoint's bar stays: it shows where the model stops.)
        if step.kind != BREAKPOINT && filter.as_ref().is_some_and(|f| !f.get(i).copied().unwrap_or(false)) {
            hidden += 1;
            continue;
        }
        hidden_run(&mut hidden, &mut y);
        let future = i >= past;
        if step.kind == BREAKPOINT {
            let row = Rect::from_min_size(pos2(r.left() + 10.0, y + (ROW_H - BP_H) / 2.0), vec2(r.width() - 20.0, BP_H));
            breakpoint_row(ws, ui, &p, row, Some(i));
            y += ROW_PITCH;
            continue;
        }
        // A group's row before its first step: a chevron at the far left, a folder and the name;
        // its steps follow 16 pt further in while it's open.
        if let Some(g) = step.group.clone() {
            if !groups_seen.contains(&g.id) {
                groups_seen.push(g.id);
                let row = Rect::from_min_size(pos2(left, y), vec2(right - left, ROW_H));
                drops.push((y - 1.0, i, None));
                group_rows.push((row, g.id));
                let gopen = ws.history.open_groups.contains(&g.id);
                let resp = ui.interact(row, ui.scope_id().with(("history-group", g.id)), Sense::click());
                let picked = ws.history.picked_group == Some(g.id);
                if picked {
                    p.rect_filled(row, radius(6), Tokens::accent());
                } else if (resp.hovered() && ws.history.step_drag.is_none()) || ws.history.group_menu.is_some_and(|(id, _)| id == g.id) {
                    p.rect_filled(row, radius(6), theme::c(0x343334));
                }
                let ink = if picked {
                    Color32::WHITE
                } else if future || busy {
                    Tokens::text_faint()
                } else {
                    Tokens::text_strong()
                };
                icons::paint(
                    &p,
                    Rect::from_center_size(pos2(r.left() + 22.0, row.center().y), vec2(10.0, 10.0)),
                    if gopen { Icon::ChevronDown } else { Icon::ChevronRight },
                    if picked { Color32::WHITE } else { Tokens::text_dim() },
                );
                // A filled folder.
                let fc = pos2(r.left() + ICON_X, row.center().y);
                let fill = if ink == Tokens::text_strong() { theme::c(0xb4b3b4) } else { ink };
                p.rect_filled(Rect::from_min_max(fc + vec2(-8.0, -6.0), fc + vec2(-1.0, -2.0)), radius(2), fill);
                p.rect_filled(Rect::from_min_max(fc + vec2(-8.0, -4.0), fc + vec2(8.0, 6.5)), radius(2), fill);
                match &mut ws.history.renaming_group {
                    Some((id, text, focus)) if *id == g.id => {
                        let field = Rect::from_min_max(
                            pos2(r.left() + TEXT_X - 5.0, row.center().y - 11.0),
                            pos2(r.right() - 34.0, row.center().y + 11.0),
                        );
                        let fid = ui.scope_id().with(("history-group-rename", g.id));
                        let fresp =
                            ui.put(field, egui::TextEdit::singleline(text).id(fid).font(theme::strong(13.0)).margin(vec2(6.0, 2.0)));
                        p.rect_stroke(field.expand(1.5), radius(6), Stroke::new(2.0, Tokens::accent()), StrokeKind::Outside);
                        if *focus {
                            fresp.request_focus();
                            *focus = false;
                        }
                        let (enter, esc) = ui.input(|inp| (inp.key_pressed(egui::Key::Enter), inp.key_pressed(egui::Key::Escape)));
                        if esc {
                            ws.history.renaming_group = None;
                        } else if enter || fresp.lost_focus() {
                            group_rename = Some((g.id, text.clone()));
                        }
                    }
                    _ => {
                        // A step failing inside: the group's row gets the step's red ⚠ too.
                        // Open, the ⚠ stays on the step alone.
                        let fails =
                            !gopen && steps.iter().any(|(_, s)| s.group.as_ref().is_some_and(|h| h.id == g.id) && s.problem().is_some());
                        let x = r.left() + TEXT_X;
                        let room = row.right() - 12.0 - x - if fails { 22.0 } else { 0.0 };
                        let shown = theme::elide(&p, &g.name, theme::strong(13.0), room);
                        let name = p.text(pos2(x, row.center().y), Align2::LEFT_CENTER, shown, theme::strong(13.0), ink);
                        if fails {
                            icons::paint(
                                &p,
                                Rect::from_center_size(pos2(name.right() + 11.0, row.center().y - 0.5), vec2(13.0, 13.0)),
                                Icon::Warning,
                                Color32::WHITE,
                            );
                        }
                    }
                }
                group_clicked |= resp.clicked() || resp.double_clicked();
                if resp.double_clicked() {
                    ws.history.renaming_group = Some((g.id, g.name.clone(), true));
                } else if resp.clicked()
                    && ws.history.renaming_group.is_none()
                    && resp.interact_pointer_pos().is_some_and(|q| q.x > r.left() + 34.0)
                {
                    // The name picks the group; the chevron opens and closes it.
                    ws.history.picked_group = Some(g.id);
                } else if resp.clicked() && ws.history.renaming_group.is_none() {
                    if gopen {
                        ws.history.open_groups.remove(&g.id);
                    } else {
                        ws.history.open_groups.insert(g.id);
                    }
                } else if resp.secondary_clicked() {
                    let at = ui.input(|inp| inp.pointer.interact_pos()).unwrap_or(row.center());
                    ws.history.group_menu = Some((g.id, at));
                    ws.popup_opened_at = ws.now;
                }
                y += ROW_PITCH;
            }
            if !ws.history.open_groups.contains(&g.id) {
                continue;
            }
        }
        let indent = if step.group.is_some() { 16.0 } else { 0.0 };
        gaps.push((y - 1.0, plain(i)));
        drops.push((y - 1.0, i, step.group.as_ref().map(|g| g.id)));
        // While a sketch is edited in the past the steps after it can't be touched.
        let locked = future && !at_bp;
        if locked && !marked {
            marked = true;
            p.line_segment([pos2(left, y + 1.0), pos2(right, y + 1.0)], Stroke::new(2.0, Tokens::accent()));
            y += 6.0;
        }
        let row = Rect::from_min_size(pos2(left, y), vec2(right - left, ROW_H));
        // Rows glide when steps come and go: told apart by what they are and which of that kind they are.
        let row_key = {
            let nth = steps.iter().take_while(|(j, _)| *j < i).filter(|(_, s)| s.label == step.label && s.kind == step.kind).count();
            egui::Id::unique(("history-step", &step.label, &step.kind, step.sketch, nth))
        };
        // Its place in the whole list (unscrolled), so scrolling never glides.
        let (row_top, row_from) = (y + scroll, crate::motion::row_begin(ui));
        let open = ws.history.open == Some(i) && !future;
        // The sketch being edited, or the Mirror step a field of is.
        let lit = (sketching.is_some() && step.kind == "sketch" && step.sketch == sketching)
            || (ws.history.open == Some(i) && ws.edits_mirror_step());
        // (The open row is blue: dim text couldn't be read on it.)
        let dim = future || step.suppressed || (busy && !open) || ws.history.step_drag == Some(i);
        let text_color = if dim { Tokens::text_faint() } else { Tokens::text_strong() };
        let err_h = if open && step.problem().is_some() { ERROR_H + 8.0 } else { 0.0 };
        let feature = history::feature(&step.kind);
        let fields = feature.map_or(&[][..], |f| f.fields);
        // 26.200 opens a feature step's settings in the card at the bottom left (step_card.rs), not inline.
        let carded = feature.is_some();
        let extra = if step.kind == "extrude" { 5 } else { 0 };
        let body_rows = if open && !carded { fields.len() + extra + usize::from(step.kind == "sketch") } else { 0 };
        let block = Rect::from_min_size(
            row.min,
            vec2(row.width(), ROW_H + err_h + if body_rows > 0 { body_rows as f32 * FIELD_PITCH + 18.0 } else { 0.0 }),
        );
        // Steps are dragged to another place, or onto a group (observed: the step goes in last).
        let draggable = !locked && !future && !busy && sketching.is_none() && ws.history.renaming.is_none();
        let sense = if draggable { Sense::click_and_drag() } else { Sense::click() };
        let resp = ui.interact(row, ui.scope_id().with(("history-row", i)), sense);
        if draggable && resp.drag_started() {
            ws.history.step_drag = Some(i);
            ws.history.menu = None;
        }
        let hovered = (resp.hovered() || ui.rect_contains_pointer(row)) && !locked && !ws.history.bp_drag && ws.history.step_drag.is_none();
        if hovered && !future && !step.suppressed && step.error.is_none() {
            ws.history.hovered = Some((i, ws.now));
        }
        let hover_lit = crate::motion::lit(ui.ctx(), resp.id, hovered);
        if open && carded {
            // The step whose card is up is lit blue (s16-010).
            p.rect_filled(row, radius(6), Tokens::accent());
        } else if open {
            p.rect_filled(block, radius(6), theme::c(0x2b2b2d));
            p.rect_filled(row, radius(6), theme::c(0x37373a));
        } else if lit {
            p.rect_filled(row, radius(6), bp_row());
        } else if ws.history.picked.contains(&i) {
            p.rect_filled(row, radius(6), theme::c(0x58575d));
        } else if hover_lit > 0.0 {
            // #343334 under the pointer.
            p.rect_filled(row, radius(6), theme::c(0x343334).gamma_multiply(hover_lit));
        }
        icons::paint(
            &p,
            Rect::from_center_size(pos2(r.left() + ICON_X + indent, row.center().y), vec2(17.0, 17.0)),
            icon_for(step),
            if dim { Tokens::text_faint() } else { Tokens::text() },
        );
        let renaming = matches!(&ws.history.renaming, Some((s, ..)) if *s == i);
        if renaming {
            // Renamed in place (s14-012): a text field with the name selected; Return keeps it, Escape doesn't.
            if let Some((_, text, focus)) = &mut ws.history.renaming {
                let field = Rect::from_min_max(
                    pos2(r.left() + TEXT_X - 5.0 + indent, row.center().y - 11.0),
                    pos2(r.right() - 34.0, row.center().y + 11.0),
                );
                let id = ui.scope_id().with(("history-rename", i));
                let resp = ui.put(field, egui::TextEdit::singleline(text).id(id).font(theme::strong(13.0)).margin(vec2(6.0, 2.0)));
                p.rect_stroke(field.expand(1.5), radius(6), Stroke::new(2.0, Tokens::accent()), StrokeKind::Outside);
                if *focus {
                    resp.request_focus();
                    if let Some(mut state) = egui::TextEdit::load_state(ui.ctx(), id) {
                        state.cursor.set_char_range(Some(egui::text::CCursorRange::two(
                            egui::text::CCursor::new(0),
                            egui::text::CCursor::new(text.chars().count()),
                        )));
                        state.store(ui.ctx(), id);
                    }
                    *focus = false;
                }
                let (enter, esc) = ui.input(|inp| (inp.key_pressed(egui::Key::Enter), inp.key_pressed(egui::Key::Escape)));
                if esc {
                    ws.history.renaming = None;
                } else if enter || resp.lost_focus() {
                    rename = Some((i, text.clone()));
                }
            }
        } else {
            // Room for the error badge and the row's ⋯ button; longer names end in "…".
            let x = r.left() + TEXT_X + indent;
            let room = row.right() - 40.0 - if step.problem().is_some() { 22.0 } else { 0.0 } - x;
            let shown = theme::elide(&p, &step.label, theme::body(13.0), room);
            let name = p.text(pos2(x, row.center().y), Align2::LEFT_CENTER, shown, theme::body(13.0), text_color);
            if step.problem().is_some() {
                icons::paint(
                    &p,
                    Rect::from_center_size(pos2(name.right() + 11.0, row.center().y - 0.5), vec2(13.0, 13.0)),
                    Icon::Warning,
                    Color32::WHITE,
                );
            }
        }
        let chevron = Rect::from_center_size(pos2(r.right() - 23.0, row.center().y), vec2(10.0, 10.0));
        // A merged step has nothing to open (as observed, L17).
        // 26.200's rows have no chevrons (s16-009); only a sketch's inline Curves count is left behind it.
        if step.kind == "sketch" && open {
            icons::paint(&p, chevron, if open { Icon::ChevronDown } else { Icon::ChevronRight }, Tokens::text_dim());
        }
        let dots = pos2(r.right() - 46.0, row.center().y);
        let menu_open = ws.history.menu.is_some_and(|(s, _)| s == i);
        // No ⋯ on a hovered row (right-click opens the menu); an opened step keeps ours.
        if open || menu_open {
            p.circle_filled(dots, 6.5, if menu_open { Tokens::text() } else { Tokens::text_dim() });
            for dx in [-3.0, 0.0, 3.0] {
                p.circle_filled(dots + vec2(dx, 0.0), 1.0, Tokens::panel());
            }
        }
        let editable = !step.entries.is_empty() && !future && step.kind != "merged";
        let on_dots = (open || menu_open) && ui.input(|inp| inp.pointer.interact_pos()).is_some_and(|p| p.distance(dots) < 10.0);
        let on_chevron = ui.input(|inp| inp.pointer.interact_pos()).is_some_and(|p| p.x > chevron.left() - 8.0);
        if !renaming && resp.clicked() && on_dots && !locked {
            ws.history.menu = if menu_open { None } else { Some((i, dots + vec2(-7.0, 10.0))) };
            ws.popup_opened_at = ws.now;
        } else if !renaming && resp.secondary_clicked() && !locked {
            // A right-click on a step opens its menu where the pointer is.
            let at = ui.input(|inp| inp.pointer.interact_pos()).unwrap_or(dots);
            ws.history.menu = Some((i, at));
            ws.popup_opened_at = ws.now;
        } else if crate::tablet::menu_hold() {
            // A held pen let go: only the menu opens, not the step.
        } else if resp.clicked() && ui.input(|inp| inp.modifiers.command || inp.modifiers.shift) && step.kind != BREAKPOINT {
            // ⌘/⇧-click picks steps (several make one group); a plain click lets them go.
            if !ws.history.picked.remove(&i) {
                ws.history.picked.insert(i);
            }
        } else if resp.clicked() && editable {
            ws.history.picked.clear();
            if step.kind == "sketch" && !on_chevron {
                edit_sketch = Some(i);
            } else if open {
                super::step_card::settle_typed(ws);
                ws.history.open = None;
                ws.history.editing = None;
            } else {
                ws.open_history_step(i);
            }
        }
        y += ROW_H;
        // An imported Shapr3D project's own steps, under its Import step: listed in order, dim (they came in as the
        // model they made; only steps redone as ours, after it, can be edited).
        if !step.shapr_steps.is_empty() && y <= r.bottom() - ROW_H {
            let listed = ws.history.shapr_open == Some(i);
            let sub = Rect::from_min_size(pos2(left + 22.0, y), vec2(right - left - 22.0, 24.0));
            let sr = ui.interact(sub, ui.scope_id().with(("history-shapr", i)), Sense::click());
            if sr.hovered() {
                p.rect_filled(sub, radius(5), Tokens::row_hover());
            }
            icons::paint(
                &p,
                Rect::from_center_size(pos2(sub.left() + 10.0, sub.center().y), vec2(9.0, 9.0)),
                if listed { Icon::ChevronDown } else { Icon::ChevronRight },
                Tokens::text_dim(),
            );
            let n = step.shapr_steps.len();
            let caption = format!("{n} step{} from the .shapr file", if n == 1 { "" } else { "s" });
            p.text(pos2(sub.left() + 22.0, sub.center().y), Align2::LEFT_CENTER, caption, theme::body(12.0), Tokens::text_dim());
            if sr.clicked() {
                ws.history.shapr_open = if listed { None } else { Some(i) };
            }
            y += 26.0;
            if listed {
                for [name, op] in &step.shapr_steps {
                    if y > r.bottom() - 22.0 {
                        break;
                    }
                    let kind = shapr_kind(op);
                    let probe = HistoryStep { kind: kind.to_string(), ..Default::default() };
                    icons::paint(
                        &p,
                        Rect::from_center_size(pos2(left + 44.0, y + 11.0), vec2(14.0, 14.0)),
                        icon_for(&probe),
                        Tokens::text_faint(),
                    );
                    let shown = theme::elide(&p, &name.to_string(), theme::body(12.0), r.right() - 12.0 - (left + 58.0));
                    p.text(pos2(left + 58.0, y + 11.0), Align2::LEFT_CENTER, shown, theme::body(12.0), Tokens::text_dim());
                    y += 22.0;
                }
            }
        }
        if open {
            let lx = r.left() + 25.0;
            let rx = r.right() - 27.0;
            if let Some(err) = step.problem() {
                // As observed (s14-010): a red panel over the parameters; the reason shows when hovered.
                let panel = Rect::from_min_size(pos2(left + 4.0, y + 6.0), vec2(right - left - 8.0, ERROR_H));
                p.rect_filled(panel, radius(6), error_panel());
                icons::paint(
                    &p,
                    Rect::from_center_size(pos2(panel.left() + 15.0, panel.center().y), vec2(14.0, 14.0)),
                    Icon::Warning,
                    Color32::WHITE,
                );
                // "Fix…" (26.200, the manual's broken-dependency steps): pick the step's references again.
                let fix_at = Rect::from_min_size(pos2(panel.right() - 50.0, panel.center().y - 10.0), vec2(42.0, 20.0));
                let text = p.layout(
                    crate::i18n::tr_s("Something went wrong. Try editing or recreating this step."),
                    theme::body(12.0),
                    Tokens::text_strong(),
                    panel.width() - 40.0 - fix_at.width() - 8.0,
                );
                p.galley(pos2(panel.left() + 30.0, panel.center().y - text.size().y / 2.0), text, Tokens::text_strong());
                ui.interact(panel, ui.scope_id().with(("history-error", i)), Sense::hover()).on_hover_text(err);
                let fr = ui.interact(fix_at, ui.scope_id().with(("history-fix", i)), Sense::click());
                p.rect_filled(fix_at, radius(5), if fr.hovered() { Color32::from_white_alpha(70) } else { Color32::from_white_alpha(45) });
                p.text(fix_at.center(), Align2::CENTER_CENTER, crate::i18n::tr("Fix…"), theme::body(12.0), Color32::WHITE);
                if fr.clicked() {
                    fix = Some(i);
                }
                y += err_h;
            }
            if carded {
                y = block.bottom();
                y += ROW_PITCH - ROW_H;
                let _ = crate::motion::row_end(ui, "history", row_key, row_top, row_from);
                continue;
            }
            let mut fy = y + 12.0 + FIELD_PITCH / 2.0;
            let label = |text: &str, fy: f32| {
                p.text(pos2(lx, fy), Align2::LEFT_CENTER, crate::i18n::tr_s(text), theme::body(12.5), Tokens::text());
            };
            if step.kind == "sketch" {
                let curves = step.sketch.and_then(|id| ws.session.doc.sketch(id)).map_or(0, |s| s.entities.len());
                label("Curves", fy);
                p.text(pos2(rx, fy), Align2::RIGHT_CENTER, curves.to_string(), theme::body(11.5), Tokens::text_dim());
                fy += FIELD_PITCH;
            }
            if step.kind == "extrude" {
                p.text(pos2(lx, fy - 6.0), Align2::LEFT_CENTER, crate::i18n::tr("Profile"), theme::body(12.5), Tokens::text());
                let n = history::profile_count(step).unwrap_or(1);
                p.text(
                    pos2(lx, fy + 8.0),
                    Align2::LEFT_CENTER,
                    crate::i18n::tr_s(format!("{n} {}", if n == 1 { "face" } else { "faces" })),
                    theme::body(9.5),
                    Tokens::text_dim(),
                );
                let b = Rect::from_min_max(pos2(rx - 54.0, fy - 10.0), pos2(rx, fy + 10.0));
                p.rect_filled(b, radius(5), pill());
                p.text(b.center(), Align2::CENTER_CENTER, crate::i18n::tr("Edit…"), theme::body(12.0), Tokens::text_strong());
                fy += FIELD_PITCH;
                for (text, value) in [("Sides", "One-Sided"), ("Extent", "Distance")] {
                    label(text, fy);
                    choice(&p, rx, fy, value);
                    fy += FIELD_PITCH;
                }
            }
            for field in fields {
                label(field.label, fy);
                let value = history::value(step, field, &ws.session.doc.variables);
                let expr = history::expression(step, field).map(str::to_string);
                let f = Rect::from_min_max(pos2(rx - 93.0, fy - 9.5), pos2(rx, fy + 9.5));
                let edit_here = matches!(&ws.history.editing, Some((s, k, ..)) if *s == i && *k == field.key);
                if edit_here {
                    if let Some((_, _, text, focus)) = &mut ws.history.editing {
                        let edit_id = ui.scope_id().with(("history-field", i, field.key));
                        let resp = ui.put(f, egui::TextEdit::singleline(text).id(edit_id).font(theme::body(11.5)).margin(vec2(6.0, 2.0)));
                        if *focus {
                            resp.request_focus();
                            *focus = false;
                        }
                        let (enter, esc) = ui.input(|inp| (inp.key_pressed(egui::Key::Enter), inp.key_pressed(egui::Key::Escape)));
                        if esc {
                            ws.history.editing = None;
                        } else if enter || resp.lost_focus() {
                            match parse_value(field.kind, text, units, &ws.session.doc.variables) {
                                Some(v) => commit = Some((i, field.key, v)),
                                None => ws.history.editing = None,
                            }
                        }
                    }
                } else {
                    let fr = ui.interact(f, ui.scope_id().with(("history-field-btn", i, field.key)), Sense::click());
                    p.rect_filled(f, radius(4), Tokens::field());
                    p.rect_stroke(
                        f,
                        radius(4),
                        Stroke::new(1.0, if fr.hovered() { Tokens::text_faint() } else { Tokens::chip_border() }),
                        StrokeKind::Inside,
                    );
                    // A field following a variable shows its expression in blue.
                    let (shown, color) = match &expr {
                        Some(e) => (e.clone(), Tokens::icon_blue()),
                        None => (show_value(field.kind, value, units), Tokens::text_strong()),
                    };
                    p.text(pos2(f.left() + 7.0, fy), Align2::LEFT_CENTER, &shown, theme::body(12.0), color);
                    if fr.hovered() && expr.is_some() {
                        p.text(
                            pos2(f.left() - 6.0, fy),
                            Align2::RIGHT_CENTER,
                            show_value(field.kind, value, units),
                            theme::body(10.5),
                            Tokens::text_dim(),
                        );
                    }
                    if fr.clicked() {
                        ws.history.editing = Some((i, field.key, shown, true));
                    }
                }
                fy += FIELD_PITCH;
            }
            if step.kind == "extrude" {
                for (text, value) in [("Start", "From Profile"), ("Result", extrude_result(step))] {
                    label(text, fy);
                    choice(&p, rx, fy, value);
                    fy += FIELD_PITCH;
                }
            }
            y = block.bottom();
        }
        y += ROW_PITCH - ROW_H;
        let _ = crate::motion::row_end(ui, "history", row_key, row_top, row_from);
    }
    hidden_run(&mut hidden, &mut y);
    // The most it scrolls: the closing bar and a row's room under the last step stay in reach.
    ws.history.scroll_max = (y + scroll + ROW_PITCH + 8.0 - list_top - (r.bottom() - list_top)).max(0.0);
    gaps.push((y - 1.0, plain(all_count)));
    drops.push((y - 1.0, all_count, None));
    // The bar that closes the list: there even with nothing in History, dragged up it becomes a breakpoint.
    if !steps.iter().any(|(_, h)| h.kind == BREAKPOINT) && !ws.history.bp_drag {
        let row = Rect::from_min_size(pos2(r.left() + 10.0, y + (ROW_H - BP_H) / 2.0), vec2(r.width() - 20.0, BP_H));
        breakpoint_row(ws, ui, &p, row, None);
    }
    if ws.history.bp_drag {
        drag_breakpoint(ws, ui, &p, &gaps, left, right, plain(all_count));
    }
    if let Some(from) = ws.history.step_drag {
        drag_step(ws, ui, &p, from, &drops, &group_rows, (r.left(), left, right));
    }
    ui.set_clip_rect(unclipped);
    // The ⋯ menu, as observed (s14-004).
    if let Some((step, at)) = ws.history.menu {
        let all = ws.session.all_steps();
        let suppressed = all.get(step).is_some_and(|h| h.suppressed);
        let label = all.get(step).map(|h| h.label.clone()).unwrap_or_default();
        // The bar always closes the list, so the first entry moves it under this step.
        let group_these: Vec<usize> =
            if ws.history.picked.contains(&step) { ws.history.picked.iter().copied().collect() } else { vec![step] };
        let group_label = if group_these.len() == 1 {
            crate::i18n::tr("New Group with Selection (1 Item)").to_string()
        } else {
            crate::i18n::tr("New Group with Selection ({n} Items)").replace("{n}", &group_these.len().to_string())
        };
        // A primitive's or a sketch's step offers no Duplicate or Zoom To.
        let kind = all.get(step).map(|h| h.kind.as_str()).unwrap_or("");
        let extras = !matches!(kind, "primitive" | "sketch");
        let mut rows = vec![
            ("Move Breakpoint Here", Some(Icon::Breakpoint)),
            ("", None),
            (group_label.as_str(), Some(Icon::NewFolder)),
            (if suppressed { "Unsuppress" } else { "Suppress" }, Some(if suppressed { Icon::Unsuppress } else { Icon::Suppress })),
            ("Rename", Some(Icon::Pencil)),
        ];
        if extras {
            rows.extend([("Duplicate", Some(Icon::Pattern)), ("Zoom To", Some(Icon::Search))]);
        }
        rows.extend([("", None), ("Delete", Some(Icon::Delete))]);
        let (picked, rect) = super::popover::native_menu(ui, "history-step-menu", at, 230.0, ui.ctx().content_rect(), &rows);
        let outside =
            !ws.just_opened() && ui.input(|i| i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p)));
        if picked.is_some() || outside || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            ws.history.menu = None;
        }
        match picked.and_then(|i| rows.get(i)).map(|r| r.0) {
            Some("Move Breakpoint Here") => {
                let _ = ws.run("set_breakpoint", json!({ "before": plain(step) + 1 }));
            }
            Some("Suppress" | "Unsuppress") => {
                let _ = ws.run("suppress_step", json!({ "step": step }));
            }
            Some("Rename") => ws.history.renaming = Some((step, label, true)),
            Some("Duplicate") => duplicate_step(ws, step),
            Some("Zoom To") => {
                if let Some((min, max)) = step_bounds(ws, step) {
                    let mut c = ws.camera;
                    c.fit(min, max);
                    ws.animate_to(c);
                }
            }
            Some("Delete") => delete_step(ws, step),
            Some(l) if l == group_label => {
                let _ = ws.run("group_steps", json!({ "steps": group_these }));
                ws.history.picked.clear();
            }
            _ => {}
        }
    }
    // A group's menu (a step's entries); Ungroup too, since steps can't be dragged out yet.
    if let Some((gid, at)) = ws.history.group_menu {
        let all = ws.session.all_steps();
        let members: Vec<usize> =
            all.iter().enumerate().filter(|(_, h)| h.group.as_ref().is_some_and(|g| g.id == gid)).map(|(i, _)| i).collect();
        let name = all.iter().find_map(|h| h.group.as_ref().filter(|g| g.id == gid).map(|g| g.name.clone())).unwrap_or_default();
        let rows = [
            ("Move Breakpoint Here", None, !members.is_empty()),
            ("", None, true),
            ("Rename", None, true),
            ("Ungroup", None, true),
            ("", None, true),
            ("Delete", None, true),
        ];
        let (picked, rect) = super::popover::native_menu_with(ui, "history-group-menu", at, 200.0, ui.ctx().content_rect(), &rows);
        let outside =
            !ws.just_opened() && ui.input(|i| i.pointer.any_click() && i.pointer.interact_pos().is_some_and(|p| !rect.contains(p)));
        if picked.is_some() || outside || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
            ws.history.group_menu = None;
        }
        match picked {
            Some(0) => {
                if let Some(&last) = members.last() {
                    let _ = ws.run("set_breakpoint", json!({ "before": plain(last) + 1 }));
                }
            }
            Some(2) => ws.history.renaming_group = Some((gid, name, true)),
            Some(3) => {
                let _ = ws.run("ungroup_steps", json!({ "group": gid }));
            }
            Some(5) => {
                ws.history.open = None;
                let _ = ws.run("delete_group", json!({ "group": gid }));
            }
            _ => {}
        }
    }
    // A click anywhere else lets go of the picked group.
    if !group_clicked && ui.input(|i| i.pointer.primary_clicked()) {
        ws.history.picked_group = None;
    }
    if let Some((gid, name)) = group_rename {
        ws.history.renaming_group = None;
        let _ = ws.run("rename_group", json!({ "group": gid, "name": name }));
    }
    if let Some((step, name)) = rename {
        ws.history.renaming = None;
        let _ = ws.run("rename_step", json!({ "step": step, "name": name }));
    }
    if let Some(step) = edit_sketch {
        ws.edit_sketch_step(step);
    }
    if let Some(step) = fix {
        super::step_card::fix(ws, step);
    }
    if let Some((step, key, value)) = commit {
        ws.history.editing = None;
        let mut params = serde_json::Map::new();
        params.insert(key.to_string(), value);
        let _ = ws.run("edit_step", json!({ "step": step, "params": params }));
    }
}

/// The breakpoint's bar: a grip in the icon column to drag it by; `None` is the bar that ends the list (no breakpoint
/// yet). A breakpoint's bar shows ⓧ while hovered to take it away.
fn breakpoint_row(ws: &mut Workspace, ui: &mut Ui, p: &egui::Painter, row: Rect, index: Option<usize>) {
    p.rect_filled(row, radius(5), bp_row());
    let grip = Rect::from_center_size(pos2(row.left() + ICON_X - 10.0, row.center().y), vec2(12.0, 4.0));
    p.rect_filled(grip, radius(2), bp_grip());
    let resp = ui.interact(row, ui.scope_id().with(("history-bp", index)), Sense::click_and_drag());
    let x = pos2(row.right() - 10.0, row.center().y);
    let on_x = index.is_some() && ui.input(|i| i.pointer.interact_pos()).is_some_and(|q| q.distance(x) < 8.0);
    if let Some(index) = index
        && resp.hovered()
    {
        p.circle_filled(x, 5.0, bp_grip());
        for d in [vec2(2.0, 2.0), vec2(2.0, -2.0)] {
            p.line_segment([x - d, x + d], Stroke::new(1.2, bp_row()));
        }
        if resp.clicked() && on_x {
            let _ = ws.run("delete_step", json!({ "step": index }));
            return;
        }
    }
    if resp.drag_started() {
        ws.history.bp_drag = true;
        ws.history.menu = None;
    }
}

/// Delete in a step's menu.
pub(super) fn delete_step(ws: &mut Workspace, step: usize) {
    // The field being edited of another step stays open.
    if !ws.edits_mirror_step() || ws.history.open == Some(step) {
        ws.history.open = None;
    }
    let _ = ws.run("delete_step", json!({ "step": step }));
}

/// Dragging the breakpoint (s14-006): a see-through copy follows the pointer and a blue line shows where it lands;
/// dropping it after the last step takes it away (s14-007).
fn drag_breakpoint(ws: &mut Workspace, ui: &mut Ui, p: &egui::Painter, gaps: &[(f32, usize)], left: f32, right: f32, total: usize) {
    let Some(at) = ui.input(|i| i.pointer.interact_pos()) else { return };
    let Some(&(gy, before)) = gaps.iter().min_by(|a, b| (a.0 - at.y).abs().total_cmp(&(b.0 - at.y).abs())) else { return };
    p.line_segment([pos2(left, gy), pos2(right, gy)], Stroke::new(2.0, Tokens::accent()));
    let ghost = Rect::from_center_size(pos2((left + right) / 2.0, at.y), vec2(right - left, BP_H));
    p.rect_filled(ghost, radius(5), bp_row().gamma_multiply(0.7));
    p.rect_filled(Rect::from_center_size(pos2(ghost.left() + ICON_X - 10.0, ghost.center().y), vec2(12.0, 4.0)), radius(2), bp_grip());
    ui.ctx().request_repaint();
    if !ui.input(|i| i.pointer.primary_down()) {
        ws.history.bp_drag = false;
        let params = if before >= total { json!({}) } else { json!({ "before": before }) };
        let _ = ws.run("set_breakpoint", params);
    }
}

/// Dragging a step: the row it left is dimmed and a see-through copy follows the pointer; a blue line shows where it
/// lands, or a group's row is outlined blue when it's dropped there (it then goes in as the group's last step).
/// Dropped, the history is rebuilt in the new order (one undo step).
fn drag_step(
    ws: &mut Workspace,
    ui: &mut Ui,
    p: &egui::Painter,
    from: usize,
    drops: &[(f32, usize, Option<u32>)],
    group_rows: &[(Rect, u32)],
    (x0, left, right): (f32, f32, f32),
) {
    let all = ws.session.all_steps();
    let Some(step) = all.get(from) else {
        ws.history.step_drag = None;
        return;
    };
    let Some(at) = ui.input(|i| i.pointer.interact_pos()) else { return };
    // Onto a group's row (its middle): outlined, the step goes in last.
    let onto = group_rows.iter().find(|(row, _)| row.shrink2(vec2(0.0, ROW_H * 0.22)).contains(at)).map(|(row, id)| (*row, *id));
    let target = if let Some((row, id)) = onto {
        p.rect_stroke(row.shrink(1.0), radius(6), Stroke::new(2.0, Tokens::accent()), StrokeKind::Inside);
        let last = all.iter().rposition(|h| h.group.as_ref().is_some_and(|g| g.id == id));
        last.map(|l| (l + 1, Some(id)))
    } else if let Some(&(gy, before, group)) = drops.iter().min_by(|a, b| (a.0 - at.y).abs().total_cmp(&(b.0 - at.y).abs())) {
        let indent = if group.is_some() { 16.0 } else { 0.0 };
        p.line_segment([pos2(left + indent, gy), pos2(right, gy)], Stroke::new(2.0, Tokens::accent()));
        Some((before, group))
    } else {
        None
    };
    let ghost = Rect::from_center_size(pos2((left + right) / 2.0, at.y), vec2(right - left, ROW_H));
    p.rect_filled(ghost, radius(6), theme::c(0x343334).gamma_multiply(0.6));
    icons::paint(
        p,
        Rect::from_center_size(pos2(x0 + ICON_X, ghost.center().y), vec2(17.0, 17.0)),
        icon_for(step),
        Tokens::text().gamma_multiply(0.8),
    );
    p.text(
        pos2(x0 + TEXT_X, ghost.center().y),
        Align2::LEFT_CENTER,
        &step.label,
        theme::body(13.0),
        Tokens::text_strong().gamma_multiply(0.8),
    );
    ui.ctx().request_repaint();
    if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        ws.history.step_drag = None;
        return;
    }
    if !ui.input(|i| i.pointer.primary_down()) {
        ws.history.step_drag = None;
        let Some((before, group)) = target else { return };
        let same_group = step.group.as_ref().map(|g| g.id) == group;
        if same_group && (before == from || before == from + 1) {
            return;
        }
        let _ = ws.run("move_step", json!({ "step": from, "before": before, "group": group }));
        ws.history.open = None;
        ws.history.picked.clear();
    }
}

/// Merge Modeling Steps (observed L16–L17): what it does, Delete/Keep Sketches, Delete/Keep Variables, Merge now.
fn merge_popover(ws: &mut Workspace, ui: &mut Ui, below: egui::Pos2) {
    use super::popover::{Place, Row};
    let Some((keep_sketches, keep_vars, opened)) = ws.history.merge else { return };
    let can = ws.session.doc.history.iter().any(|h| !h.quiet) && ws.session.doc.future.is_empty() && ws.session.active_sketch.is_none();
    let move_tip = theme::key_text("⌥⇧M");
    let rows = [
        Row::Title("Merge Modeling Steps"),
        Row::Paragraph(
            "Bakes every step so far into one. Sketches stop driving bodies, and the steps can't be edited again once the project is closed.",
            3,
        ),
        Row::Choice { label: "Delete Sketches", checked: !keep_sketches, enabled: true },
        Row::Choice { label: "Keep Sketches", checked: keep_sketches, enabled: true },
        Row::Separator,
        Row::Choice { label: "Delete Variables", checked: !keep_vars, enabled: true },
        Row::Choice { label: "Keep Variables", checked: keep_vars, enabled: true },
        Row::Button(if can { "Merge now" } else { "Nothing to merge" }),
        Row::Tip(&move_tip),
    ];
    let bounds = ui.ctx().content_rect();
    let (clicked, rect) = super::popover::show_at(ui, "merge-steps", Place::Below(below), bounds, &rows);
    match clicked.map(|c| c.0) {
        Some(2) => ws.history.merge = Some((false, keep_vars, opened)),
        Some(3) => ws.history.merge = Some((true, keep_vars, opened)),
        Some(5) => ws.history.merge = Some((keep_sketches, false, opened)),
        Some(6) => ws.history.merge = Some((keep_sketches, true, opened)),
        Some(7) if can => {
            ws.history.merge = None;
            let _ = ws.run("merge_steps", serde_json::json!({ "keep_sketches": keep_sketches, "keep_variables": keep_vars }));
        }
        _ => {}
    }
    let outside = ws.now - opened > 0.15
        && ui.input(|i| i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|q| !rect.expand(4.0).contains(q)));
    if outside || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        ws.history.merge = None;
    }
}

/// Duplicate: the step's commands run again at the end of the history, as they were (a sketch's edits aren't
/// copied: they'd draw over themselves).
fn duplicate_step(ws: &mut Workspace, step: usize) {
    let Some(h) = ws.session.all_steps().get(step).cloned() else { return };
    if h.kind == "sketch" || h.entries.is_empty() {
        ws.toast("Sketches can't be duplicated: copy their curves instead");
        return;
    }
    for e in h.entries {
        ws.session.selection = e.selection.clone();
        ws.session.active_sketch = e.active_sketch;
        if let Err(err) = ws.session.execute(&e.command, &e.params) {
            ws.toast(err.to_string());
            break;
        }
    }
}

/// What a step made or changed: the bodies it created (their ids fall between the step before's and its own), the
/// body or sketch its parameters name, and the sketch a sketch step edits.
fn step_bounds(ws: &Workspace, step: usize) -> Option<(glam::DVec3, glam::DVec3)> {
    let all = ws.session.all_steps();
    let h = all.get(step)?;
    let from = all[..step].iter().rev().map(|s| s.ids).find(|i| *i > 0).unwrap_or(0);
    let doc = &ws.session.doc;
    let mut lo = glam::DVec3::splat(f64::INFINITY);
    let mut hi = glam::DVec3::splat(f64::NEG_INFINITY);
    let mut add = |q: glam::DVec3| {
        lo = lo.min(q);
        hi = hi.max(q);
    };
    let named: Vec<u64> = h
        .entries
        .iter()
        .flat_map(|e| {
            ["body", "target", "sketch"].iter().filter_map(|k| e.params.get(*k).and_then(serde_json::Value::as_u64)).collect::<Vec<_>>()
        })
        .collect();
    for b in &doc.bodies {
        if (b.id.0 >= from && b.id.0 < h.ids) || named.contains(&b.id.0) {
            for p in &b.mesh.positions {
                add(glam::DVec3::new(p[0] as f64, p[1] as f64, p[2] as f64));
            }
        }
    }
    for sk in &doc.sketches {
        if h.sketch == Some(sk.id) || named.contains(&sk.id.0) || (sk.id.0 >= from && sk.id.0 < h.ids) {
            for e in &sk.entities {
                for q in e.outline() {
                    add(sk.plane.to_world(q));
                }
            }
        }
    }
    lo.x.is_finite().then_some((lo, hi))
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod typed_tests {
    use super::*;
    use shapecraft_doc::{Units, VarKind, Variable};

    /// The History and step-card fields take the same text as the value box (#5).
    #[test]
    fn fields_store_numbers_or_expressions_that_keep_their_unit() {
        let vars = [Variable { name: "depth".into(), expr: "10".into(), kind: VarKind::Length }];
        let mm = Units::Millimeter;
        assert_eq!(parse_value(FieldKind::Length, "depth / 2", mm, &vars).unwrap(), json!("depth / 2"));
        assert_eq!(parse_value(FieldKind::Length, "(50 + 10) / 2", mm, &vars).unwrap(), json!(30.0));
        assert!((parse_value(FieldKind::Length, "1 1/2\"", mm, &vars).unwrap().as_f64().unwrap() - 38.1).abs() < 1e-9);
        assert_eq!(parse_value(FieldKind::Length, "depth + 2", Units::Inch, &vars).unwrap(), json!("depth + 2 in"));
        assert_eq!(parse_value(FieldKind::Length, "2", Units::Inch, &vars).unwrap(), json!(50.8));
        assert_eq!(parse_value(FieldKind::Angle, "90 / 4", Units::Inch, &vars).unwrap(), json!(22.5));
        assert_eq!(parse_value(FieldKind::Count, "2 * 3", mm, &vars).unwrap(), json!(6));
        assert_eq!(parse_value(FieldKind::Count, "0", mm, &vars), None);
        assert_eq!(parse_value(FieldKind::Length, "depth +", mm, &vars), None);
        assert_eq!(parse_value(FieldKind::Angle, "5 mm", mm, &vars), None);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod look_tests {
    use super::*;

    /// A 20×10×10 box (step 1) and a 15×6×6 block joined onto its side (step 3), the part outside the box at x 20..30.
    fn fixture() -> Workspace {
        let mut s = shapecraft_engine::Session::new(std::sync::Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Look");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 10]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10, "result": "new"})).unwrap();
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [15, 2], "opposite": [30, 8]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 6, "result": "union"})).unwrap();
        s.selection.clear();
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.show_history = true;
        ws
    }

    fn refresh(ws: &mut Workspace) {
        ws.refresh_step_look(&egui::Context::default());
    }

    fn made(ws: &Workspace) -> Vec<glam::DVec3> {
        ws.shown_look().map(|(_, l)| l.made.iter().flatten().copied().collect()).unwrap_or_default()
    }

    fn made_x_range(ws: &Workspace) -> (f64, f64) {
        let m = made(ws);
        assert!(!m.is_empty(), "no faces made green");
        m.iter().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.x), hi.max(p.x)))
    }

    fn made_z_max(ws: &Workspace) -> f64 {
        made(ws).iter().fold(f64::MIN, |hi, p| hi.max(p.z))
    }

    /// While a field of a Mirror step is edited all steps are listed, whatever was selected before.
    #[test]
    fn a_mirror_steps_editing_leaves_the_list_whole() {
        let mut ws = fixture();
        ws.session.execute("primitive", &json!({ "kind": "box", "length": 5, "width": 5, "height": 5 })).unwrap();
        let body = ws.session.doc.bodies.last().unwrap().id;
        ws.session.execute("mirror", &json!({ "items": [body.0], "plane": { "world": "yz" } })).unwrap();
        let step = ws.session.doc.history.len() - 1;
        let all = vec![true; step];
        ws.history.related = Some((0, vec![], Some(all)));
        assert!(step_filter(&mut ws, true, &egui::Context::default()).is_some());
        ws.open_history_step(step);
        super::super::step_card::mirror_edit(&mut ws, step, super::super::tools::MirrorField::Items);
        assert!(ws.edits_mirror_step());
        assert!(step_filter(&mut ws, true, &egui::Context::default()).is_none());
    }

    #[test]
    fn an_open_step_keeps_its_look_with_the_pointer_away() {
        let mut ws = fixture();
        ws.history.open = Some(3);
        refresh(&mut ws);
        assert_eq!(ws.shown_step(), Some(3));
        let (lo, hi) = made_x_range(&ws);
        assert!((lo - 15.0).abs() < 1e-3 && (hi - 30.0).abs() < 1e-3, "only the joined block: {lo}..{hi}");
    }

    #[test]
    fn a_made_solid_is_outlined_all_its_length() {
        let mut ws = fixture();
        ws.history.open = Some(3);
        refresh(&mut ws);
        let outline: Vec<glam::DVec3> = look(&ws).outline.iter().flatten().copied().collect();
        let (lo, hi) = outline.iter().fold((f64::MAX, f64::MIN), |(l, h), p| (l.min(p.x), h.max(p.x)));
        assert!((lo - 15.0).abs() < 1e-3 && (hi - 30.0).abs() < 1e-3, "the block's edges, inside the box too: {lo}..{hi}");
    }

    #[test]
    fn hover_wins_over_the_open_step() {
        let mut ws = fixture();
        ws.history.open = Some(3);
        ws.history.hovered = Some((1, ws.now));
        assert_eq!(ws.shown_step(), Some(1));
        ws.now += 0.2;
        assert_eq!(ws.shown_step(), Some(3), "back to the open step once the pointer leaves");
    }

    #[test]
    fn the_look_follows_an_edit() {
        let mut ws = fixture();
        ws.history.open = Some(3);
        refresh(&mut ws);
        ws.session.execute("edit_step", &json!({"step": 3, "params": {"distance": 12}})).unwrap();
        refresh(&mut ws);
        let top = made_z_max(&ws);
        assert!((top - 12.0).abs() < 1e-3, "the green follows the new height: {top}");
    }

    #[test]
    fn look_is_worked_out_once_per_revision() {
        let mut ws = fixture();
        ws.history.open = Some(3);
        refresh(&mut ws);
        let first = look(&ws).made.as_ptr();
        refresh(&mut ws);
        assert_eq!(look(&ws).made.as_ptr(), first, "kept, not made again");
    }

    /// The same project as just opened: no models kept after each step.
    fn reopened(ws: Workspace) -> Workspace {
        let s = &ws.session;
        let opened = shapecraft_engine::Session::with_document(s.kernel.clone(), s.doc.clone(), None);
        let mut ws = Workspace::new(opened, crate::settings::Settings::default());
        ws.show_history = true;
        ws
    }

    fn refresh_until_kept(ws: &mut Workspace) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        refresh(ws);
        while ws.job_running().is_some() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
            refresh(ws);
        }
        refresh(ws);
    }

    #[test]
    fn after_reopening_only_the_steps_faces_go_green() {
        let mut ws = reopened(fixture());
        ws.history.open = Some(3);
        refresh_until_kept(&mut ws);
        let (lo, hi) = made_x_range(&ws);
        assert!((lo - 15.0).abs() < 1e-3 && (hi - 30.0).abs() < 1e-3, "not the whole body: {lo}..{hi}");
    }

    #[test]
    fn models_for_an_older_history_show_nothing_wrong() {
        let mut ws = reopened(fixture());
        ws.history.open = Some(3);
        refresh(&mut ws);
        ws.session.execute("edit_step", &json!({"step": 3, "params": {"distance": 12}})).unwrap();
        refresh_until_kept(&mut ws);
        let top = made_z_max(&ws);
        assert!((top - 12.0).abs() < 1e-3, "the look is for the edited history: {top}");
    }

    /// Frames keep coming while a job runs, so its answer is taken in with the pointer at rest.
    #[test]
    fn a_running_job_asks_for_the_next_frame() {
        let mut ws = fixture();
        let ctx = egui::Context::default();
        let run = |ws: &mut Workspace| {
            let screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1400.0, 900.0)));
            let time = Some(ws.now + 1.0);
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, time, ..Default::default() }, |ui| ws.ui(ui, None));
            out.textures_delta.clear();
            out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap()
        };
        assert!((0..60).any(|_| run(&mut ws) > Duration::from_secs(1)), "the window comes to rest");
        let (answer, rx) = channel();
        let (rev, started) = (ws.session.content_revision, Instant::now());
        ws.history.running = Some(Running { job: Job::Models, rev, replayed: None, started, rx });
        assert!(run(&mut ws) <= Duration::from_millis(200));
        answer.send(Answer::default()).unwrap();
        run(&mut ws);
        assert!(ws.job_running().is_none(), "taken in by the next frame");
    }

    /// A thread that ends without an answer: the wait for it ends and the step's model counts as failed.
    #[test]
    fn a_job_that_dies_leaves_no_step_waiting() {
        let mut ws = reopened(fixture());
        ws.heavy_wait = Duration::ZERO;
        ws.history.open = Some(3);
        assert!(ws.model_before_ready(3).is_none());
        let (answer, rx) = channel();
        drop(answer);
        if let Some(running) = &mut ws.history.running {
            running.rx = rx;
        }
        ws.take_job(&egui::Context::default());
        assert!(ws.job_running().is_none() && ws.waiting_step().is_none());
        assert!(ws.model_before_failed(3));
    }

    #[test]
    fn a_failed_rebuild_is_not_tried_again_at_the_same_revision() {
        let ws = fixture();
        let mut doc = ws.session.doc.clone();
        // A step made by an older version: the history can't be replayed.
        doc.history[1].entries.clear();
        let opened = shapecraft_engine::Session::with_document(ws.session.kernel.clone(), doc, None);
        let mut ws = Workspace::new(opened, crate::settings::Settings::default());
        ws.show_history = true;
        ws.history.open = Some(3);
        refresh(&mut ws);
        assert!(ws.job_running().is_some(), "tried once");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while ws.job_running().is_some() && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
            refresh(&mut ws);
        }
        assert!(ws.job_running().is_none(), "the answer came and no second rebuild started");
        refresh(&mut ws);
        assert!(ws.job_running().is_none(), "not again at the same revision");
    }

    #[test]
    fn an_open_step_has_no_look_where_history_isnt_shown() {
        let mut ws = fixture();
        ws.history.open = Some(3);
        assert_eq!(ws.shown_step(), Some(3));
        ws.show_history = false;
        assert_eq!(ws.shown_step(), None, "History hidden");
        ws.show_history = true;
        ws.visualizing = true;
        assert_eq!(ws.shown_step(), None, "Visualize");
        ws.visualizing = false;
        ws.printing = true;
        assert_eq!(ws.shown_step(), None, "Print");
        ws.printing = false;
        ws.session.active_sketch = Some(shapecraft_doc::ItemId(1));
        assert_eq!(ws.shown_step(), None, "a sketch open");
    }

    #[test]
    fn a_selection_change_doesnt_work_the_look_out_again() {
        let mut ws = fixture();
        ws.history.open = Some(3);
        refresh(&mut ws);
        let first = look(&ws).made.as_ptr();
        let rev = ws.session.revision;
        ws.session.selection = vec![shapecraft_doc::Pick::Face { body: ws.session.doc.bodies[0].id, face: 0 }];
        ws.session.record_selection(Vec::new(), None);
        assert_ne!(ws.session.revision, rev, "a selection step");
        refresh(&mut ws);
        assert_eq!(look(&ws).made.as_ptr(), first, "kept, not made again");
    }

    /// A 4 × 4 × 10 block at x 28..32 patterned 4 times round Z, one of its copies landing in a 20 × 20 × 10 post;
    /// `result` is merged into the pattern's parameters. Returns the pattern's step.
    fn ring(result: serde_json::Value) -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(std::sync::Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Ring");
        s.execute("primitive", &json!({"kind": "box", "at": [30, 0, 0], "length": 4, "width": 4, "height": 10})).unwrap();
        let block = s.doc.bodies[0].id;
        s.execute("primitive", &json!({"kind": "box", "at": [0, 20, 0], "length": 20, "width": 20, "height": 10})).unwrap();
        let mut p = json!({"items": [block.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "count": 4});
        for (k, v) in result.as_object().unwrap() {
            p[k] = v.clone();
        }
        s.execute("pattern_circular", &p).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.show_history = true;
        (ws, step)
    }

    fn look(ws: &Workspace) -> &StepLook {
        ws.shown_look().unwrap().1
    }

    #[test]
    fn a_circular_pattern_step_looks_its_result() {
        for (result, faint, gone, was) in [
            ("new", false, false, false),
            ("union", true, false, false),
            ("subtract", false, true, false),
            ("intersect", false, false, true),
        ] {
            let (mut ws, step) = ring(json!({"result": result}));
            ws.history.open = Some(step);
            refresh(&mut ws);
            let l = look(&ws);
            assert!(!l.made.is_empty() && !l.outline.is_empty(), "{result}");
            assert_eq!(!l.faint.is_empty(), faint, "{result}: faint");
            assert_eq!(!l.gone.is_empty(), gone, "{result}: gone");
            assert_eq!(!l.was.is_empty(), was, "{result}: was");
            // New Body leaves the block as it is: nothing is drawn over it.
            if result == "new" {
                let drawn = [&l.made, &l.faint, &l.was, &l.gone];
                assert!(drawn.into_iter().flatten().flatten().all(|p| p.x < 28.0), "{result}: the block is left alone");
            }
            // What Subtract cut out of the post is outlined too, away from the block.
            if result == "subtract" {
                assert!(l.outline.iter().flatten().any(|p| p.x < 20.0), "the cut is outlined");
            }
            // The piece Intersect left of the post (x -2..2, y 28..30) keeps its edges inside the see-through post.
            if result == "intersect" {
                let corner = |p: &glam::DVec3| (p.x - 2.0).abs() < 1e-3 && (p.y - 28.0).abs() < 1e-3;
                assert!(l.outline.iter().flatten().any(corner), "the piece left is outlined");
            }
            let (lo, hi) = made_x_range(&ws);
            if result == "new" {
                // The three copies, not the block at x 28..32.
                assert!(lo < 0.0 && hi < 28.0, "{result}: {lo}..{hi}");
            } else {
                // Only the patterned block goes green.
                assert!(lo >= 28.0 - 1e-3 && hi <= 32.0 + 1e-3, "{result}: {lo}..{hi}");
            }
        }
    }

    /// A click counts as on the step where any of its look is: the copy joined on, the notch cut, the body as it was.
    #[test]
    fn a_click_on_what_a_circular_pattern_changed_is_on_its_step() {
        // The copy turned a quarter sits at x -2..2, y 28..32; the post ends at y 30 and is 10 high.
        for (result, at) in [("union", [0.0, 32.0, 5.0]), ("subtract", [0.0, 28.0, 5.0]), ("intersect", [5.0, 15.0, 10.0])] {
            let (mut ws, step) = ring(json!({"result": result}));
            assert!(on_step(&mut ws, step, glam::DVec3::from(at)), "{result}");
            assert!(!on_step(&mut ws, step, glam::DVec3::new(0.0, 0.0, 50.0)), "{result}: nowhere near");
        }
    }

    #[test]
    fn a_hovered_circular_pattern_step_looks_as_it_does_open() {
        let (mut ws, step) = ring(json!({"result": "subtract"}));
        ws.history.open = Some(step);
        refresh(&mut ws);
        let sizes = |ws: &Workspace| (look(ws).made.len(), look(ws).gone.len(), look(ws).outline.len());
        let open = sizes(&ws);
        ws.history.open = None;
        ws.history.hovered = Some((step, ws.now));
        ws.history.looks.clear();
        refresh(&mut ws);
        assert_eq!(sizes(&ws), open);
    }

    #[test]
    fn a_merged_circular_pattern_looks_like_union() {
        let (mut ws, step) = ring(json!({"merge": true}));
        ws.history.open = Some(step);
        refresh(&mut ws);
        assert!(!look(&ws).faint.is_empty() && look(&ws).gone.is_empty());
    }

    /// A 4 × 4 × 10 block at x -2..2 patterned once 10 mm along X, its copy (x 8..12) reaching halfway into a
    /// 20 × 20 × 10 post at x 10..30; `extra` is merged into the pattern's parameters. Returns the pattern's step.
    fn lane_step(extra: serde_json::Value) -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(std::sync::Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Lane");
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 4, "width": 4, "height": 10})).unwrap();
        let block = s.doc.bodies[0].id;
        s.execute("primitive", &json!({"kind": "box", "at": [20, 0, 0], "length": 20, "width": 20, "height": 10})).unwrap();
        let mut p = json!({"items": [block.0], "direction": [1, 0, 0], "spacing": 10, "count": 2});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        s.execute("pattern", &p).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.show_history = true;
        (ws, step)
    }

    #[test]
    fn a_linear_pattern_step_looks_its_result() {
        for (result, faint, gone, was) in [
            ("new", false, false, false),
            ("union", true, false, false),
            ("subtract", false, true, false),
            ("intersect", false, false, true),
        ] {
            let (mut ws, step) = lane_step(json!({"result": result}));
            ws.history.open = Some(step);
            refresh(&mut ws);
            let l = look(&ws);
            assert!(!l.made.is_empty() && !l.outline.is_empty(), "{result}");
            assert_eq!(!l.faint.is_empty(), faint, "{result}: faint");
            assert_eq!(!l.gone.is_empty(), gone, "{result}: gone");
            assert_eq!(!l.was.is_empty(), was, "{result}: was");
            if result == "new" {
                let drawn = [&l.made, &l.faint, &l.was, &l.gone];
                assert!(drawn.into_iter().flatten().flatten().all(|p| p.x > 2.0), "{result}: the block is left alone");
            }
            if result == "subtract" {
                assert!(l.outline.iter().flatten().any(|p| p.x > 9.0), "the cut is outlined");
            }
            // The piece Intersect left of the post (x 10..12, y -2..2) keeps its edges inside the see-through post.
            if result == "intersect" {
                let corner = |p: &glam::DVec3| (p.x - 12.0).abs() < 1e-3 && (p.y - 2.0).abs() < 1e-3;
                assert!(l.outline.iter().flatten().any(corner), "the piece left is outlined");
            }
            let (lo, hi) = made_x_range(&ws);
            if result == "new" {
                assert!(lo >= 8.0 - 1e-3 && hi <= 12.0 + 1e-3, "{result}: the copy, {lo}..{hi}");
            } else {
                assert!(lo >= -2.0 - 1e-3 && hi <= 2.0 + 1e-3, "{result}: only the block, {lo}..{hi}");
            }
        }
    }

    /// A click counts as on the step where any of its look is: the copy joined on, the notch cut, the post as it was.
    #[test]
    fn a_click_on_what_a_linear_pattern_changed_is_on_its_step() {
        for (result, at) in [("union", [8.0, 0.0, 5.0]), ("subtract", [11.0, 2.0, 5.0]), ("intersect", [25.0, 0.0, 10.0])] {
            let (mut ws, step) = lane_step(json!({"result": result}));
            assert!(on_step(&mut ws, step, glam::DVec3::from(at)), "{result}");
            assert!(!on_step(&mut ws, step, glam::DVec3::new(0.0, 0.0, 50.0)), "{result}: nowhere near");
        }
    }

    #[test]
    fn a_merged_linear_pattern_looks_like_union() {
        let (mut ws, step) = lane_step(json!({"merge": true}));
        ws.history.open = Some(step);
        refresh(&mut ws);
        assert!(!look(&ws).faint.is_empty() && look(&ws).gone.is_empty());
    }

    /// A bar cut by its own copy, no other body reached: the bar is both what is patterned and what is cut.
    #[test]
    fn a_circular_pattern_cutting_its_own_body_still_has_a_look() {
        let mut s = shapecraft_engine::Session::new(std::sync::Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Bar");
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 12, "width": 4, "height": 10})).unwrap();
        let bar = s.doc.bodies[0].id;
        let p = json!({"items": [bar.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "count": 2, "angle": 90, "result": "subtract"});
        s.execute("pattern_circular", &p).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.show_history = true;
        ws.history.open = Some(step);
        refresh(&mut ws);
        assert!(!look(&ws).gone.is_empty() && !look(&ws).made.is_empty());
    }

    #[test]
    fn a_reopened_circular_pattern_gets_its_look_once_models_are_made_again() {
        let (ws, step) = ring(json!({"result": "union"}));
        let mut ws = reopened(ws);
        // (Under the pointer: open, its canvas tool's own model would be made first.)
        ws.history.hovered = Some((step, ws.now));
        refresh_until_kept(&mut ws);
        assert!(!look(&ws).faint.is_empty());
    }

    /// The same with the step open, in whole frames: the model before it comes first, then the models after every step.
    #[test]
    fn an_open_reopened_circular_pattern_gets_its_look_once_models_are_made_again() {
        let (ws, step) = ring(json!({"result": "union"}));
        let mut ws = reopened(ws);
        ws.open_history_step(step);
        let ctx = egui::Context::default();
        let until = Instant::now() + Duration::from_secs(30);
        while ws.shown_look().is_none_or(|(_, l)| l.faint.is_empty()) {
            assert!(Instant::now() < until, "its look never came");
            let screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1400.0, 900.0)));
            let time = Some(ws.now + 0.05);
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, time, ..Default::default() }, |ui| ws.ui(ui, None));
            out.textures_delta.clear();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(ws.tool.opened_step().map(|(i, _)| i), Some(step), "its handles are there too");
        assert!(!look(&ws).made.is_empty());
    }

    use super::super::step_card::background_tests::{Opened, just_opened, patterned, wait_for_job};

    /// A 20 × 20 × 10 block with a hole cut by a small box, and another box repeated along X, just opened.
    fn cut_and_patterned() -> Opened {
        let mut s = shapecraft_engine::Session::new(std::sync::Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Looks");
        for (at, size) in [([0, 0, 0], 20), ([0, 0, 0], 6), ([0, 40, 0], 4)] {
            s.execute("primitive", &json!({"kind": "box", "at": at, "length": size, "width": size, "height": 10})).unwrap();
        }
        let ids: Vec<u64> = s.doc.bodies.iter().map(|b| b.id.0).collect();
        s.execute("subtract", &json!({"target": ids[0], "tools": [ids[1]]})).unwrap();
        s.execute("pattern", &json!({"items": [ids[2]], "direction": [1, 0, 0], "spacing": 10, "count": 3})).unwrap();
        s.selection.clear();
        just_opened(s, |_| {})
    }

    /// The same with the models after each step kept, and jobs waited for.
    fn with_kept_models() -> Opened {
        let mut ws = cut_and_patterned();
        assert!(ws.start_job(Job::Models));
        wait_for_job(&mut ws);
        assert!(ws.session.step_result(pattern_step(&ws)).is_some());
        ws
    }

    fn step_of(ws: &Workspace, kind: &str) -> usize {
        ws.session.all_steps().iter().position(|h| h.kind == kind).unwrap()
    }

    fn subtract_step(ws: &Workspace) -> usize {
        step_of(ws, "subtract")
    }

    fn pattern_step(ws: &Workspace) -> usize {
        step_of(ws, "pattern")
    }

    fn hover(ws: &mut Workspace, step: usize) {
        ws.history.hovered = Some((step, ws.now));
        refresh(ws);
    }

    fn looking(ws: &Workspace) -> Option<usize> {
        ws.job_running().and_then(|(job, _)| if let Job::Look(i) = job { Some(*i) } else { None })
    }

    #[test]
    fn hovering_a_row_works_out_its_look_off_this_thread() {
        let mut ws = with_kept_models();
        let step = subtract_step(&ws);
        hover(&mut ws, step);
        assert!(ws.shown_look().is_none(), "nothing yet, and nothing worked out here");
        assert_eq!(looking(&ws), Some(step));
        let shown = ws.card_shown().unwrap();
        assert_eq!(shown.label, format!("Preparing {}", ws.session.all_steps()[step].label));
        assert!(!shown.cancel && !ws.working_card_up());
        wait_for_job(&mut ws);
        refresh(&mut ws);
        assert!(!look(&ws).gone.is_empty());
        assert!(ws.card_shown().is_none());
    }

    #[test]
    fn a_look_is_kept_for_each_step() {
        let mut ws = with_kept_models();
        let (a, b) = (subtract_step(&ws), pattern_step(&ws));
        for s in [a, b] {
            hover(&mut ws, s);
            wait_for_job(&mut ws);
        }
        for s in [a, b, a] {
            hover(&mut ws, s);
            assert!(ws.job_running().is_none(), "still kept");
            assert_eq!(ws.shown_look().map(|(i, _)| i), Some(s));
            assert!(ws.card_shown().is_none());
        }
    }

    #[test]
    fn a_look_that_lands_for_a_row_no_longer_hovered_is_kept_not_shown() {
        let mut ws = with_kept_models();
        let (a, b) = (subtract_step(&ws), pattern_step(&ws));
        hover(&mut ws, a);
        ws.now += 0.2;
        ws.history.hovered = Some((b, ws.now));
        wait_for_job(&mut ws);
        assert!(ws.history.looks.contains_key(&a));
        assert!(ws.shown_look().is_none());
        refresh(&mut ws);
        assert_eq!(looking(&ws), Some(b), "the row under the pointer is next");
    }

    /// Rows the pointer has left get no work of their own.
    #[test]
    fn a_row_the_pointer_left_is_not_worked_on() {
        let mut ws = with_kept_models();
        let (a, b) = (subtract_step(&ws), pattern_step(&ws));
        let slot = ws.history.hold_slot();
        hover(&mut ws, a);
        assert_eq!(ws.preparing_step().map(|(i, _)| i), Some(a), "it waits its turn");
        hover(&mut ws, b);
        assert_eq!(ws.preparing_step().map(|(i, _)| i), Some(b));
        ws.now += 0.2;
        assert!(ws.preparing_step().is_none(), "the pointer left");
        drop(slot);
        refresh(&mut ws);
        refresh(&mut ws);
        assert!(ws.job_running().is_none() && ws.history.looks.is_empty());
    }

    #[test]
    fn an_edit_forgets_the_looks() {
        let mut ws = with_kept_models();
        let (a, b) = (subtract_step(&ws), pattern_step(&ws));
        for s in [a, b] {
            hover(&mut ws, s);
            wait_for_job(&mut ws);
        }
        assert_eq!(ws.history.looks.len(), 2);
        ws.history.hovered = None;
        ws.session.execute("edit_step", &json!({"step": b, "params": {"count": 4}})).unwrap();
        refresh(&mut ws);
        assert!(ws.history.looks.is_empty());
    }

    #[test]
    fn a_look_made_for_an_older_history_is_dropped() {
        let mut ws = with_kept_models();
        let (a, b) = (subtract_step(&ws), pattern_step(&ws));
        hover(&mut ws, a);
        assert_eq!(looking(&ws), Some(a));
        ws.session.execute("edit_step", &json!({"step": b, "params": {"count": 4}})).unwrap();
        wait_for_job(&mut ws);
        assert!(ws.history.looks.is_empty());
    }

    /// In a project just opened the models come first: one wait, from when the pointer came to the row.
    #[test]
    fn the_card_is_up_while_the_models_are_made_first() {
        let mut ws = cut_and_patterned();
        let step = subtract_step(&ws);
        hover(&mut ws, step);
        assert!(matches!(ws.job_running(), Some((Job::Models, _))));
        let since = ws.preparing_step().unwrap().1;
        assert!(ws.card_shown().unwrap().label.starts_with("Preparing "));
        wait_for_job(&mut ws);
        refresh(&mut ws);
        assert_eq!(looking(&ws), Some(step));
        assert_eq!(ws.preparing_step(), Some((step, since)));
        wait_for_job(&mut ws);
        refresh(&mut ws);
        assert!(ws.card_shown().is_none() && !look(&ws).gone.is_empty());
    }

    #[test]
    fn a_short_wait_for_a_look_shows_no_card() {
        let mut ws = with_kept_models();
        let slot = ws.history.hold_slot();
        ws.heavy_wait = Duration::from_secs(3600);
        let step = subtract_step(&ws);
        hover(&mut ws, step);
        assert!(ws.shown_look().is_none() && ws.card_shown().is_none());
        drop(slot);
    }

    /// The history can't be replayed: the card goes as soon as the models are known not to come, while the touched bodies
    /// are still looked for, and nothing starts again.
    #[test]
    fn a_look_that_cant_be_made_ends_the_card() {
        let mut ws = just_opened(patterned(), |doc| doc.history[0].entries.clear());
        let step = ws.session.all_steps().len() - 1;
        hover(&mut ws, step);
        assert!(matches!(ws.job_running(), Some((Job::Models, _))) && ws.card_shown().is_some());
        wait_for_job(&mut ws);
        hover(&mut ws, step);
        assert!(matches!(ws.job_running(), Some((Job::Touches, _))));
        assert!(ws.preparing_step().is_none() && ws.card_shown().is_none());
        wait_for_job(&mut ws);
        hover(&mut ws, step);
        assert!(ws.job_running().is_none() && ws.card_shown().is_none(), "nothing goes on starting");
    }

    /// A step that only moved a body has no look of its own: its whole result shows, worked out once.
    #[test]
    fn a_step_without_a_look_is_tried_once() {
        let mut ws = with_kept_models();
        let body = ws.session.doc.bodies[0].id.0;
        ws.session.execute("translate", &json!({"items": [body], "by": [50, 0, 0]})).unwrap();
        let step = ws.session.all_steps().len() - 1;
        hover(&mut ws, step);
        assert_eq!(looking(&ws), Some(step));
        wait_for_job(&mut ws);
        for _ in 0..3 {
            hover(&mut ws, step);
            assert!(ws.job_running().is_none() && ws.card_shown().is_none());
        }
        assert!(look(&ws).made.is_empty() && look(&ws).gone.is_empty());
        assert!(ws.session.step_result(step).is_some_and(|m| !m.is_empty()));
    }

    #[test]
    fn nothing_is_on_a_step_until_its_look_is_there() {
        let mut ws = with_kept_models();
        let step = subtract_step(&ws);
        // On the wall of the hole.
        let at = glam::DVec3::new(3.0, 0.0, 5.0);
        assert!(!on_step(&mut ws, step, at));
        assert_eq!(looking(&ws), Some(step));
        wait_for_job(&mut ws);
        assert!(on_step(&mut ws, step, at));
    }

    /// A Ø40 × 30 cylinder with a rib on its +X side, the rib's faces repeated 6 times round Z.
    #[test]
    fn a_circular_pattern_of_faces_goes_green_where_it_added() {
        let mut s = shapecraft_engine::Session::new(std::sync::Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Ribbed");
        s.execute("primitive", &json!({"kind": "cylinder", "diameter": 40, "height": 30})).unwrap();
        s.execute("primitive", &json!({"kind": "box", "at": [20.5, 0, 5], "length": 3, "width": 2, "height": 20})).unwrap();
        let (a, b) = (s.doc.bodies[0].id.0, s.doc.bodies[1].id.0);
        s.execute("union", &json!({"target": a, "tools": [b]})).unwrap();
        let v = s.execute("inspect", &json!({})).unwrap().value;
        let faces = v["bodies"][0]["faces"].as_array().unwrap();
        let rib: Vec<u64> =
            faces.iter().filter(|f| f["center"][0].as_f64().is_some_and(|x| x > 19.0)).map(|f| f["face"].as_u64().unwrap()).collect();
        let body = s.doc.bodies[0].id;
        s.execute("pattern_circular", &json!({"body": body.0, "faces": rib, "origin": [0, 0, 0], "axis": [0, 0, 1], "count": 6})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let whole = s.doc.bodies[0].mesh.indices.len() / 3;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.show_history = true;
        ws.history.open = Some(step);
        refresh(&mut ws);
        let green = look(&ws).made.len();
        assert!(green > 0 && green < whole, "the new ribs, not the whole body: {green} of {whole}");
        assert!(!look(&ws).outline.is_empty());
    }

    #[test]
    fn a_hovered_sketch_step_draws_its_curves_in_black() {
        use shapecraft_render::{Overlay, Rgba};
        let mut ws = fixture();
        let black = |ws: &Workspace| {
            let line = |o: &&Overlay| matches!(o, Overlay::Line { color, width, .. } if *color == Rgba::hex(0x000000) && *width == 1.0);
            ws.overlays().iter().filter(line).count()
        };
        assert_eq!(black(&ws), 0);
        ws.history.hovered = Some((0, ws.now));
        assert!(!ws.session.doc.sketches[0].visible);
        assert_eq!(black(&ws), 4, "a hidden sketch");
        ws.session.doc.sketches[0].visible = true;
        assert_eq!(black(&ws), 4, "a shown one");
        ws.session.active_sketch = Some(ws.session.doc.sketches[1].id);
        assert_eq!(black(&ws), 0, "with a sketch open");
        ws.session.active_sketch = None;
        ws.history.hovered = Some((1, ws.now));
        assert_eq!(black(&ws), 0, "another kind of step");
        ws.history.hovered = Some((0, ws.now));
        ws.session.doc.history[0].suppressed = true;
        assert_eq!(black(&ws), 0, "a suppressed step");
    }

    #[test]
    fn no_look_for_a_sketch_or_suppressed_step() {
        let mut ws = fixture();
        ws.history.open = Some(2);
        assert_eq!(ws.shown_step(), None, "a sketch step");
        ws.session.execute("suppress_step", &json!({"step": 3})).unwrap();
        ws.history.open = Some(3);
        assert_eq!(ws.shown_step(), None, "a suppressed step");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod scroll_tests {
    use super::*;
    use egui::{Rect, pos2, vec2};

    fn frame(ctx: &egui::Context, ws: &mut Workspace, events: Vec<egui::Event>) {
        let input =
            egui::RawInput { screen_rect: Some(Rect::from_min_size(pos2(0.0, 0.0), vec2(1400.0, 700.0))), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| ws.ui(ui, None));
        out.textures_delta.clear();
    }

    /// Forty steps don't fit in History: the wheel over the list scrolls it down to the last one and back, and
    /// stops at both ends (users couldn't reach the later steps of a long project).
    #[test]
    fn a_long_history_scrolls() {
        let mut s = shapecraft_engine::Session::new(std::sync::Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Long");
        for k in 0..40 {
            s.execute("primitive", &json!({"kind": "box", "at": [k * 20, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
        }
        s.selection.clear();
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.show_history = true;
        let ctx = egui::Context::default();
        for _ in 0..3 {
            frame(&ctx, &mut ws, Vec::new());
        }
        assert!(ws.history.scroll_max > 200.0, "40 rows overflow: {}", ws.history.scroll_max);
        assert_eq!(ws.history.scroll, 0.0);
        // Over the History column, near the right edge of the window.
        let at = pos2(1400.0 - 120.0, 400.0);
        let wheel = |dy: f32| {
            vec![
                egui::Event::PointerMoved(at),
                egui::Event::MouseWheel {
                    unit: egui::MouseWheelUnit::Point,
                    delta: vec2(0.0, dy),
                    modifiers: egui::Modifiers::NONE,
                    phase: egui::TouchPhase::Move,
                    source: egui::MouseWheelSource::Wheel,
                },
            ]
        };
        frame(&ctx, &mut ws, wheel(-120.0));
        assert!((ws.history.scroll - 120.0).abs() < 1e-3, "scrolled down: {}", ws.history.scroll);
        for _ in 0..40 {
            frame(&ctx, &mut ws, wheel(-200.0));
        }
        assert_eq!(ws.history.scroll, ws.history.scroll_max, "stops at the last step");
        for _ in 0..40 {
            frame(&ctx, &mut ws, wheel(200.0));
        }
        assert_eq!(ws.history.scroll, 0.0, "and back at the top");
    }
}
