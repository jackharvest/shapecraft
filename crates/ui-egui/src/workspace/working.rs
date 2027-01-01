//! Heavy steps off the window's thread (#59). Some steps (Offset Face first) can take minutes, or on some parts far
//! longer, on a slow processor; run on the thread that draws the window, the desktop decides the app has hung. They
//! run on a fork of the session instead, as imports do. A step that's done within a moment lands the same frame, as
//! before; a longer one shows a small card with Cancel while the window keeps drawing, and its fork takes the
//! session's place when it ends. Live previews of those steps work the same way, with a time limit, and the newest
//! value is worked out once the one before is back.

use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError, channel};
use std::time::{Duration, Instant};

use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::Value;
use shapecraft_doc::Document;
use shapecraft_engine::{EngineError, Outcome, Session};

use super::tools::{OffsetKind, Tool};
use super::{Preview, Workspace};
use crate::theme::{self, Tokens, radius};

/// The steps that run off the window's thread: the pulled tools whose kernel work can run long on a slow processor.
pub(crate) const HEAVY: &[&str] = &["offset_face", "shell", "fillet", "chamfer", "thread", "loft", "fill", "move_edge"];
/// The History edits that rebuild the model from their step on: a late edit of a long history, or of an import's
/// steps, runs many steps again. They work off the window's thread the same way (but are no live step: the next
/// tool starts its own).
pub(crate) const HISTORY_EDITS: &[&str] = &["edit_step", "suppress_step", "delete_step", "set_breakpoint", "set_variable"];
/// How long the window waits for a step before it shows the card and lets it finish in the background.
// In tests a step is always done inline unless a test asks for the background (`heavy_wait` zero): on a slow test
// machine 150 ms isn't always enough, and a step gone to the background fails tests that expect its result.
pub(super) const WAIT_INLINE: Duration = if cfg!(test) { Duration::from_secs(20) } else { Duration::from_millis(150) };
/// The same for a live preview: the drag keeps its feel when previews are quick (in tests, inline as above).
pub(super) const PREVIEW_INLINE: Duration = if cfg!(test) { Duration::from_secs(20) } else { Duration::from_millis(60) };
/// A preview that takes longer than this is given up (the value can still be applied, with Cancel at hand).
const PREVIEW_LIMIT_S: f64 = 20.0;
/// The least time between two rebuilds of a History step while its handle is pulled.
const STEP_PREVIEW_GAP_S: f64 = 0.08;

type Done = (Session, Result<Outcome, EngineError>);

/// A heavy step running in the background.
pub struct Working {
    id: &'static str,
    /// A pulled tool's step (the next pull amends it), as against a History edit.
    live: bool,
    label: String,
    started: Instant,
    rx: Receiver<Done>,
    /// What the step was asked (for a report if it fails).
    params: Value,
}

/// What the Working card shows: what is worked on, since when, and whether it can be canceled.
pub(super) struct CardShown {
    pub(super) label: String,
    started: Instant,
    pub(super) cancel: bool,
}

/// What a preview thread sends back: the document, and a pulled History step's look as rebuilt.
type Made = (Result<Document, EngineError>, Option<(usize, super::history::StepLook)>);

fn landed(key: String, at: f64, (doc, look): Made) -> Preview {
    Preview { look, ..Preview::new(key, at, doc) }
}

/// A live preview being worked out in the background: its key and where the document comes back.
pub(crate) struct PreviewJob {
    key: String,
    rx: Receiver<Made>,
    /// When it started (the window's clock): a pulled History step's next rebuild counts its gap from here.
    started: f64,
}

/// How long a failed step may go on looking for a value that works, and how many it tries.
const ADVICE_BUDGET: Duration = Duration::from_millis(800);
const ADVICE_TRIES: usize = 7;

/// After a wall, radius or distance that didn't work: a smaller one that does, rounded down to read well and tried
/// as written (`None` when none is found in time). Only a step being applied asks, never a live preview.
fn working_value(s: &mut Session, id: &str, params: &Value, amend: bool) -> Option<String> {
    let key = match id {
        "shell" => "thickness",
        "fillet" if params.get("radius2").is_none_or(Value::is_null) => "radius",
        "chamfer" if params.get("distance2").is_none_or(Value::is_null) => "distance",
        "offset_face" if params.get("distance_type").and_then(Value::as_str).is_none_or(|t| OffsetKind::from_param(t).is_some()) => {
            "distance"
        }
        _ => return None,
    };
    // What changes nothing: 0, for a total how far apart its faces are now, for a round face the size it has.
    let kind = params.get("distance_type").and_then(Value::as_str).filter(|_| id == "offset_face").and_then(OffsetKind::from_param);
    let start = match kind {
        None | Some(OffsetKind::Offset) => 0.0,
        Some(kind) => {
            let number = |v: &Value| v.as_u64().and_then(|n| u32::try_from(n).ok());
            let body = s.doc.body(shapecraft_doc::ItemId(params.get("body")?.as_u64()?))?;
            let face = number(params.get("faces")?.get(0)?)?;
            match kind {
                OffsetKind::Total => {
                    let opposite = number(params.get("opposite")?.get("face")?)?;
                    shapecraft_engine::cmd::face_gap(s.kernel.as_ref(), body, face, opposite).ok()?
                }
                OffsetKind::Diameter => 2.0 * shapecraft_engine::cmd::round_size(s, body, face)?.0,
                _ => shapecraft_engine::cmd::round_size(s, body, face)?.0,
            }
        }
    };
    let asked = params.get(key)?.as_f64().filter(|v| v.is_finite() && v.abs() > 1e-6)?;
    let units = s.doc.units;
    let until = Instant::now() + ADVICE_BUDGET;
    let mut works = |v: f64| {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        let mut p = params.clone();
        p[key] = serde_json::json!(v);
        s.kernel.time_limit(Some(left.as_secs_f64()));
        let ok = if amend { s.preview_amend(id, &p) } else { s.preview(id, &p) }.is_ok();
        s.kernel.time_limit(None);
        Some(ok)
    };
    let (mut good, mut bad) = (start, asked);
    for _ in 0..ADVICE_TRIES {
        let mid = (good + bad) / 2.0;
        match works(mid) {
            Some(true) => good = mid,
            Some(false) => bad = mid,
            None => break,
        }
    }
    // Nothing on the way worked: the value that changes nothing is no advice.
    if good == start {
        return None;
    }
    // Two figures in the project's unit, away from what didn't work.
    let shown = good / units.scale();
    let step = 10f64.powf(shown.abs().log10().floor() - 1.0);
    let rounded = if asked < start { (shown / step).ceil() } else { (shown / step).floor() } * step * units.scale();
    works(rounded)?.then(|| shapecraft_doc::format_length(rounded, units))
}

