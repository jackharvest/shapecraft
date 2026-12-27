//! The small stage a topic plays on: a workspace of its own, and a pen and fingers that do the steps on it through the
//! touch model the real ones go through. Its clock is its own as well: a thirtieth of a second a frame.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use egui::{Pos2, Rect, Vec2, pos2, vec2};
use glam::{DVec2, DVec3};
use shapecraft_engine::Session;
use shapecraft_kernel::Kernel;
use shapecraft_render::{Camera, StandardView};

use super::hand::Hand;
use super::topics::{Scene, Topic};
use crate::settings::Settings;
use crate::tablet::{NativeTouch, Pointer, PointerPhase, PointerTool};
use crate::theme::Tokens;
use crate::workspace::{Tool, Workspace};

/// What the picture shows of the stage, in the stage's points: all but its title bar. It's no bigger than the plays
/// need, so things are big in the picture.
pub(super) const SEEN: Rect = Rect::from_min_max(pos2(0.0, Tokens::TITLEBAR_H), pos2(720.0, Tokens::TITLEBAR_H + 480.0));

pub(super) const FRAME: f64 = 1.0 / 30.0;
/// How many places of the pen or a finger a frame gets, as from a real one.
const PLACES: usize = 4;
/// Where the middle of the model or of the sketch stands: in the middle of what a tool's hint, at the top, leaves free.
const STANDS: Pos2 = pos2(360.0, 330.0);
/// How long a play waits for something the app works out on the side.
const PATIENCE: Duration = Duration::from_secs(20);
/// How big a millimetre of a sketch is.
const PER_MM: f64 = 5.6;
/// The start and the end of a round fade in and out, in seconds.
const FADE: f64 = 0.3;

/// Why a play ended early.
#[derive(Debug, PartialEq)]
pub(super) enum Halt {
    /// Nobody watches any more.
    Over,
    /// What was to be touched isn't there, or something came out otherwise than the topic says.
    Lost(String),
}

pub(super) type Played<T = ()> = Result<T, Halt>;

/// Who the stage plays for: the card's picture, or a test.
pub(super) trait Audience {
    /// Pixels per point of the next frame.
    fn scale(&self) -> f32;
    /// A round's scene is in sight, and its play begins.
    fn begins(&mut self) {}
    /// A frame is over: what is new to draw, if anything, and the step being done. False ends the play.
    fn show(&mut self, ctx: &egui::Context, new: Option<egui::FullOutput>, step: usize) -> bool;
}

thread_local! {
    /// Where the left column's buttons are, by label, on a thread with a stage.
    static BUTTONS: RefCell<Option<Vec<(&'static str, Rect)>>> = const { RefCell::new(None) };
}

/// This thread draws a stage.
pub(in crate::workspace) fn on_stage() -> bool {
    BUTTONS.with_borrow(Option::is_some)
}

/// The left column drew this button.
pub(in crate::workspace) fn saw_button(label: &'static str, r: Rect) {
    BUTTONS.with_borrow_mut(|b| {
        if let Some(b) = b {
            b.push((label, r));
        }
    });
}

pub(super) struct Stage<'a> {
    pub ws: Box<Workspace>,
    pub topic: &'static Topic,
    ctx: egui::Context,
    rs: Option<egui_wgpu::RenderState>,
    kernel: Arc<dyn Kernel>,
    touch: NativeTouch,
    settings: Settings,
    /// The topic's scene, to start every round from.
    scene: Session,
    audience: &'a mut dyn Audience,
    hand: Hand,
    step: usize,
    began: Instant,
    now: f64,
    /// When the picture changes by itself next.
    due: f64,
    woken: Arc<AtomicBool>,
    /// How much of the picture is covered (a round starting or ending).
    veil: f32,
    /// The texts of the last frame and where they are.
    texts: Vec<(String, Rect)>,
}

impl Drop for Stage<'_> {
    fn drop(&mut self) {
        BUTTONS.set(None);
    }
}

/// What the stage's workspace is set to: it looks like the user's, and does what one does as it comes.
fn looks(user: &Settings) -> Settings {
    Settings {
        language: user.language.clone(),
        show_grid: user.show_grid,
        show_axes: user.show_axes,
        hide_smooth_edges: user.hide_smooth_edges,
        ..Settings::default()
    }
}