impl Workspace {
    /// Runs a heavy step (`amend`: in place of the last one) on a fork. Some(result) when it was done within a
    /// moment (the session already holds it), None while it goes on in the background.
    pub(crate) fn run_heavy(&mut self, id: &'static str, params: Value, amend: bool) -> Option<Result<Outcome, EngineError>> {
        let mut fork = self.session.fork();
        let asked = params.clone();
        let (tx, rx) = channel();
        self.session.kernel.cancel(false);
        // SHAPECRAFT_HEAVY_DELAY_MS (debug builds): the step waits first, to see the card on a quick part.
        let delay = if cfg!(debug_assertions) {
            std::env::var("SHAPECRAFT_HEAVY_DELAY_MS").ok().and_then(|v| v.parse::<u64>().ok()).unwrap_or(0).min(60_000)
        } else {
            0
        };
        let spawned = std::thread::Builder::new().name(format!("step {id}")).spawn(move || {
            std::thread::sleep(Duration::from_millis(delay));
            fork.kernel.cancellable(true);
            let out = if amend { fork.amend(id, &params) } else { fork.execute(id, &params) };
            let out = out.map_err(|e| match working_value(&mut fork, id, &params, amend) {
                Some(v) => EngineError::NotAvailable(format!("{}. Try {v}.", e.to_string().trim_end_matches('.'))),
                None => e,
            });
            let _ = tx.send((fork, out));
        });
        if let Err(e) = spawned {
            return Some(Err(EngineError::NotAvailable(format!("couldn't start working: {e}"))));
        }
        match rx.recv_timeout(self.heavy_wait) {
            Ok((fork, out)) => {
                if out.is_ok() {
                    self.session = fork;
                }
                Some(out)
            }
            Err(RecvTimeoutError::Timeout) => {
                let label = if HISTORY_EDITS.contains(&id) {
                    "Rebuilding the History".to_string()
                } else {
                    shapecraft_engine::cmd::find(id).map_or(id, |c| c.label).to_string()
                };
                log::info!("{label}: working on it in the background");
                self.working = Some(Working { id, live: HEAVY.contains(&id), label, started: Instant::now(), rx, params: asked });
                None
            }
            Err(RecvTimeoutError::Disconnected) => Some(Err(EngineError::Panicked(id.to_string()))),
        }
    }

    /// Takes a finished background step in. Returns true while one is still running.
    pub(super) fn poll_working(&mut self, ctx: &egui::Context) -> bool {
        let Some(w) = &self.working else { return false };
        match w.rx.try_recv() {
            Err(TryRecvError::Empty) => {
                ctx.request_repaint_after(Duration::from_millis(100));
                true
            }
            Err(TryRecvError::Disconnected) => {
                self.working = None;
                self.toast("The step stopped without a result");
                false
            }
            Ok((fork, out)) => {
                let Some(w) = self.working.take() else { return false };
                match out {
                    Ok(out) => {
                        // A selection noted meanwhile raised the revision too: the step's result still counts as new, for
                        // autosave and whatever else goes by it.
                        let seen = self.session.revision;
                        self.session = fork;
                        self.session.revision = self.session.revision.max(seen + 1);
                        self.remember(w.id);
                        self.say_note(&out.value);
                        if w.live {
                            self.live_step = Some(self.session.revision);
                        } else {
                            self.live_step = None;
                        }
                        self.preview = None;
                    }
                    Err(EngineError::NotAvailable(m) | EngineError::BadParams(m)) => self.fail_toast(w.id, &w.params, m),
                    Err(e) => self.fail_toast(w.id, &w.params, e.to_string()),
                }
                false
            }
        }
    }

    /// Cancel: the kernel stops at its next check, and whatever the step still sends back is dropped.
    pub(super) fn cancel_working(&mut self) {
        if let Some(w) = self.working.take() {
            // (Every kernel in the process hears it: in tests it would stop the steps of the ones running beside.)
            if !cfg!(test) {
                self.session.kernel.cancel(true);
            }
            log::info!("{}: canceled after {:.1} s", w.label, w.started.elapsed().as_secs_f32());
            self.toast(format!("{} canceled", w.label));
            self.preview = None;
        }
    }

    /// The Working card, for a step at work in the background, else an open step that waits for the model before it, else
    /// a hovered row that waits for its look (nothing to cancel: it goes with the pointer).
    pub(super) fn card_shown(&self) -> Option<CardShown> {
        if let Some(w) = &self.working {
            return Some(CardShown { label: w.label.clone(), started: w.started, cancel: true });
        }
        let (verb, (i, started), cancel) = match (self.opening_step(), self.preparing_step()) {
            (Some(opening), _) => ("Opening", opening, true),
            (None, preparing) => ("Preparing", preparing?, false),
        };
        let doc = &self.session.doc;
        let step = doc.history.iter().chain(&doc.future).nth(i)?;
        Some(CardShown { label: format!("{verb} {}", step.label), started, cancel })
    }

    /// Whether the Working card is up and holds the clicks and the keys (a hovered row's doesn't).
    pub(crate) fn working_card_up(&self) -> bool {
        self.working.is_some() || self.opening_step().is_some()
    }

    /// Cancel for a step that is opening: it closes, and the model is as it was when it opened (edits made since are
    /// taken back). The job runs on: what it makes is there for the next step opened.
    pub(super) fn cancel_opening(&mut self) {
        self.undo_open_step();
        self.history.open = None;
        self.history.editing = None;
        self.card.step_tool_for = None;
        if self.tool.opened_step().is_some() {
            self.tool = super::tools::Tool::Idle;
            self.numeric = None;
        }
    }

    /// The live preview of a heavy step: worked out on a fork with a time limit. The document shows as soon as it's
    /// back; until then the last one stays.
    pub(super) fn heavy_preview(&mut self, id: &'static str, params: &Value, key: String) {
        if let Some(job) = &self.preview_job {
            match job.rx.try_recv() {
                Ok(made) => {
                    let (key, started) = (job.key.clone(), job.started);
                    self.preview_job = None;
                    self.preview = Some(landed(key, started, made));
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => self.preview_job = None,
            }
        }
        if self.preview.as_ref().is_some_and(|p| p.key == key) {
            return;
        }
        // A History step pulled: at most one rebuild every 80 ms (the caller starts none while a release rebuilds).
        if id == "edit_step" && self.preview.as_ref().is_some_and(|p| self.now - p.computed_at < STEP_PREVIEW_GAP_S) {
            self.step_preview_due = true;
            return;
        }
        let mut fork = self.session.fork_for_preview();
        let amend = self.is_live();
        let params = params.clone();
        let step = params.get("step").and_then(Value::as_u64).and_then(|s| usize::try_from(s).ok()).filter(|_| id == "edit_step");
        // While an opened Offset Face step's faces are edited the later steps stay out of what shows.
        let alone = matches!(&self.tool, Tool::OffsetFace(t) if t.editing.is_some());
        let (tx, rx) = channel();
        let spawned = std::thread::Builder::new().name(format!("preview {id}")).spawn(move || {
            fork.kernel.time_limit(Some(PREVIEW_LIMIT_S));
            let doc = if amend { fork.preview_amend(id, &params) } else { fork.preview(id, &params) };
            // A pulled History step's look, from the model as rebuilt: the preview put the old document back, while
            // the models kept after each step are already the rebuilt ones.
            let look = match (&doc, step) {
                (Ok(d), Some(step)) => {
                    fork.doc = d.clone();
                    super::history::step_look(&fork, step).map(|l| (step, l))
                }
                _ => None,
            };
            let doc = doc.map(|d| {
                // (None: it is the last step.)
                let Some(mut after) = step.filter(|_| alone).and_then(|step| fork.model_before(step + 1)) else { return d };
                super::step_card::shown_as_now(&mut after, &d);
                fork.carry_paint(&mut after, &d, &[]);
                after
            });
            fork.kernel.time_limit(None);
            let _ = tx.send((doc, look));
        });
        if spawned.is_err() {
            return;
        }
        match rx.recv_timeout(PREVIEW_INLINE) {
            Ok(made) => self.preview = Some(landed(key, self.now, made)),
            Err(_) => self.preview_job = Some(PreviewJob { key, rx, started: self.now }),
        }
    }

    /// Whether a live preview is still being worked out (the view keeps drawing meanwhile).
    pub(crate) fn preview_pending(&self) -> bool {
        self.preview_job.is_some() || self.step_preview_due
    }
}

/// The card while a step works in the background, or one waits for its model or its look: what's running, for how long,
/// and Cancel (Escape too) where there is something to cancel. The model stays in view behind it.
pub(super) fn card(ws: &mut Workspace, ui: &mut Ui, full: Rect) {
    let Some(CardShown { label, started, cancel }) = ws.card_shown() else { return };
    let secs = started.elapsed().as_secs_f32();
    let r = Rect::from_center_size(pos2(full.center().x, full.bottom() - 150.0), vec2(320.0, 92.0));
    let p = ui.painter().clone();
    p.rect_filled(r.translate(vec2(0.0, 5.0)), radius(12), Color32::from_black_alpha(80));
    p.rect_filled(r, radius(12), Tokens::panel());
    p.rect_stroke(r, radius(12), Stroke::new(1.0, Tokens::panel_border()), StrokeKind::Inside);
    // A turning arc, as on the import screen.
    let c = pos2(r.left() + 34.0, r.top() + 32.0);
    p.circle_stroke(c, 11.0, Stroke::new(3.0, Tokens::chip()));
    let start = secs * 4.0;
    let arc: Vec<egui::Pos2> = (0..=16)
        .map(|k| {
            let a = start + k as f32 / 16.0 * 1.6;
            c + vec2(a.cos(), a.sin()) * 11.0
        })
        .collect();
    p.add(egui::Shape::line(arc, Stroke::new(3.0, Tokens::accent())));
    p.text(
        pos2(r.left() + 58.0, r.top() + 24.0),
        Align2::LEFT_CENTER,
        crate::i18n::tr_s(format!("{label}…")),
        theme::strong(14.0),
        Tokens::text_strong(),
    );
    let took =
        if secs < 60.0 { format!("Working for {secs:.0} s") } else { format!("Working for {:.0} min {:.0} s", secs / 60.0, secs % 60.0) };
    p.text(pos2(r.left() + 58.0, r.top() + 43.0), Align2::LEFT_CENTER, took, theme::body(12.0), Tokens::text_dim());
    ui.ctx().request_repaint();
    if !cancel {
        return;
    }
    let b = Rect::from_min_max(pos2(r.right() - 96.0, r.bottom() - 38.0), pos2(r.right() - 14.0, r.bottom() - 12.0));
    let resp = ui.interact(b, ui.scope_id().with("working-cancel"), Sense::click());
    p.rect_filled(b, radius(7), if resp.hovered() { Tokens::button_hover() } else { Tokens::button() });
    p.text(b.center(), Align2::CENTER_CENTER, crate::i18n::tr("Cancel"), theme::strong(13.0), Tokens::text_strong());
    if resp.clicked() || ui.input(|i| i.key_pressed(egui::Key::Escape)) {
        // The card had this frame's keys, though it may have come up only now: Escape does nothing else.
        ws.popup_had_keys = true;
        if ws.working.is_some() {
            ws.cancel_working();
        } else {
            ws.cancel_opening();
        }
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::Arc;

    /// A 20 mm block and the face on top of it.
    fn block() -> (Workspace, u64, u32) {
        let mut s = Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Heavy");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        let v = s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 20})).unwrap().value;
        let body = v["body"].as_u64().unwrap();
        let b = s.doc.body(shapecraft_doc::ItemId(body)).unwrap().shape.clone();
        let top =
            (0..s.kernel.face_count(&b).unwrap()).find(|f| s.kernel.face_plane(&b, *f).unwrap().is_some_and(|p| p.normal.z > 0.9)).unwrap();
        (Workspace::new(s, crate::settings::Settings::default()), body, top)
    }

    fn volume(ws: &Workspace) -> f64 {
        let b = &ws.session.doc.bodies[0];
        ws.session.kernel.mass_props(&b.shape).unwrap().volume
    }

    /// A wall or a radius that's too big says one that works, and that one does.
    #[test]
    fn a_failed_step_says_a_value_that_works() {
        for (id, params, key) in [
            ("shell", json!({"thickness": 12}), "thickness"),
            ("fillet", json!({"radius": 35, "edges": [0]}), "radius"),
            ("chamfer", json!({"distance": 35, "edges": [0]}), "distance"),
        ] {
            let (mut ws, body, top) = block();
            ws.heavy_wait = Duration::from_secs(20);
            let mut params = params;
            params["body"] = json!(body);
            if id == "shell" {
                params["faces"] = json!([top]);
            }
            assert!(!ws.run_live(id, params.clone(), false), "{id} is too big");
            let said = ws.toasts.last().map(|t| t.text.clone()).unwrap_or_default();
            let v: f64 = said.rsplit_once("Try ").and_then(|(_, t)| t.split(' ').next()?.parse().ok()).unwrap_or_else(|| panic!("{said}"));
            assert!(v > 1.0, "{said}");
            params[key] = json!(v);
            assert!(ws.run_live(id, params, false), "{id}: {v} works");
        }
    }

    /// A total that doesn't work says one that does, not one below what the faces are apart.
    #[test]
    fn a_failed_total_says_one_that_works() {
        let (mut ws, body, _) = block();
        ws.heavy_wait = Duration::from_secs(20);
        // A square hole through the block's side: its top can't come down past the hole's floor.
        ws.run("sketch", json!({"plane": "xz"})).unwrap();
        ws.run("rectangle", json!({"corner": [6, 6], "opposite": [14, 14]})).unwrap();
        let sketch = ws.session.active_sketch.unwrap().0;
        ws.run("extrude", json!({"sketch": sketch, "region": 0, "distance": 60, "sides": "symmetric", "result": "subtract"})).unwrap();
        let shape = ws.session.doc.bodies[0].shape.clone();
        let face = |up: f64, z: f64| {
            (0..ws.session.kernel.face_count(&shape).unwrap())
                .find(|f| {
                    ws.session
                        .kernel
                        .face_plane(&shape, *f)
                        .unwrap()
                        .is_some_and(|p| p.normal.z * up > 0.9 && (p.origin.z - z).abs() < 1e-6)
                })
                .unwrap()
        };
        let mut p = json!({"body": body, "faces": [face(1.0, 20.0)], "distance": 5, "distance_type": "total", "opposite": {"body": body, "face": face(-1.0, 0.0)}});
        assert!(!ws.run_live("offset_face", p.clone(), false), "below the hole");
        let said = ws.toasts.last().map(|t| t.text.clone()).unwrap_or_default();
        let v: f64 = said.rsplit_once("Try ").and_then(|(_, t)| t.split(' ').next()?.parse().ok()).unwrap_or_else(|| panic!("{said}"));
        assert!(v > 5.0 && v < 20.0, "{said}");
        p["distance"] = json!(v);
        assert!(ws.run_live("offset_face", p, false), "{v} works");
    }

    /// A 20 mm block with a 10 mm hole through it, and the hole's wall.
    fn holed_block() -> (Workspace, u64, u32) {
        let mut s = Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Heavy");
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
        let block = s.doc.bodies[0].id;
        s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 10, "height": 20})).unwrap();
        let rod = s.doc.bodies.iter().find(|b| b.id != block).unwrap().id;
        s.execute("subtract", &json!({"target": block.0, "tools": [rod.0]})).unwrap();
        s.selection.clear();
        let faces = s.kernel.face_count(&s.doc.bodies[0].shape).unwrap();
        let wall = (0..faces).find(|&f| s.face_radius(block, f).is_some()).unwrap();
        (Workspace::new(s, crate::settings::Settings::default()), block.0, wall)
    }

    /// A diameter or a radius that doesn't work says one that does, between it and the size the face has.
    #[test]
    fn a_failed_diameter_says_one_that_works() {
        for (kind, per_mm) in [("diameter", 2.0), ("radius", 1.0)] {
            let (mut ws, body, wall) = holed_block();
            ws.heavy_wait = Duration::from_secs(20);
            // Wider than the block.
            let mut p = json!({"body": body, "faces": [wall], "distance": 20.0 * per_mm, "distance_type": kind});
            assert!(!ws.run_live("offset_face", p.clone(), false), "past the block's sides");
            let said = ws.toasts.last().map(|t| t.text.clone()).unwrap_or_default();
            let v: f64 = said.rsplit_once("Try ").and_then(|(_, t)| t.split(' ').next()?.parse().ok()).unwrap_or_else(|| panic!("{said}"));
            assert!(v > 5.0 * per_mm && v < 20.0 * per_mm, "{said}");
            p["distance"] = json!(v);
            assert!(ws.run_live("offset_face", p, false), "{v} works");
        }
    }

    /// With nothing found on the way, the size the hole already has isn't offered.
    #[test]
    fn no_advice_is_the_value_there_is_now() {
        let (ws, body, wall) = holed_block();
        let mut s = ws.session;
        // No radius on the way to a wall this far out works either.
        let p = json!({"body": body, "faces": [wall], "distance": 1e9, "distance_type": "radius"});
        assert_eq!(working_value(&mut s, "offset_face", &p, false), None);
    }

    /// The selection let go while a step works raises the revision as the step does: what lands must still be seen as a
    /// change (a lesson waited for a Union that was there, and autosave would have passed it by).
    #[test]
    fn a_step_that_lands_after_a_selection_change_has_a_revision_of_its_own() {
        let (mut ws, body, _) = block();
        ws.session.execute("primitive", &json!({"kind": "box", "at": [10, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
        let other = ws.session.doc.bodies.iter().find(|b| b.id.0 != body).unwrap().id;
        ws.session.selection = vec![shapecraft_doc::Pick::Body { body: other }];
        let mut w = Window::default();
        w.frame(&mut ws, Vec::new());
        ws.heavy_wait = Duration::ZERO;
        let before = ws.session.revision;
        assert!(ws.run_off_thread("union", json!({"target": body, "tools": [other.0]})).is_none() && ws.working.is_some());
        ws.session.execute("deselect_all", &json!({})).unwrap();
        ws.session.revision = ws.session.revision.max(before + 1);
        let seen = ws.session.revision;
        while ws.poll_working(&egui::Context::default()) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(ws.session.doc.bodies.len(), 1);
        assert!(ws.session.revision > seen, "{} after {seen}", ws.session.revision);
    }

    /// A step that works says nothing.
    #[test]
    fn a_good_step_gets_no_advice() {
        let (mut ws, body, top) = block();
        ws.heavy_wait = Duration::from_secs(20);
        assert!(ws.run_live("shell", json!({"body": body, "faces": [top], "thickness": 2}), false));
        assert!(ws.toasts.is_empty());
    }

    /// #59: a quick Offset Face lands at once, as before; pulled again it replaces its own step.
    #[test]
    fn a_quick_offset_lands_the_same_frame() {
        let (mut ws, body, top) = block();
        assert!(ws.run_live("offset_face", json!({"body": body, "faces": [top], "distance": 5}), false));
        assert!(ws.working.is_none());
        assert!((volume(&ws) - 20.0 * 20.0 * 25.0).abs() < 1e-3);
        let steps = ws.session.undo_depth();
        assert!(ws.run_live("offset_face", json!({"body": body, "faces": [top], "distance": 2}), false));
        assert_eq!(ws.session.undo_depth(), steps, "a second pull amends the first");
        assert!((volume(&ws) - 20.0 * 20.0 * 22.0).abs() < 1e-3);
    }

    /// #59: one that takes longer goes on in the background: the window keeps going, edits wait, and the result
    /// takes the session's place once it's back.
    #[test]
    fn a_long_offset_finishes_in_the_background() {
        let (mut ws, body, top) = block();
        ws.heavy_wait = Duration::ZERO;
        assert!(ws.run_live("offset_face", json!({"body": body, "faces": [top], "distance": 5}), false));
        // Nothing else edits the project meanwhile (the fork's result would replace it).
        if ws.working.is_some() {
            assert!(ws.run("select_all", json!({})).is_none());
        }
        let ctx = egui::Context::default();
        let until = Instant::now() + Duration::from_secs(30);
        while ws.poll_working(&ctx) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ws.working.is_none());
        assert!((volume(&ws) - 20.0 * 20.0 * 25.0).abs() < 1e-3);
        assert_eq!(ws.live_step, Some(ws.session.revision), "the next pull amends it");
    }

    /// #59: Shell, Fillet and Chamfer go the same way: each finishes in the background when it takes a while, and a
    /// second pull of the same tool replaces its step.
    #[test]
    fn shell_fillet_and_chamfer_work_in_the_background_too() {
        let finish = |ws: &mut Workspace| {
            let ctx = egui::Context::default();
            let until = Instant::now() + Duration::from_secs(60);
            while ws.poll_working(&ctx) && Instant::now() < until {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(ws.working.is_none());
        };
        let (mut ws, body, top) = block();
        ws.heavy_wait = Duration::ZERO;
        assert!(ws.run_live("shell", json!({"body": body, "faces": [top], "thickness": 2}), false));
        finish(&mut ws);
        let solid = 20.0 * 20.0 * 20.0;
        assert!((volume(&ws) - (solid - 16.0 * 16.0 * 18.0)).abs() < 1e-3, "{}", volume(&ws));
        let steps = ws.session.undo_depth();
        assert!(ws.run_live("shell", json!({"body": body, "faces": [top], "thickness": 1}), false));
        finish(&mut ws);
        assert_eq!(ws.session.undo_depth(), steps, "a second pull amends the first");
        assert!((volume(&ws) - (solid - 18.0 * 18.0 * 19.0)).abs() < 1e-3, "{}", volume(&ws));

        for (id, key) in [("fillet", "radius"), ("chamfer", "distance")] {
            let (mut ws, body, _) = block();
            ws.heavy_wait = Duration::ZERO;
            assert!(ws.run_live(id, json!({"body": body, key: 2, "edges": [0]}), false));
            finish(&mut ws);
            let v = volume(&ws);
            assert!(v < solid - 0.5 && v > solid * 0.95, "{id}: {v}");
        }
    }

    /// A step preview that lands a while after it started counts as made when it started, so the next one's 80 ms
    /// gap isn't added on top of a slow rebuild.
    #[test]
    fn a_late_step_preview_counts_from_when_it_started() {
        let (mut ws, _, _) = block();
        let (tx, rx) = channel();
        ws.preview_job = Some(PreviewJob { key: "k".into(), rx, started: 1.0 });
        tx.send((Ok(ws.session.doc.clone()), None)).unwrap();
        ws.now = 1.5;
        ws.heavy_preview("edit_step", &json!({}), "k".into());
        assert_eq!(ws.preview.as_ref().map(|p| p.computed_at), Some(1.0));
    }

    /// A History edit that takes a while goes on in the background like a heavy step, lands once it's back, is one
    /// undo, and leaves no live step for the next tool to amend.
    #[test]
    fn a_history_edit_finishes_in_the_background() {
        let (mut ws, _, _) = block();
        let undo = ws.session.undo_depth();
        ws.heavy_wait = Duration::ZERO;
        assert!(ws.run("edit_step", json!({"step": 1, "params": {"distance": 10}})).is_some() || ws.working.is_some());
        if ws.working.is_some() {
            assert!(ws.run("select_all", json!({})).is_none(), "nothing else edits the project meanwhile");
        }
        let ctx = egui::Context::default();
        let until = Instant::now() + Duration::from_secs(30);
        while ws.poll_working(&ctx) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ws.working.is_none());
        assert!((volume(&ws) - 20.0 * 20.0 * 10.0).abs() < 1e-3, "{}", volume(&ws));
        assert_eq!(ws.live_step, None);
        assert_eq!(ws.session.undo_depth(), undo + 1);
        ws.session.execute("undo", &json!({})).unwrap();
        assert!((volume(&ws) - 20.0 * 20.0 * 20.0).abs() < 1e-3);
    }

    /// #59, last step: a Union that takes a while goes on in the background behind the card, lands once it's
    /// back, puts the tool down at once, and is one undo.
    #[test]
    fn a_boolean_finishes_in_the_background() {
        let (mut ws, first, _) = block();
        ws.session.execute("sketch", &json!({"plane": "xy"})).unwrap();
        ws.session.execute("rectangle", &json!({"corner": [10, 10], "opposite": [30, 30]})).unwrap();
        let k = ws.session.active_sketch.unwrap().0;
        let v = ws.session.execute("extrude", &json!({"sketch": k, "region": 0, "distance": 20, "result": "new"})).unwrap().value;
        let second = v["body"].as_u64().unwrap();
        let undo = ws.session.undo_depth();
        ws.heavy_wait = Duration::ZERO;
        let ids = [shapecraft_doc::ItemId(first), shapecraft_doc::ItemId(second)];
        use crate::workspace::tools::{BooleanTool, Tool};
        ws.tool = Tool::Boolean(BooleanTool { op: "union", targets: ids.to_vec(), tools: Vec::new(), keep: 0 });
        ws.commit_tool();
        assert!(matches!(ws.tool, Tool::Idle), "the tool is put down while the union works");
        let ctx = egui::Context::default();
        let until = Instant::now() + Duration::from_secs(30);
        while ws.poll_working(&ctx) && Instant::now() < until {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ws.working.is_none());
        assert_eq!(ws.session.doc.bodies.len(), 1, "joined");
        assert!((volume(&ws) - (8000.0 + 8000.0 - 2000.0)).abs() < 1e-3, "{}", volume(&ws));
        assert_eq!(ws.session.undo_depth(), undo + 1);
    }

    use crate::workspace::history::Job;
    use crate::workspace::step_card::{self, background_tests::*};
    use crate::workspace::tools::Tool;

    fn step_of_kind(ws: &Workspace, kind: &str) -> usize {
        ws.session.all_steps().iter().position(|h| h.kind == kind).unwrap()
    }

    /// The pattern step open with its handles, waiting for its model again after a change of the history.
    fn refreshing() -> (Opened, usize) {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        ws.open_history_step(step);
        frame(&mut ws);
        wait_for_job(&mut ws);
        frame(&mut ws);
        assert!(matches!(ws.tool, Tool::Pattern(_)));
        forget_models(&mut ws, |doc| doc.history[step].entries[0].params["count"] = json!(5));
        (ws, step)
    }

    /// Frames of the whole window, 1400 × 900.
    #[derive(Default)]
    struct Window {
        ctx: egui::Context,
        time: f64,
    }

    impl Window {
        /// Draws a frame and says how soon the window wants the next one.
        fn frame(&mut self, ws: &mut Workspace, events: Vec<egui::Event>) -> Duration {
            let screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1400.0, 900.0)));
            self.time += 0.05;
            let input = egui::RawInput { screen_rect, events, time: Some(self.time), ..Default::default() };
            let mut out = self.ctx.run_ui(input, |ui| ws.ui(ui, None));
            out.textures_delta.clear();
            out.viewport_output.values().map(|v| v.repaint_delay).min().unwrap()
        }

        fn click(&mut self, ws: &mut Workspace, pos: egui::Pos2) {
            let button = |pressed| egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            };
            self.frame(ws, vec![egui::Event::PointerMoved(pos)]);
            self.frame(ws, vec![button(true)]);
            self.frame(ws, vec![button(false)]);
            self.frame(ws, Vec::new());
        }
    }

    fn press(key: egui::Key) -> Vec<egui::Event> {
        vec![egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE }]
    }

    #[test]
    fn a_step_that_waits_for_its_model_shows_the_working_card_with_its_name() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        ws.open_history_step(step);
        assert_eq!(step_card::carded_step(&ws), None, "not even before it is asked for");
        frame(&mut ws);
        let shown = ws.card_shown().unwrap();
        assert_eq!(shown.label, format!("Opening {}", ws.session.all_steps()[step].label));
        assert!(shown.cancel);
        assert_eq!(step_card::carded_step(&ws), None, "the step's own card waits");
        wait_for_job(&mut ws);
        frame(&mut ws);
        assert!(ws.card_shown().is_none());
        assert_eq!(step_card::carded_step(&ws), Some(step));
        assert!(matches!(ws.tool, Tool::Pattern(_)));
    }

    /// Until the wait has lasted a moment there is no card at all, neither the step's nor the Working card.
    #[test]
    fn a_short_wait_shows_no_card() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        let slot = ws.history.hold_slot();
        ws.heavy_wait = Duration::from_secs(3600);
        ws.open_history_step(step);
        frame(&mut ws);
        assert!(ws.waiting_step().is_some() && ws.opening_step().is_none());
        assert!(ws.card_shown().is_none() && !ws.working_card_up());
        assert_eq!(step_card::carded_step(&ws), None);
        drop(slot);
    }

    #[test]
    fn a_step_that_waits_behind_another_job_shows_the_card() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        assert!(ws.start_job(Job::Models));
        ws.open_history_step(step);
        frame(&mut ws);
        assert!(matches!(ws.job_running(), Some((Job::Models, _))));
        assert_eq!(ws.opening_step().map(|(i, _)| i), Some(step));
        assert!(ws.card_shown().is_some_and(|c| c.label.starts_with("Opening ")));
    }

    #[test]
    fn a_history_edit_still_says_rebuilding_the_history() {
        let (mut ws, ..) = block();
        ws.heavy_wait = Duration::ZERO;
        assert!(ws.run_heavy("edit_step", json!({"step": 1, "params": {"distance": 10}}), false).is_none());
        let shown = ws.card_shown().unwrap();
        assert_eq!((shown.label.as_str(), shown.cancel), ("Rebuilding the History", true));
        while ws.poll_working(&egui::Context::default()) {
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(ws.card_shown().is_none());
    }

    /// Both at once: the edit's card shows, and the step's once the edit is over.
    #[test]
    fn an_edit_at_work_shows_before_an_opening_step() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        ws.open_history_step(step);
        let slot = ws.history.hold_slot();
        frame(&mut ws);
        let (tx, rx) = channel();
        let label = "Rebuilding the History".to_string();
        ws.working = Some(Working { id: "edit_step", live: false, label, started: Instant::now(), rx, params: json!({}) });
        assert!(ws.opening_step().is_some());
        assert_eq!(ws.card_shown().unwrap().label, "Rebuilding the History");
        // Its Cancel is the edit's: the step goes on opening.
        Window::default().frame(&mut ws, press(egui::Key::Escape));
        assert!(ws.working.is_none());
        assert_eq!(ws.history.open, Some(step));
        assert!(ws.card_shown().unwrap().label.starts_with("Opening "));
        drop((tx, slot));
    }

    #[test]
    fn cancel_closes_the_step_and_it_stays_closed_when_the_model_lands() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        ws.open_history_step(step);
        frame(&mut ws);
        ws.cancel_opening();
        assert!(ws.card_shown().is_none());
        assert!(ws.job_running().is_some(), "the job runs on");
        wait_for_job(&mut ws);
        frame(&mut ws);
        assert_eq!(ws.history.open, None);
        assert!(matches!(ws.tool, Tool::Idle));
        assert!(ws.card_shown().is_none());
        // What it made is there for the next time.
        ws.open_history_step(step);
        frame(&mut ws);
        assert!(ws.card_shown().is_none() && matches!(ws.tool, Tool::Pattern(_)));
    }

    #[test]
    fn cancel_with_the_tool_up_closes_the_step_and_changes_nothing() {
        let (mut ws, step) = refreshing();
        frame(&mut ws);
        assert!(ws.card_shown().is_some_and(|c| c.label.starts_with("Opening ")));
        assert_eq!(step_card::carded_step(&ws), Some(step), "its card stays where it is");
        let before = (params(&ws, step), ws.session.undo_depth(), ws.session.content_revision);
        ws.history.editing = Some((step, "count", "5".into(), false));
        ws.cancel_opening();
        assert!(matches!(ws.tool, Tool::Idle) && ws.history.editing.is_none());
        wait_for_job(&mut ws);
        frame(&mut ws);
        assert_eq!((ws.history.open, matches!(ws.tool, Tool::Idle)), (None, true));
        assert_eq!((params(&ws, step), ws.session.undo_depth(), ws.session.content_revision), before);
        assert!(ws.toasts.is_empty());
    }

    /// Escape on the card closes the step and does nothing else, even in the very frame the card comes up.
    #[test]
    fn escape_on_the_card_only_closes_the_step() {
        for frames_before in [0, 1, 3] {
            let mut ws = patterned_opened();
            let step = last_step(&ws);
            let body = ws.session.doc.bodies[0].id;
            ws.session.selection = vec![shapecraft_doc::Pick::Body { body }];
            let slot = ws.history.hold_slot();
            let mut w = Window::default();
            // (The change of selection is noted first.)
            w.frame(&mut ws, Vec::new());
            ws.open_history_step(step);
            for _ in 0..frames_before {
                w.frame(&mut ws, Vec::new());
            }
            let undo = ws.session.undo_depth();
            w.frame(&mut ws, press(egui::Key::Escape));
            assert_eq!(ws.history.open, None, "{frames_before}");
            assert_eq!(ws.session.selection.len(), 1, "{frames_before}: the selection stays");
            assert_eq!((ws.session.undo_depth(), ws.toasts.len()), (undo, 0), "{frames_before}");
            drop(slot);
        }
    }

    #[test]
    fn a_click_on_the_cards_cancel_closes_the_step() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        let slot = ws.history.hold_slot();
        let mut w = Window::default();
        ws.open_history_step(step);
        w.frame(&mut ws, Vec::new());
        // 320 × 92 around the middle, 150 above the bottom; Cancel in its lower right corner.
        w.click(&mut ws, pos2(700.0 + 160.0 - 55.0, 750.0 + 46.0 - 25.0));
        assert_eq!(ws.history.open, None);
        drop(slot);
    }

    /// Behind the card the step's tool takes no key and no click, on the canvas or on a button.
    #[test]
    fn the_card_holds_keys_and_clicks_while_the_tool_is_up() {
        let (mut ws, step) = refreshing();
        let slot = ws.history.hold_slot();
        let mut w = Window::default();
        for _ in 0..3 {
            w.frame(&mut ws, Vec::new());
        }
        assert!(ws.working_card_up());
        let before = (params(&ws, step), ws.session.undo_depth(), ws.session.content_revision);
        for key in [egui::Key::Enter, egui::Key::Backspace, egui::Key::Num5, egui::Key::E] {
            w.frame(&mut ws, press(key));
        }
        w.frame(&mut ws, vec![egui::Event::Text("5".into())]);
        for x in (300..1400).step_by(100) {
            for y in [200.0, 450.0, 600.0, 870.0] {
                w.click(&mut ws, pos2(x as f32, y));
            }
        }
        assert!(ws.working_card_up() && ws.numeric.is_none());
        assert_eq!(ws.tool.opened_step().map(|(i, _)| i), Some(step));
        assert_eq!(ws.history.open, Some(step));
        assert_eq!((params(&ws, step), ws.session.undo_depth(), ws.session.content_revision), before);
        drop(slot);
    }

    /// It says so once each time the step is opened, not again after an edit.
    #[test]
    fn a_step_whose_model_cant_be_made_opens_without_handles() {
        let mut ws = just_opened(patterned(), |doc| doc.history[0].entries.clear());
        let step = last_step(&ws);
        let said = |ws: &Workspace| ws.toasts.iter().filter(|t| t.text.contains("opens without handles")).count();
        ws.open_history_step(step);
        frame(&mut ws);
        assert_eq!(said(&ws), 0, "not known yet");
        wait_for_job(&mut ws);
        for _ in 0..3 {
            frame(&mut ws);
        }
        assert!(ws.card_shown().is_none());
        assert_eq!(step_card::carded_step(&ws), Some(step));
        assert!(matches!(ws.tool, Tool::Idle));
        assert!(ws.model_before_failed(step));
        assert_eq!(said(&ws), 1);
        assert!(ws.toasts[0].text.starts_with(&ws.session.all_steps()[step].label));
        // An edit of the open step: tried again, said no more.
        forget_models(&mut ws, |doc| doc.history[step].entries[0].params["count"] = json!(4));
        frame(&mut ws);
        wait_for_job(&mut ws);
        frame(&mut ws);
        assert!(ws.model_before_failed(step));
        assert_eq!(said(&ws), 1);
        ws.history.open = None;
        frame(&mut ws);
        ws.open_history_step(step);
        frame(&mut ws);
        assert_eq!(said(&ws), 2, "opened again");
    }

    /// The open step shows its card only: nothing waits for a model, and nothing is said.
    fn assert_only_its_card(ws: &Workspace, step: usize, when: &str) {
        assert_eq!(step_card::carded_step(ws), Some(step), "{when}");
        assert!(matches!(ws.tool, Tool::Idle), "{when}");
        assert!(ws.card_shown().is_none() && ws.waiting_step().is_none(), "{when}");
        assert!(ws.toasts.is_empty(), "{when}: {}", ws.toasts[0].text);
    }

    /// Behind the breakpoint there is no model before a step: it opens at once with its card, whatever runs.
    #[test]
    fn a_step_behind_the_breakpoint_opens_at_once_with_only_its_card() {
        for busy in [false, true] {
            let mut ws = patterned_opened();
            let step = last_step(&ws);
            ws.session.execute("set_breakpoint", &json!({"before": step})).unwrap();
            // (The breakpoint takes a row of its own.)
            let step = step + 1;
            assert_eq!(ws.session.all_steps()[step].kind, "pattern");
            let slot = busy.then(|| ws.history.hold_slot());
            ws.open_history_step(step);
            assert_only_its_card(&ws, step, "before the first frame");
            for _ in 0..3 {
                frame(&mut ws);
                assert_only_its_card(&ws, step, if busy { "another job runs" } else { "the slot is free" });
                assert_eq!(ws.job_running().is_some(), busy, "no model is asked for");
            }
            drop(slot);
        }
    }

    /// The breakpoint moved above the open row: the same, though the row holds a step that has handles elsewhere.
    #[test]
    fn a_breakpoint_moved_above_the_open_row_leaves_its_card() {
        for busy in [false, true] {
            let mut ws = patterned_opened();
            // The box, which has only a card. The breakpoint's own row moves the fillet before it down to its place.
            let row = step_of_kind(&ws, "primitive");
            ws.open_history_step(row);
            frame(&mut ws);
            let slot = busy.then(|| ws.history.hold_slot());
            ws.session.execute("set_breakpoint", &json!({"before": row - 1})).unwrap();
            assert_eq!(ws.session.all_steps()[row].kind, "fillet");
            assert_only_its_card(&ws, row, "before the first frame");
            for _ in 0..3 {
                frame(&mut ws);
                assert_only_its_card(&ws, row, if busy { "another job runs" } else { "the slot is free" });
                assert_eq!(ws.job_running().is_some(), busy, "no model is asked for");
            }
            drop(slot);
        }
    }

    #[test]
    fn a_step_that_needs_no_earlier_model_opens_at_once() {
        let mut ws = patterned_opened();
        let step = step_of_kind(&ws, "extrude");
        ws.open_history_step(step);
        frame(&mut ws);
        assert!(ws.card_shown().is_none());
        assert_eq!(step_card::carded_step(&ws), Some(step));
    }

    /// The pointer on the row of `step`, which waits for its look behind another job.
    #[allow(clippy::panic)]
    fn preparing(ws: &mut Workspace, w: &mut Window, step: usize) -> egui::Pos2 {
        for y in (60..880).step_by(8) {
            let row = pos2(1300.0, y as f32);
            w.frame(ws, vec![egui::Event::PointerMoved(row)]);
            w.frame(ws, Vec::new());
            if ws.history.hovered.is_some_and(|(i, seen)| i == step && seen == ws.now) {
                w.frame(ws, Vec::new());
                assert!(ws.card_shown().is_some_and(|c| c.label.starts_with("Preparing ") && !c.cancel));
                return row;
            }
        }
        panic!("no row for step {step}");
    }

    /// The card for a hovered row is only a picture: clicks and keys go where they always do.
    #[test]
    fn the_card_for_a_hovered_row_holds_no_clicks_or_keys() {
        let mut ws = patterned_opened();
        let step = step_of_kind(&ws, "extrude");
        let slot = ws.history.hold_slot();
        let mut w = Window::default();
        w.frame(&mut ws, Vec::new());
        let on_card = pos2(700.0, 750.0);
        let under = w.ctx.layer_id_at(on_card);
        let row = preparing(&mut ws, &mut w, step);
        assert!(!ws.working_card_up());
        assert_eq!(w.ctx.layer_id_at(on_card), under, "nothing of it is in the pointer's way");
        let body = ws.session.doc.bodies[0].id;
        ws.session.selection = vec![shapecraft_doc::Pick::Body { body }];
        w.frame(&mut ws, Vec::new());
        assert!(ws.card_shown().is_some());
        w.frame(&mut ws, press(egui::Key::Escape));
        assert!(ws.session.selection.is_empty(), "Escape clears the selection");
        assert!(ws.card_shown().is_some(), "and leaves the card");
        w.click(&mut ws, row);
        assert_eq!(ws.history.open, Some(step), "a click opens the row");
        drop(slot);
    }

    /// A sketch on a face saved without its plane: no models fit the history. The bodies the hovered step touched are
    /// tinted when they are found, with the pointer at rest and only the frames the window asks for.
    #[test]
    fn the_touched_bodies_show_with_the_pointer_at_rest() {
        let (mut ws, body, top) = block();
        ws.session.execute("sketch", &json!({"body": body, "face": top})).unwrap();
        ws.session.execute("rectangle", &json!({"corner": [-4, -4], "opposite": [4, 4]})).unwrap();
        let sketch = ws.session.active_sketch.unwrap().0;
        ws.session.execute("extrude", &json!({"sketch": sketch, "region": 0, "distance": 5, "result": "new"})).unwrap();
        ws.session.active_sketch = None;
        ws.session.selection.clear();
        let mut ws = just_opened(ws.session, |doc| {
            doc.history[2].entries[0].params.as_object_mut().unwrap().remove("at").unwrap();
        });
        let step = last_step(&ws);
        let mut w = Window::default();
        let slot = ws.history.hold_slot();
        preparing(&mut ws, &mut w, step);
        drop(slot);
        let until = Instant::now() + Duration::from_secs(30);
        let mut asked = w.frame(&mut ws, Vec::new());
        while asked <= Duration::from_secs(1) {
            assert!(Instant::now() < until, "the window never came to rest");
            std::thread::sleep(asked);
            w.time += asked.as_secs_f64();
            asked = w.frame(&mut ws, Vec::new());
        }
        assert!(ws.job_running().is_none() && ws.session.step_result(step).is_none());
        assert!(ws.history.touched_now(step, &ws.session.doc).is_some_and(|m| !m.is_empty()));
        assert!(ws.shown_look().is_some(), "still under the pointer");
        assert!(ws.card_shown().is_none());
    }

    #[test]
    fn the_card_for_a_hovered_row_goes_with_the_pointer() {
        let mut ws = patterned_opened();
        let step = step_of_kind(&ws, "extrude");
        let slot = ws.history.hold_slot();
        let mut w = Window::default();
        preparing(&mut ws, &mut w, step);
        w.frame(&mut ws, vec![egui::Event::PointerMoved(pos2(700.0, 450.0))]);
        for _ in 0..3 {
            w.frame(&mut ws, Vec::new());
        }
        assert!(ws.card_shown().is_none());
        drop(slot);
    }

    /// An edit at work, then a step that opens, then a hovered row.
    #[test]
    fn a_hovered_rows_card_comes_after_the_others() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        let slot = ws.history.hold_slot();
        ws.history.hovered = Some((step_of_kind(&ws, "extrude"), ws.now));
        ws.refresh_step_look(&egui::Context::default());
        assert!(ws.card_shown().unwrap().label.starts_with("Preparing "));
        ws.open_history_step(step);
        frame(&mut ws);
        assert!(ws.preparing_step().is_some());
        assert!(ws.card_shown().unwrap().label.starts_with("Opening "));
        drop(slot);
    }

    #[test]
    fn the_cards_texts_are_listed_for_translation() {
        let texts = include_str!("../../lang/shapecraft.pot");
        for key in ["Opening {}…", "Preparing {}…", "{}: its earlier model couldn't be rebuilt, so it opens without handles"] {
            assert!(texts.lines().any(|l| l == format!("msgid \"{key}\"")), "{key}");
        }
    }
}