/// A topic's scene.
fn scene(topic: &Topic, kernel: &Arc<dyn Kernel>) -> Result<Session, String> {
    let mut scene = Session::new(kernel.clone(), "");
    let mut made = HashMap::new();
    if let Scene::Sketch(_) = topic.scene {
        crate::tutorials::run(&mut scene, &[("sketch", r#"{"plane": "xy"}"#)], &mut made)?;
    }
    let (Scene::Model(cmds) | Scene::Sketch(cmds)) = topic.scene;
    crate::tutorials::run(&mut scene, cmds, &mut made)?;
    scene.selection.clear();
    Ok(scene)
}

impl<'a> Stage<'a> {
    /// `settings`: the user's.
    pub fn new(
        topic: &'static Topic,
        ctx: egui::Context,
        rs: Option<egui_wgpu::RenderState>,
        kernel: Arc<dyn Kernel>,
        settings: &Settings,
        audience: &'a mut dyn Audience,
    ) -> Result<Self, String> {
        let (settings, scene) = (looks(settings), scene(topic, &kernel)?);
        let woken = Arc::new(AtomicBool::new(false));
        let wake = woken.clone();
        ctx.set_request_repaint_callback(move |info| {
            if info.delay.is_zero() {
                wake.store(true, Ordering::Relaxed);
            }
        });
        BUTTONS.set(Some(Vec::new()));
        // Whoever has a pen moves the view with the fingers, and picks nothing with them.
        crate::tablet::mark_pen_seen();
        Ok(Self {
            ws: Box::new(Workspace::new(scene.fork(), settings.clone())),
            topic,
            ctx,
            rs,
            kernel,
            touch: NativeTouch::default(),
            settings,
            scene,
            audience,
            hand: Hand::default(),
            step: 0,
            began: Instant::now(),
            now: 0.0,
            due: 0.0,
            woken,
            veil: 1.0,
            texts: Vec::new(),
        })
    }

    /// Goes over to another topic, also in the middle of a round.
    pub fn turn_to(&mut self, topic: &'static Topic, settings: &Settings) -> Result<(), String> {
        self.scene = scene(topic, &self.kernel)?;
        (self.topic, self.settings, self.veil) = (topic, looks(settings), 1.0);
        Ok(())
    }

    /// Plays the topic once, from its beginning.
    pub fn round(&mut self) -> Played {
        self.set();
        self.fade(0.0)?;
        self.audience.begins();
        (self.topic.play)(self)?;
        self.step = 0;
        self.wait(1.4)?;
        self.fade(1.0)
    }

    fn size(&self) -> Vec2 {
        // (A tablet's left column needs more room for the same tools.)
        let high = self.topic.high * if crate::tablet::touch_ui() { 1.12 } else { 1.0 };
        vec2(SEEN.right(), high.max(SEEN.bottom()))
    }

    fn set(&mut self) {
        let mut ws = Box::new(Workspace::new(self.scene.fork(), self.settings.clone()));
        ws.gpu = std::mem::take(&mut self.ws.gpu);
        (ws.show_items, ws.show_history) = (false, false);
        ws.now = self.now;
        // (The view hears its size only from its first frame.)
        let view = Rect::from_min_max(SEEN.min, self.size().to_pos2());
        (ws.view_rect, ws.viewport_rect) = (view, view);
        let (c, high) = (&mut ws.camera, f64::from(view.height()));
        match self.topic.scene {
            Scene::Model(_) => {
                if let Some((min, max)) = self.scene.doc.bounds() {
                    c.fit(min, max);
                }
                *c = Camera::standard(StandardView::Default, c.target, c.distance * 1.45);
            }
            Scene::Sketch(_) => {
                let far = crate::workspace::camera::actual_size_distance(c, high, PER_MM);
                *c = Camera::standard(StandardView::Top, DVec3::ZERO, far);
            }
        }
        c.pan(f64::from(STANDS.x - view.center().x), f64::from(STANDS.y - view.center().y), high);
        self.ws = ws;
        self.touch = NativeTouch::default();
        self.hand = Hand::default();
        self.step = 0;
        self.due = 0.0;
        // What the windows and cards of the last round left behind, and a pen that was still down when it ended. (Before
        // the first one, the memory holds the fonts.)
        if self.now > 0.0 {
            self.ctx.input_mut(|i| i.pointer = egui::PointerState::default());
            self.ctx.memory_mut(|m| {
                let options = m.options.clone();
                *m = egui::Memory::default();
                m.options = options;
            });
        }
    }

    fn fade(&mut self, to: f32) -> Played {
        let (from, n) = (self.veil, (FADE / FRAME).round() as usize);
        for k in 1..=n {
            self.veil = from + (to - from) * k as f32 / n as f32;
            self.due = 0.0;
            self.frame(Vec::new())?;
        }
        Ok(())
    }

    /// One frame with these pointers. One that would look like the last isn't drawn again.
    fn frame(&mut self, does: Vec<Pointer>) -> Played {
        self.now += FRAME;
        let moves = self.hand.tick(FRAME as f32);
        let still = does.is_empty() && !moves && self.now < self.due;
        if still && !self.woken.swap(false, Ordering::Relaxed) {
            return self.shown(None);
        }
        let ppp = self.audience.scale();
        shapecraft_render::set_pixel_scale(ppp);
        let screen = Rect::from_min_size(Pos2::ZERO, self.size());
        let mut raw = egui::RawInput {
            screen_rect: Some(screen),
            time: Some(self.now),
            predicted_dt: FRAME as f32,
            focused: true,
            max_texture_side: self.rs.as_ref().map(|rs| rs.device.limits().max_texture_dimension_2d as usize),
            ..Default::default()
        };
        if let Some(v) = raw.viewports.get_mut(&egui::ViewportId::ROOT) {
            v.native_pixels_per_point = Some(ppp);
            v.focused = Some(true);
            v.inner_rect = Some(screen);
        }
        BUTTONS.with_borrow_mut(|b| {
            if let Some(b) = b {
                b.clear();
            }
        });
        let ws = &mut *self.ws;
        // Two things every workspace sets for the whole app: as the user's own has them.
        ws.settings.pen_hold_menu = crate::tablet::pen_hold_menu();
        (ws.feet_architectural, ws.degrees_fractional) = shapecraft_doc::display_formats();
        self.touch.input_at(self.began + Duration::from_secs_f64(self.now), &mut raw, Some(does), Some(ws));
        let (rs, hand, veil) = (self.rs.as_ref(), &self.hand, self.veil);
        let out = self.ctx.run_ui(raw, |ui| {
            ws.ui(ui, rs);
            let over = ui.ctx().layer_painter(egui::LayerId::new(egui::Order::Debug, egui::Id::unique("guide-hand")));
            hand.paint(&over);
            if veil > 0.0 {
                over.rect_filled(screen, 0.0, Tokens::window().gamma_multiply(veil));
            }
            crate::motion::finish(ui.ctx());
        });
        self.touch.after_frame(&self.ctx, self.ws.viewport_hot);
        self.texts.clear();
        for s in &out.shapes {
            texts(&s.shape, s.clip_rect, &mut self.texts);
        }
        self.due = self.now + out.viewport_output.get(&egui::ViewportId::ROOT).map_or(0.0, |v| v.repaint_delay.as_secs_f64());
        self.shown(Some(out))
    }

    pub fn hand(&self) -> &Hand {
        &self.hand
    }

    pub fn hand_mut(&mut self) -> &mut Hand {
        &mut self.hand
    }

    fn shown(&mut self, new: Option<egui::FullOutput>) -> Played {
        if self.audience.show(&self.ctx, new, self.step) { Ok(()) } else { Err(Halt::Over) }
    }
}

/// The texts of a shape that aren't cut away.
pub(super) fn texts(shape: &egui::Shape, clip: Rect, out: &mut Vec<(String, Rect)>) {
    match shape {
        egui::Shape::Vec(all) => all.iter().for_each(|s| texts(s, clip, out)),
        egui::Shape::Text(t) => {
            let r = t.visual_bounding_rect();
            if clip.contains(r.center()) {
                out.push((t.galley.text().to_string(), r));
            }
        }
        _ => {}
    }
}

/// Slow at both ends.
fn ease(u: f32) -> f32 {
    u * u * (3.0 - 2.0 * u)
}

/// A hand drawing: it gets going, keeps its pace and slows down.
fn pace(u: f32) -> f32 {
    const RAMP: f32 = 0.18;
    let top = 1.0 / (1.0 - RAMP);
    if u < RAMP {
        top * u * u / (2.0 * RAMP)
    } else if u > 1.0 - RAMP {
        1.0 - top * (1.0 - u) * (1.0 - u) / (2.0 * RAMP)
    } else {
        top * (u - RAMP / 2.0)
    }
}

/// The place `u` (0 to 1) of the way along these points.
fn along(way: &[Pos2], u: f32) -> Pos2 {
    let len = |w: &[Pos2]| w[0].distance(w[1]);
    let mut left = way.windows(2).map(len).sum::<f32>() * u.clamp(0.0, 1.0);
    for w in way.windows(2) {
        let l = len(w);
        if left <= l && l > 0.0 {
            return w[0] + (w[1] - w[0]) * (left / l);
        }
        left -= l;
    }
    way.last().copied().unwrap_or_default()
}

/// What a topic's play is made of.
impl Stage<'_> {
    /// The step (from 1) being done from here on: the card lights it up.
    pub fn step(&mut self, n: usize) -> Played {
        self.step = n;
        self.wait(0.35)
    }

    /// Lets time pass, and more of it while the app works something out on the side.
    pub fn wait(&mut self, secs: f64) -> Played {
        for _ in 0..(secs / FRAME).round().max(1.0) as usize {
            self.frame(Vec::new())?;
        }
        let since = Instant::now();
        while (self.ws.working.is_some() || self.ws.preview_pending()) && since.elapsed() < PATIENCE {
            std::thread::sleep(Duration::from_millis(1));
            self.frame(Vec::new())?;
        }
        Ok(())
    }

    /// Does something to the workspace that no pen or finger can.
    pub fn change(&mut self, f: impl FnOnce(&mut Workspace)) {
        f(&mut self.ws);
        self.due = 0.0;
    }

    /// Ends the play if it didn't come out as the topic says.
    pub fn expect(&self, so: bool, what: &str) -> Played {
        if so { Ok(()) } else { Err(Halt::Lost(what.to_string())) }
    }

    fn pen(&self, phase: PointerPhase, pos: Pos2) -> Pointer {
        Pointer { tool: PointerTool::Pen, id: 1, phase, pos, button: 0 }
    }

    /// The pen along a way in `secs`, over the glass or on it.
    fn go(&mut self, way: &[Pos2], secs: f64, phase: PointerPhase, speed: fn(f32) -> f32) -> Played {
        let n = (secs / FRAME).round().max(1.0) as usize;
        for k in 0..n {
            let at = |s: usize| along(way, speed((k as f32 + s as f32 / PLACES as f32) / n as f32));
            let does = (1..=PLACES).map(|s| self.pen(phase, at(s))).collect();
            self.hand.pen_at(at(PLACES));
            self.frame(does)?;
        }
        Ok(())
    }

    /// The pen goes there without touching: the longer the way, the longer it takes.
    pub fn aim(&mut self, to: Pos2) -> Played {
        self.hand.fingers_gone();
        let from = self.hand.place().unwrap_or(to + vec2(70.0, 60.0));
        let secs = f64::from(from.distance(to) / 620.0).clamp(0.25, 0.7);
        self.go(&[from, to], secs, PointerPhase::Hover, ease)
    }

    /// The pen comes down where it is.
    pub fn down(&mut self) -> Played {
        let Some(at) = self.hand.place() else { return Ok(()) };
        self.hand.touches(true);
        self.frame(vec![self.pen(PointerPhase::Down, at)])
    }

    pub fn up(&mut self) -> Played {
        let Some(at) = self.hand.place() else { return Ok(()) };
        self.hand.touches(false);
        self.frame(vec![self.pen(PointerPhase::Up, at)])?;
        self.frame(vec![self.pen(PointerPhase::Hover, at)])
    }

    /// The pen, on the glass, along these places.
    pub fn slide(&mut self, way: &[Pos2], secs: f64) -> Played {
        self.go(way, secs, PointerPhase::Move, pace)
    }

    pub fn tap(&mut self, at: Pos2) -> Played {
        self.aim(at)?;
        self.wait(0.1)?;
        self.down()?;
        self.wait(0.07)?;
        self.up()?;
        self.wait(0.15)
    }

    /// Two quick taps on one spot.
    pub fn tap_twice(&mut self, at: Pos2) -> Played {
        self.aim(at)?;
        self.wait(0.1)?;
        for _ in 0..2 {
            self.down()?;
            self.wait(0.05)?;
            self.up()?;
            self.wait(0.05)?;
        }
        self.wait(0.15)
    }

    /// One stroke: down at the first place, along the others, up at the last.
    pub fn stroke(&mut self, way: &[Pos2], secs: f64) -> Played {
        let Some(first) = way.first() else { return Ok(()) };
        self.aim(*first)?;
        self.wait(0.12)?;
        self.down()?;
        self.slide(way, secs)?;
        self.wait(0.12)?;
        self.up()?;
        self.wait(0.15)
    }

    /// The pen goes away from the screen.
    pub fn away(&mut self) -> Played {
        if let Some(at) = self.hand.place() {
            self.hand.pen_gone();
            self.frame(vec![self.pen(PointerPhase::Leave, at)])?;
        }
        Ok(())
    }

    /// Fingers, each where `way` puts it from 0 to 1: down, along in `secs`, up.
    pub fn fingers(&mut self, secs: f64, way: impl Fn(f32) -> Vec<Pos2>) -> Played {
        self.away()?;
        let all = |phase: PointerPhase, at: Vec<Pos2>| -> Vec<Pointer> {
            at.into_iter()
                .enumerate()
                .map(|(i, pos)| Pointer { tool: PointerTool::Finger, id: 10 + i as i64, phase, pos, button: 0 })
                .collect()
        };
        self.hand.fingers_come(way(0.0));
        self.wait(0.25)?;
        self.hand.fingers_at(way(0.0), true);
        self.frame(all(PointerPhase::Down, way(0.0)))?;
        let n = (secs / FRAME).round().max(1.0) as usize;
        for k in 0..n {
            let u = |s: usize| ease((k as f32 + s as f32 / PLACES as f32) / n as f32);
            let does = (1..=PLACES).flat_map(|s| all(PointerPhase::Move, way(u(s)))).collect();
            self.hand.fingers_at(way(u(PLACES)), true);
            self.frame(does)?;
        }
        self.wait(0.07)?;
        self.hand.fingers_gone();
        self.frame(all(PointerPhase::Up, way(1.0)))?;
        self.wait(0.25)
    }

    /// Two quick taps of one finger.
    pub fn finger_taps(&mut self, at: Pos2) -> Played {
        self.away()?;
        self.hand.fingers_come(vec![at]);
        self.wait(0.3)?;
        for _ in 0..2 {
            for (down, phase) in [(true, PointerPhase::Down), (false, PointerPhase::Up)] {
                self.hand.fingers_at(vec![at], down);
                self.frame(vec![Pointer { tool: PointerTool::Finger, id: 10, phase, pos: at, button: 0 }])?;
                self.wait(0.06)?;
            }
        }
        self.hand.fingers_gone();
        self.wait(0.25)
    }

    /// Fingers that go straight from one place to another.
    pub fn swipe(&mut self, from: &[Pos2], by: Vec2, secs: f64) -> Played {
        self.fingers(secs, |u| from.iter().map(|p| *p + by * u).collect())
    }
}

/// Where things are.
impl Stage<'_> {
    fn lost<T>(&self, what: &str) -> Played<T> {
        Err(Halt::Lost(format!("no {what} (step {})", self.step)))
    }

    /// A point of the model, in mm.
    pub fn model(&self, x: f64, y: f64, z: f64) -> Played<Pos2> {
        self.ws.to_screen(DVec3::new(x, y, z)).map_or_else(|| self.lost("such point"), Ok)
    }

    /// A point of the open sketch, in mm.
    pub fn sketch(&self, x: f64, y: f64) -> Played<Pos2> {
        let at = self.ws.session.active_sketch().and_then(|s| self.ws.to_screen(s.plane.to_world(DVec2::new(x, y))));
        at.map_or_else(|| self.lost("open sketch"), Ok)
    }

    /// Points of the open sketch, joined by a smooth curve (as a hand draws one) or by straight lines.
    pub fn sketch_way(&self, points: &[(f64, f64)], smooth: bool) -> Played<Vec<Pos2>> {
        let mut at: Vec<DVec2> = points.iter().map(|(x, y)| DVec2::new(*x, *y)).collect();
        if smooth {
            at = shapecraft_doc::spline_points(&at, &[], false, 12);
        }
        at.into_iter().map(|p| self.sketch(p.x, p.y)).collect()
    }

    /// A tap on a button of the left column; its name stands beside it meanwhile.
    pub fn press(&mut self, label: &'static str) -> Played {
        let r = BUTTONS.with_borrow(|b| b.iter().flatten().find(|(l, _)| *l == label).map(|(_, r)| *r));
        let r = r.map_or_else(|| self.lost(&format!("button {label}")), Ok)?;
        self.hand.say(crate::i18n::tr_s(label), r.right_center());
        self.aim(r.center())?;
        self.wait(0.25)?;
        self.down()?;
        self.wait(0.07)?;
        // (The button may be another one now.)
        self.hand.hush();
        self.up()?;
        self.wait(0.3)
    }

    /// Where a body is on the screen, the first one or another.
    pub fn body(&self, k: usize) -> Played<Rect> {
        let b = self.ws.session.doc.bodies.get(k).and_then(|b| b.mesh.bounds());
        let (lo, hi) = b.map_or_else(|| self.lost("such body"), Ok)?;
        let mut r = Rect::NOTHING;
        for i in 0..8 {
            let c = |k: usize| f64::from(if i >> k & 1 == 0 { lo[k] } else { hi[k] });
            r.extend_with(self.model(c(0), c(1), c(2))?);
        }
        Ok(r)
    }

    /// The middle of a text on the screen, the one on top if there are more.
    pub fn text(&self, text: &str) -> Played<Pos2> {
        let shown = crate::i18n::tr_s(text);
        let at = self.texts.iter().rfind(|(t, _)| *t == shown).map(|(_, r)| r.center());
        at.map_or_else(|| self.lost(&format!("text {text}")), Ok)
    }

    /// The running tool's arrow, and where it is once pulled by `mm`.
    pub fn arrow(&self, mm: f64) -> Played<(Pos2, Pos2)> {
        let ws = &self.ws;
        let at = || {
            let (base, dir, _, gain) = ws.arrow_handle()?;
            let (tip, way, per_mm) = ws.handle_frame(base, dir)?;
            let from = if matches!(ws.tool, Tool::Fillet(_)) { ws.fillet_handle_frame().map_or(tip, |(c, _)| c) } else { tip };
            Some((from, from + way * (mm * per_mm / gain.max(1e-9)) as f32))
        };
        at().map_or_else(|| self.lost("arrow"), Ok)
    }

    /// Dot `k` of the picked curve or point.
    pub fn dot(&self, k: usize) -> Played<Pos2> {
        match self.ws.spline_handles().get(k) {
            Some(d) => self.sketch(d.end.x, d.end.y),
            None => self.lost("dot"),
        }
    }

    /// The small button under a curve's picked point that makes a corner there.
    pub fn corner(&self) -> Played<Pos2> {
        self.ws.corner_button().map_or_else(|| self.lost("corner button"), |(r, ..)| Ok(r.center()))
    }

    /// An action on the wheel around the pen.
    pub fn wheel(&self, label: &str) -> Played<Pos2> {
        let at = || {
            let w = self.ws.wheel.as_ref()?;
            let i = w.items.iter().position(|d| d.as_ref().is_some_and(|d| d.label == label))?;
            let a = i as f32 * std::f32::consts::TAU / w.items.len() as f32;
            Some(w.center + vec2(a.sin(), -a.cos()) * 77.0)
        };
        at().map_or_else(|| self.lost(&format!("{label} on the wheel")), Ok)
    }
}
