//! What the pen does beyond pointing: holding its tip still opens a wheel of actions around it, two taps on one spot
//! are a double-click, and a modifier key makes it move the view.
//!
//! The wheel (Preferences ▸ Tablet ▸ Pen): slide to an action and lift to run it, or lift at once and tap one. Sliding
//! out past the rim drops the wheel and goes on as a drag from where the pen rested (an Area Selection, a line).

use egui::{Color32, FontId, Pos2, Rect, Response, Sense, Shape, Stroke, Ui, pos2, vec2};
use glam::DVec3;
use shapecraft_doc::Pick;
use shapecraft_engine::SelectionKind;

use crate::icons::{self, Icon};
use crate::theme::{self, Tokens};
use crate::workspace::Workspace;
use crate::workspace::toolbar::{self, Action, ToolDef, ToolKind as K, UiAction};
use crate::workspace::tools::Tool;

/// How long after a pen's tap a second one may still make it a double tap, in seconds, and how far off it may land
/// (points): a hand can't put a pen down twice on one spot as a mouse button clicks twice.
const DOUBLE_TAP: f64 = 0.45;
const DOUBLE_TAP_REACH: f32 = 16.0;

/// The wheel's sizes, in points: its hole, its rim, and where the icons and names sit.
const HOLE: f32 = 34.0;
const RIM: f32 = 118.0;
const ITEM: f32 = 77.0;
/// How far the pen goes from where it rested before anything lights up.
const START: f32 = 14.0;
/// How far past the rim the pen leaves the wheel.
const PAST_RIM: f32 = 12.0;

const SLOTS: usize = 8;
/// The places that never change, clockwise from the top: the right-click menu at the bottom, Undo on the left.
const MORE_AT: usize = 4;
const UNDO_AT: usize = 6;
/// Where the other actions go, the likeliest first.
const PLACES: [usize; 6] = [0, 1, 7, 2, 3, 5];

/// How far the pen moves with a modifier held before the view follows, so ⌘Z over the view doesn't nudge it.
const NAV_START: f32 = 8.0;

const fn def(icon: Icon, label: &'static str, action: Action) -> ToolDef {
    ToolDef { icon, label, sub: None, keys: "", action, flyout: false }
}

const MORE: ToolDef = def(Icon::More, "More", Action::Soon);
const SELECT: ToolDef = def(Icon::Select, "Select", Action::Ui(UiAction::SelectTool));
const EXIT_SKETCHING: ToolDef = def(Icon::Check, "Exit Sketching", Action::Ui(UiAction::ExitSketching));
const MEASURE: ToolDef = def(Icon::Measure, "Measure", Action::Ui(UiAction::Measure));
const ZOOM_TO_FIT: ToolDef = def(Icon::Home, "Zoom to Fit", Action::Ui(UiAction::ZoomToFit));

/// The wheel of actions around the pen's tip.
#[derive(Clone, Debug)]
pub(in crate::workspace) struct Wheel {
    /// Where the pen rested, and the wheel's middle (the same, unless the wheel wouldn't fit there).
    pub tip: Pos2,
    pub center: Pos2,
    /// What was under the tip, and where on it.
    under: Option<(Pick, DVec3)>,
    /// What the actions are for: the item under the tip, unless it's picked already. None: the selection.
    target: Option<Pick>,
    pub items: [Option<ToolDef>; SLOTS],
    pub lit: Option<usize>,
    /// The pen that opened it is still down.
    held: bool,
    moved: bool,
    /// A press on it began (after the pen was lifted).
    pressed: bool,
    /// Closed by a press off it, which does nothing else.
    closing: bool,
}

impl Wheel {
    /// The place at `p`: an eighth each, the first at the top, then clockwise.
    fn slot(&self, p: Pos2) -> Option<usize> {
        let d = p - self.center;
        let r = d.length();
        if !(HOLE * 0.6..=RIM + PAST_RIM).contains(&r) {
            return None;
        }
        let turn = d.x.atan2(-d.y).rem_euclid(std::f32::consts::TAU) / std::f32::consts::TAU;
        let i = ((turn * SLOTS as f32).round() as usize) % SLOTS;
        self.items.get(i).copied().flatten().map(|_| i)
    }

    /// The way from the middle to place `i`.
    fn toward(i: usize) -> egui::Vec2 {
        let a = i as f32 * std::f32::consts::TAU / SLOTS as f32;
        vec2(a.sin(), -a.cos())
    }

    /// The middle of place `i`.
    #[cfg(test)]
    pub fn place(&self, i: usize) -> Pos2 {
        self.center + Self::toward(i) * ITEM
    }

    /// How far from the middle the held pen leaves the wheel: past its rim, and never at once where the wheel sits
    /// off the tip.
    fn leave(&self) -> f32 {
        (RIM + PAST_RIM).max(self.tip.distance(self.center) + 24.0)
    }
}

/// The pen moving the view with a modifier key held.
#[derive(Clone, Copy, Debug)]
pub(in crate::workspace) struct PenNav {
    from: Pos2,
    last: Pos2,
    moving: bool,
}

impl Workspace {
    /// Whether this click is the pen's second tap on one spot, and where the first one was.
    pub(super) fn pen_double_tap(&mut self, resp: &Response) -> Option<Pos2> {
        if !resp.clicked() {
            return None;
        }
        let first = self.pen_tap.take();
        // A drawing tool's quick taps are its points.
        let draws = self.tool.is_sketch_tool() || matches!(self.tool, Tool::Trim { .. } | Tool::Extend { .. });
        let c = self.cursor.filter(|_| self.pen_input && !draws)?;
        let first = first.filter(|(at, when)| self.now - when <= DOUBLE_TAP && at.distance(c) <= DOUBLE_TAP_REACH);
        if first.is_none() {
            self.pen_tap = Some((c, self.now));
        }
        first.map(|(at, _)| at)
    }

    /// Shift, Ctrl or Alt held with the pen turns, pans or zooms the view, on the glass or hovering over it, as in the
    /// reference. A press that begins that way draws and boxes nothing; one that doesn't move is still a tap.
    pub(super) fn pen_navigates(&mut self, ui: &Ui, raw: &Response, mut resp: Response) -> Response {
        use crate::settings::NavAction;
        let (m, at, pressed, down) = ui.input(|i| (i.modifiers, i.pointer.latest_pos(), i.pointer.primary_pressed(), i.pointer.any_down()));
        let does = match (m.shift, m.ctrl || m.command, m.alt) {
            (true, false, false) => Some(NavAction::Orbit),
            (false, true, false) => Some(NavAction::Pan),
            (false, false, true) => Some(NavAction::Zoom),
            _ => None,
        };
        let here = self.pen_input && if down { resp.is_pointer_button_down_on() } else { raw.hovered() };
        // What the pen already draws, boxes or pulls goes on: there a modifier means something else.
        let busy = self.wheel.is_some() || self.area.is_some() || self.sketch_drag.is_some() || self.pulling();
        let on = does.zip(at).filter(|_| here && !busy);
        if pressed {
            self.pen_nav_press = on.is_some();
        }
        if self.pen_nav_press {
            use egui::response::Flags;
            resp.flags.remove(Flags::DRAG_STARTED | Flags::DRAGGED | Flags::DRAG_STOPPED);
        }
        if !down {
            self.pen_nav_press = false;
        }
        let Some((does, at)) = on else {
            self.pen_nav = None;
            return resp;
        };
        let nav = self.pen_nav.get_or_insert(PenNav { from: at, last: at, moving: false });
        if !nav.moving && at.distance(nav.from) < NAV_START {
            return resp;
        }
        // From here on, so the view doesn't jump by the start.
        let d = if nav.moving { at - nav.last } else { egui::Vec2::ZERO };
        let from = nav.from;
        (nav.moving, nav.last) = (true, at);
        if d == egui::Vec2::ZERO {
            return resp;
        }
        self.anim = None;
        let size = self.size();
        match does {
            NavAction::Orbit => {
                let (sx, sy) = self.settings.orbit_signs();
                self.orbit_view(f64::from(d.x) * sx, f64::from(d.y) * sy);
            }
            NavAction::Pan => {
                let (sx, sy) = self.settings.pan_signs();
                self.camera.pan(f64::from(d.x) * sx, f64::from(d.y) * sy, size.y);
            }
            NavAction::Zoom => self.camera.zoom_at(1.01f64.powf(f64::from(d.y)), self.local(from), size),
        }
        resp
    }

    /// A handle, a curve or a label is being pulled. (An armed Trim alone isn't.)
    fn pulling(&self) -> bool {
        self.dragging_handle() && !(matches!(self.tool, Tool::Trim { .. }) && self.trim_drag.is_none())
    }

    /// Opens the wheel around a pen held still, follows the pen over it and runs what it's let go on. The view gets a
    /// response that does nothing meanwhile.
    pub(super) fn pen_wheel(&mut self, ui: &Ui, resp: Response) -> Response {
        if self.pen_held.is_none() {
            self.wheel_spent = false;
        }
        if self.wheel.is_none()
            && !self.hold_done
            && let Some(tip) = self.pen_rests(ui, &resp)
        {
            if let Some(spline) = self.held_spline(tip) {
                self.hold_done = true;
                self.new_spline_point(spline, tip);
            } else if self.settings.pen_wheel {
                self.wheel = Some(self.new_wheel(tip));
            }
        }
        let done = self.hold_done;
        // The rest of a press that put a point on a spline does nothing, up to and with the pen's lift.
        self.hold_done &= ui.input(|i| i.pointer.primary_down());
        let resp = match self.wheel.take() {
            Some(w) => self.wheel_step(ui, w, resp),
            None if done => nothing(ui),
            None => resp,
        };
        crate::tablet::set_hold_used(self.wheel.is_some() || self.hold_done);
        resp
    }

    /// The picked spline that the pen, held still at `tip` with no tool or a drawing tool on, puts a new point on (as in
    /// the reference: tap the curve, then hold the pen on it).
    fn held_spline(&self, tip: Pos2) -> Option<u32> {
        if !self.shows_picked() || self.measuring {
            return None;
        }
        let under = self.pick_at(tip).map(|(p, _)| p).filter(|p| self.session.selection.contains(p));
        let spline = self.open_spline(under)?;
        // At one of its points a pen with a tool on is about to draw from there.
        let near = |sk: &shapecraft_doc::Sketch| {
            let points = sk.entities.get(spline as usize).map(shapecraft_doc::constraints::points).unwrap_or_default();
            points.iter().filter_map(|p| self.to_screen(sk.plane.to_world(*p))).any(|p| p.distance(tip) < super::pen_lift::SAME_POINT)
        };
        let draws = !matches!(self.tool, Tool::Idle) && self.session.active_sketch().is_some_and(near);
        (!draws).then_some(spline)
    }

    fn wheel_step(&mut self, ui: &Ui, mut w: Wheel, mut resp: Response) -> Response {
        let covered = nothing(ui);
        let (at, pressed, released, down) = ui.input(|i| {
            let p = &i.pointer;
            (p.latest_pos(), p.any_pressed(), p.primary_released(), p.any_down())
        });
        let slot = at.and_then(|p| w.slot(p));
        if w.held {
            w.moved |= at.is_some_and(|p| p.distance(w.tip) > START);
            w.lit = slot.filter(|_| w.moved);
            if released || !down {
                w.held = false;
                match w.lit {
                    Some(i) => self.run_wheel(&w, i),
                    // Lifted where it rested: the wheel waits for a tap. Moved and brought back: nothing after all.
                    None if !w.moved => self.wheel = Some(w),
                    None => {}
                }
                return covered;
            }
            if at.is_some_and(|p| p.distance(w.center) > w.leave()) {
                self.wheel_spent = true;
                resp.flags.insert(egui::response::Flags::DRAG_STARTED);
                return resp;
            }
        } else {
            // A shortcut may change what its actions are for. (Escape is the workspace's to take.)
            let key = |e: &egui::Event| matches!(e, egui::Event::Key { key, pressed: true, .. } if *key != egui::Key::Escape);
            if ui.input(|i| i.events.iter().any(key)) {
                return covered;
            }
            w.lit = slot;
            if pressed {
                w.pressed = slot.is_some();
                w.closing = slot.is_none();
                // Fingers only move the view, so they go on doing it.
                if w.closing && self.finger_moves_only() {
                    return resp;
                }
            }
            if w.pressed && released {
                if let Some(i) = w.lit {
                    self.run_wheel(&w, i);
                }
                return covered;
            }
            if w.closing && !down {
                return covered;
            }
        }
        self.wheel = Some(w);
        covered
    }

    /// Whether the view is one the wheel has actions for.
    fn wheel_fits(&self) -> bool {
        !self.visualizing
            && !self.printing
            && self.drawings.is_none()
            && !self.section.is_some_and(|s| s.editing)
            && self.section_pick.is_none()
            && self.tutorial.is_none()
            && !crate::tablet::view_only()
    }

    /// The pen's button pressed twice, with the pen at `at`: Preferences ▸ Tablet says what for ("Search Commands",
    /// "Action Wheel", "Right-click" or "Zoom to Fit"). Twice again closes what it opened.
    pub fn pen_button_twice(&mut self, does: &str, at: Pos2) {
        // The menu a single right-click just opened gives way.
        self.context_menu = None;
        if self.search.take().is_some() || self.wheel.take().is_some() || self.popup_takes_keys() {
            return;
        }
        let over_view = self.viewport_hot && self.viewport_rect.contains(at) && self.wheel_fits();
        match does {
            "Search Commands" if self.drawings.is_none() => {
                self.search = Some(crate::workspace::Search {
                    query: String::new(),
                    at: at - vec2(20.0, 20.0),
                    selected: 0,
                    opened_frame: true,
                    at_pointer: true,
                });
            }
            "Action Wheel" if over_view => self.wheel = Some(Wheel { held: false, ..self.new_wheel(at) }),
            "Right-click" if over_view => {
                let under = if self.edited_field().is_some() { None } else { self.pick_at(at) };
                self.context_menu = Some((at, under.map(|(p, _)| p), self.now));
                self.popup_opened_at = self.now;
            }
            "Zoom to Fit" if over_view => self.ui_action(UiAction::ZoomToFit),
            _ => {}
        }
    }

    /// The pen's tip, held still on the view and on nothing it could pull there.
    fn pen_rests(&self, ui: &Ui, resp: &Response) -> Option<Pos2> {
        let tip = self.pen_held?;
        let free = self.pen_input
            && !self.wheel_spent
            && !self.pen_nav_press
            && resp.is_pointer_button_down_on()
            && ui.input(|i| i.pointer.primary_down())
            && self.context_menu.is_none()
            && self.area.is_none()
            && self.sketch_drag.is_none()
            && !self.dragging_handle()
            && self.wheel_fits();
        (free && !self.pen_on_handle(tip)).then_some(tip)
    }

    /// Whether the pen at `p` is on something it can pull: that's what holding it there is for.
    pub(super) fn pen_on_handle(&self, p: Pos2) -> bool {
        let near = |at: Option<Pos2>| at.is_some_and(|a| a.distance(p) < 14.0);
        self.single_arrow_hit(p)
            || match &self.tool {
                Tool::Idle => near(self.side_handle().map(|h| h.2)) || self.session.active_sketch.is_some() && self.grabs_point(p),
                Tool::Move(t) => self.near_dot(t.shown_pivot(), p) || self.gizmo_hit(t.shown_pivot(), self.move_frame(t), p).is_some(),
                Tool::Pattern(t) => self.pattern_hit(t, p).is_some(),
                Tool::CircularPattern(t) => self.circular_hit(t, p).is_some(),
                Tool::Scale(t) => self.scale_hit(t, p).is_some(),
                Tool::RotateAxis(t) => near(t.handle_at(t.angle).and_then(|h| self.to_screen(h))),
                Tool::Extrude(_) => self.draft_hit(p) || near(self.two_side_handle().map(|h| h.0)),
                Tool::Fillet(_) => near(self.chamfer2_handle().map(|h| h.0)) || near(self.fillet_slider().map(|h| h.2)),
                Tool::Revolve(_) => near(self.revolve_height_handle().map(|h| h.0)),
                Tool::Primitive(_) => self.primitive_hit(p).is_some(),
                Tool::EdgePlane(t) => near(self.edge_plane_handle(t)),
                Tool::BodyEdgeOffset(t) => self.body_edge_arrows(t).iter().any(|(at, _)| near(Some(*at))),
                Tool::Text { .. } => true,
                t if t.is_sketch_tool() => self.spline_handle_at(p).is_some(),
                _ => false,
            }
    }

    fn new_wheel(&mut self, tip: Pos2) -> Wheel {
        // Near an edge the wheel moves in until all of it shows.
        let room = self.viewport_rect.shrink(RIM + 6.0);
        let center =
            if room.is_positive() { pos2(tip.x.max(room.left()).min(room.right()), tip.y.max(room.top()).min(room.bottom())) } else { tip };
        // While an opened step's picks are edited, picks find the model from before it.
        let under = if self.edited_field().is_some() { None } else { self.pick_at(tip) };
        let (items, target) = self.wheel_items(under.map(|(p, _)| p));
        self.popup_opened_at = self.now;
        Wheel { tip, center, under, target, items, lit: None, held: true, moved: false, pressed: false, closing: false }
    }

    /// The wheel's actions for what's under the pen (or picked, or being done), and the item they need picked first.
    fn wheel_items(&mut self, under: Option<Pick>) -> ([Option<ToolDef>; SLOTS], Option<Pick>) {
        let tool = |k: K| toolbar::def_for(k).map(|d| ToolDef { sub: None, flyout: false, ..d });
        let named = toolbar::def_for_label;
        let sketching = self.session.active_sketch.is_some();
        let idle = matches!(self.tool, Tool::Idle) || self.predicted;
        let draws = sketching
            && (self.tool.is_sketch_tool() || matches!(self.tool, Tool::Trim { .. } | Tool::Extend { .. } | Tool::PickPlane { .. }));
        let mut target = None;
        let mut wanted: Vec<Option<ToolDef>> = Vec::new();
        if self.measuring && idle {
            wanted.extend([Some(toolbar::EXIT_MEASURE), Some(ZOOM_TO_FIT), Some(toolbar::REDO)]);
        } else if !idle && !draws {
            // A tool is at work: finish it or drop it.
            wanted.extend([Some(toolbar::TOOL_DONE), Some(toolbar::TOOL_CANCEL), Some(ZOOM_TO_FIT), Some(toolbar::REDO)]);
        } else {
            let picked = |p: &Pick| {
                let all = &self.session.selection;
                all.contains(p) || p.body().is_some_and(|body| all.contains(&Pick::Body { body }))
            };
            target = under.filter(|p| !picked(p)).filter(|p| match p {
                Pick::SketchEntity { sketch, .. } => !draws && (!sketching || self.session.active_sketch == Some(*sketch)),
                Pick::Face { .. } | Pick::Edge { .. } | Pick::Body { .. } | Pick::Region { .. } | Pick::Plane { .. } => !sketching,
                _ => false,
            });
            let (offered, kind, many) = self.tools_for(target);
            let offers = |k: K| offered.iter().find(|d| d.action == Action::Tool(k)).copied();
            let first = |all: &[K]| all.iter().map(|k| offers(*k)).collect::<Vec<_>>();
            match kind {
                SelectionKind::SketchEntities if sketching && !draws => {
                    wanted.extend(first(&[K::OffsetEdge, K::Move, K::Mirror]));
                    wanted.extend([Some(toolbar::DELETE), tool(K::SketchFillet), Some(EXIT_SKETCHING)]);
                }
                _ if sketching => {
                    for d in [tool(K::Line), tool(K::Rectangle), tool(K::Circle), tool(K::Arc), named("Trim")] {
                        // The tool in hand gives its place to putting it down.
                        wanted.push(d.map(|d| if crate::workspace::panels::tool_is_active(self, &d) { SELECT } else { d }));
                    }
                    wanted.push(Some(EXIT_SKETCHING));
                }
                SelectionKind::Faces => {
                    wanted.extend(first(&[K::Sketch, K::Extrude, K::OffsetFace, K::Shell, K::Fillet, K::Thread]));
                    wanted.push(Some(toolbar::DELETE));
                }
                SelectionKind::Edges => {
                    wanted.extend(first(&[K::Fillet, K::Chamfer, K::OffsetEdge, K::Move, K::Align, K::Project]));
                }
                SelectionKind::Bodies if many => {
                    wanted.extend(first(&[K::Union, K::Subtract, K::Intersect, K::Move, K::Align]));
                    wanted.push(Some(toolbar::DELETE));
                }
                SelectionKind::Bodies => {
                    wanted.extend(first(&[K::Move, K::Scale, K::Mirror, K::Pattern, K::Shell]));
                    wanted.push(Some(toolbar::DELETE));
                }
                SelectionKind::Regions => {
                    wanted.extend(first(&[K::Extrude, K::Revolve, K::OffsetEdge, K::Move, K::Sketch, K::Loft]));
                }
                SelectionKind::Nothing | SelectionKind::Axes | SelectionKind::Images => {
                    target = None;
                    wanted.extend([
                        tool(K::Sketch),
                        named("Box"),
                        named("Cylinder"),
                        Some(MEASURE),
                        Some(ZOOM_TO_FIT),
                        Some(toolbar::REDO),
                    ]);
                }
                SelectionKind::SketchEntities | SelectionKind::Planes | SelectionKind::Mixed => {}
            }
            // Places left over go to the rest of what the column offers, in its order.
            if !sketching {
                let more =
                    |d: &&ToolDef| !matches!(d.action, Action::Flyout(_) | Action::Soon) && d.action != toolbar::SELECTION_HEAD.action;
                wanted.extend(offered.iter().filter(more).map(|d| Some(ToolDef { flyout: false, ..*d })));
            }
        }
        let mut items = [None; SLOTS];
        items[MORE_AT] = Some(MORE);
        items[UNDO_AT] = Some(toolbar::UNDO);
        let mut taken: Vec<Action> = Vec::new();
        let mut places = PLACES.iter();
        for d in wanted.into_iter().flatten() {
            // (Box and Cylinder are one tool with two shapes.)
            let twice = taken.contains(&d.action) && d.action != Action::Tool(K::Primitive);
            if twice || toolbar::feature_of(&d).is_some_and(toolbar::core_lacks) {
                continue;
            }
            let Some(place) = places.next() else { break };
            taken.push(d.action);
            if let Some(slot) = items.get_mut(*place) {
                *slot = Some(d);
            }
        }
        (items, target)
    }

    /// What the tool column would offer with `target` picked (or with the selection as it is), what kind of picks
    /// those are, and whether there are several.
    fn tools_for(&mut self, target: Option<Pick>) -> (Vec<ToolDef>, SelectionKind, bool) {
        let tool = std::mem::replace(&mut self.tool, Tool::Idle);
        let selection = target.map(|t| std::mem::replace(&mut self.session.selection, vec![t]));
        let (offered, _) = crate::workspace::panels::context_tools(self);
        let (kind, many) = (self.session.selection_kind(), self.session.selection.len() > 1);
        self.tool = tool;
        if let Some(s) = selection {
            self.session.selection = s;
        }
        (offered, kind, many)
    }

    /// Does what place `i` says.
    fn run_wheel(&mut self, w: &Wheel, i: usize) {
        let Some(d) = w.items.get(i).copied().flatten() else { return };
        if i == MORE_AT {
            self.context_menu = Some((w.tip, w.under.map(|(p, _)| p), self.now));
            self.popup_opened_at = self.now;
            return;
        }
        if let Some(target) = w.target
            && i != UNDO_AT
        {
            // As if it had been tapped alone: what the old picks brought up goes.
            if self.predicted {
                self.end_model_tool();
            }
            self.tool = Tool::Idle;
            self.predicted = false;
            self.session.selection = vec![target];
            self.last_hit = w.under.map(|(_, at)| at);
        }
        self.act(d.action, d.label);
    }

    /// Draws the wheel, over everything on the view. It also keeps presses on it from what lies under it.
    pub(in crate::workspace) fn paint_pen_wheel(&self, ui: &Ui) {
        let Some(w) = self.wheel.as_ref().filter(|w| !w.closing) else { return };
        let square = Rect::from_center_size(w.center, vec2(2.0, 2.0) * (RIM + 6.0));
        egui::Area::new(ui.scope_id().with("pen-wheel")).fixed_pos(square.min).constrain(false).order(egui::Order::Foreground).show(
            ui.ctx(),
            |ui| {
                let (r, _) = ui.allocate_exact_size(square.size(), Sense::click_and_drag());
                let c = r.center();
                let p = ui.painter();
                let (middle, wide) = ((HOLE + RIM) / 2.0, RIM - HOLE);
                // (A circle's own stroke lies outside it; a line's lies half on each side.)
                let ring = |c: Pos2, color| {
                    let round = (0..96).map(|k| c + egui::Vec2::angled(k as f32 / 96.0 * std::f32::consts::TAU) * middle);
                    Shape::closed_line(round.collect(), Stroke::new(wide, color))
                };
                p.add(ring(c + vec2(0.0, 3.0), Color32::from_black_alpha(60)));
                p.add(ring(c, theme::c(0x2e2e30)));
                let eighth = std::f32::consts::TAU / SLOTS as f32;
                if let Some(i) = w.lit {
                    let arc = (0..=16).map(|k| {
                        let a = (i as f32 - 0.5 + k as f32 / 16.0) * eighth;
                        c + vec2(a.sin(), -a.cos()) * middle
                    });
                    p.add(Shape::line(arc.collect(), Stroke::new(wide, Tokens::accent())));
                }
                for edge in [HOLE, RIM] {
                    p.circle_stroke(c, edge, Stroke::new(1.0, Tokens::tool_border()));
                }
                for (i, d) in w.items.iter().enumerate().filter_map(|(i, d)| d.map(|d| (i, d))) {
                    let lit = w.lit == Some(i);
                    let at = c + Wheel::toward(i) * ITEM;
                    let (ink, words) = if lit { (Color32::WHITE, Color32::WHITE) } else { (Tokens::icon(), Tokens::text()) };
                    let g = p.layout_job(name(crate::i18n::tr(d.label), theme::body(10.5), words));
                    // The icon and its name (on one line or two), together in the middle of their place.
                    let top = at.y - (20.0 + 3.0 + g.size().y) / 2.0;
                    icons::paint(p, Rect::from_center_size(pos2(at.x, top + 10.0), vec2(20.0, 20.0)), d.icon, ink);
                    p.galley(pos2(at.x, top + 23.0), g, words);
                }
                // The middle: the pen's tip while it's down, then a cross that closes the wheel.
                if w.held {
                    p.circle_filled(w.tip, 4.0, Tokens::accent());
                } else {
                    p.circle_filled(c, HOLE - 8.0, theme::c(0x2e2e30));
                    icons::paint(p, Rect::from_center_size(c, vec2(14.0, 14.0)), Icon::Close, Tokens::text_dim());
                }
            },
        );
    }

    /// Two fingers turned on the glass: a view square to a face turns a quarter that way (as in the reference).
    pub fn touch_turn(&mut self, clockwise: bool) {
        // A turn still under way goes on from where it ends: every quarter the fingers make counts.
        let to = match &self.anim {
            None => Some(self.camera),
            Some(a) => a.turn.then_some(a.to),
        };
        if let Some(mut to) = to.filter(shapecraft_render::Camera::is_ortho) {
            to.roll += if clockwise { -1.0 } else { 1.0 } * std::f64::consts::FRAC_PI_2;
            self.animate_to(to);
            if let Some(a) = &mut self.anim {
                a.turn = true;
            }
        }
    }
}

/// A response that does nothing, for the view while the pen's press is something else's.
fn nothing(ui: &Ui) -> Response {
    ui.interact(Rect::NOTHING, ui.scope_id().with("viewport-wheel"), Sense::hover())
}

/// An action's name in the wheel: centered, on two lines at most.
fn name(text: &str, font: FontId, color: Color32) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple(text.to_string(), font, color, 60.0);
    job.halign = egui::Align::Center;
    job.wrap.max_rows = 2;
    job
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use egui::{Event, Modifiers};
    use glam::DVec2;
    use serde_json::json;

    use super::super::in_app::{button, frame, frame_after, screen, sketch_with, tap};
    use super::*;
    use crate::tablet::{NativeTouch, Pointer, PointerPhase, PointerTool};

    /// A pen on this computer's screen, through the same router as the real one.
    struct Pen {
        ctx: egui::Context,
        touch: NativeTouch,
        _one: Result<std::sync::MutexGuard<'static, ()>, std::sync::PoisonError<std::sync::MutexGuard<'static, ()>>>,
    }

    impl Pen {
        fn new(ctx: &egui::Context) -> Self {
            Self { ctx: ctx.clone(), touch: NativeTouch::default(), _one: crate::tablet::PEN_HOLD_TEST.lock() }
        }

        fn frame(&mut self, ws: &mut Workspace, does: Option<(PointerPhase, Pos2)>) {
            let pen = does.map(|(phase, pos)| Pointer { tool: PointerTool::Pen, id: 1, phase, pos, button: 0 });
            let mut raw = egui::RawInput { screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0))), ..Default::default() };
            self.touch.input(&mut raw, Some(pen.into_iter().collect()), Some(ws));
            let mut out = self.ctx.run_ui(raw, |ui| ws.ui(ui, None));
            out.textures_delta.clear();
            self.touch.after_frame(&self.ctx, ws.viewport_hot);
        }

        /// Puts the pen down at `at` and holds it still for long enough.
        fn hold(&mut self, ws: &mut Workspace, at: Pos2) {
            self.frame(ws, Some((PointerPhase::Hover, at)));
            self.frame(ws, Some((PointerPhase::Down, at)));
            self.frame(ws, None);
            std::thread::sleep(std::time::Duration::from_millis(600));
            self.frame(ws, None);
            self.frame(ws, None);
        }

        fn slide(&mut self, ws: &mut Workspace, from: Pos2, to: Pos2) {
            for k in 1..=8 {
                self.frame(ws, Some((PointerPhase::Move, from + (to - from) * (k as f32 / 8.0))));
            }
        }

        fn lift(&mut self, ws: &mut Workspace, at: Pos2) {
            self.frame(ws, Some((PointerPhase::Up, at)));
            for _ in 0..4 {
                self.frame(ws, None);
            }
        }
    }

    fn labels(ws: &Workspace) -> Vec<&'static str> {
        ws.wheel.as_ref().unwrap().items.iter().map(|d| d.map_or("", |d| d.label)).collect()
    }

    fn at_label(ws: &Workspace, label: &str) -> Pos2 {
        let i = labels(ws).iter().position(|l| *l == label).unwrap_or_else(|| panic!("{label} in {:?}", labels(ws)));
        ws.wheel.as_ref().unwrap().place(i)
    }

    fn elements(ws: &Workspace) -> usize {
        ws.session.doc.sketches.iter().map(|s| s.entities.len()).sum()
    }

    /// A box seen from the default side, no sketch open, and a spot on its top face.
    fn a_box() -> (Workspace, egui::Context, Pos2) {
        let (mut ws, ctx) = sketch_with(&[]);
        ws.settings.animate_camera = false;
        ws.session.execute("exit_sketching", &json!({})).unwrap();
        ws.session.execute("primitive", &json!({"kind": "box", "width": 40, "depth": 40, "height": 20})).unwrap();
        ws.session.selection.clear();
        ws.tool = Tool::Idle;
        ws.zoom_to_fit();
        for _ in 0..5 {
            frame(&ctx, &mut ws, Vec::new());
        }
        let body = ws.session.doc.bodies[0].id;
        // A spot well inside a face, clear of the tool column on the left.
        let at = (600..1100)
            .step_by(10)
            .flat_map(|x| (150..750).step_by(10).map(move |y| pos2(x as f32, y as f32)))
            .find(|p| {
                let face = |q: Pos2| match ws.pick_at(q) {
                    Some((Pick::Face { body: b, face }, _)) if b == body => Some(face),
                    _ => None,
                };
                let f = face(*p);
                f.is_some() && [(-30.0, 0.0), (30.0, 0.0), (0.0, -30.0), (0.0, 30.0)].iter().all(|(x, y)| face(*p + vec2(*x, *y)) == f)
            })
            .unwrap();
        (ws, ctx, at)
    }

    #[test]
    fn holding_the_pen_opens_a_wheel_and_letting_go_leaves_it_open() {
        let (mut ws, ctx) = sketch_with(&[]);
        ws.tool = Tool::Line { first: None, last: None };
        let mut pen = Pen::new(&ctx);
        let at = pos2(700.0, 400.0);
        pen.hold(&mut ws, at);
        assert_eq!(ws.wheel.as_ref().unwrap().center, at);
        // Line is in hand, so its place puts it down.
        assert_eq!(labels(&ws), ["Select", "Rectangle", "Arc", "Trim", "More", "Exit Sketching", "Undo", "Circle"]);
        pen.lift(&mut ws, at);
        assert!(ws.wheel.is_some() && ws.context_menu.is_none(), "it waits for a tap");
        assert!(matches!(ws.tool, Tool::Line { last: None, .. }), "nothing was started: {:?}", ws.tool);
        // A tap on one of them runs it, and draws nothing under it.
        let to = at_label(&ws, "Circle");
        pen.frame(&mut ws, Some((PointerPhase::Hover, to)));
        assert_eq!(ws.wheel.as_ref().unwrap().lit, Some(7));
        pen.frame(&mut ws, Some((PointerPhase::Down, to)));
        pen.lift(&mut ws, to);
        assert!(ws.wheel.is_none() && matches!(ws.tool, Tool::Circle { center: None }), "{:?}", ws.tool);
        assert_eq!(elements(&ws), 0);
    }

    #[test]
    fn sliding_to_an_action_and_lifting_runs_it() {
        let (mut ws, ctx) = sketch_with(&[]);
        ws.tool = Tool::Line { first: None, last: None };
        let mut pen = Pen::new(&ctx);
        let at = pos2(700.0, 400.0);
        pen.hold(&mut ws, at);
        let to = at_label(&ws, "Rectangle");
        pen.slide(&mut ws, at, to);
        assert_eq!(ws.wheel.as_ref().unwrap().lit, Some(1));
        pen.lift(&mut ws, to);
        assert!(ws.wheel.is_none() && matches!(ws.tool, Tool::Rectangle { first: None }), "{:?}", ws.tool);
        assert_eq!(elements(&ws), 0);
        // Brought back to the middle, it does nothing.
        pen.hold(&mut ws, at);
        pen.slide(&mut ws, at, to);
        pen.slide(&mut ws, to, at);
        pen.lift(&mut ws, at);
        assert!(ws.wheel.is_none() && ws.context_menu.is_none() && matches!(ws.tool, Tool::Rectangle { first: None }), "{:?}", ws.tool);
        // More is the right-click menu.
        pen.hold(&mut ws, at);
        let more = at_label(&ws, "More");
        pen.slide(&mut ws, at, more);
        pen.lift(&mut ws, more);
        assert!(ws.context_menu.is_some_and(|(p, ..)| p == at) && ws.wheel.is_none());
    }

    /// How many points the open sketch's first curve has.
    fn points(ws: &Workspace) -> usize {
        use shapecraft_doc::SketchEntity as E;
        match &ws.session.active_sketch().unwrap().entities[0] {
            E::Spline { points, .. } | E::ControlSpline { poles: points } => points.len(),
            e => panic!("{e:?}"),
        }
    }

    /// A spot on the spline, on its way up (`left`) or down, a little above its middle: in the middle of its reach.
    fn on_spline(ws: &Workspace, left: bool) -> Pos2 {
        let (from, to) = if left { (-20.0, 3.0) } else { (3.0, 25.0) };
        let on = |p: &Pos2| ws.open_spline(ws.pick_at(*p).map(|(p, _)| p)).is_some();
        let across = (0..=400).map(|k| screen(ws, DVec2::new(from + (to - from) * f64::from(k) / 400.0, 1.0)));
        let run: Vec<Pos2> = across.skip_while(|p| !on(p)).take_while(on).collect();
        run[run.len() / 2]
    }
    /// An open sketch with a spline seen from above, and a spot on it between two of its points.
    fn a_spline(control: bool) -> (Workspace, egui::Context, Pos2) {
        let shape = json!(["spline", {"points": [[-20, -15], [-5, 15], [12, 15], [25, -15]], "control": control}]);
        let (mut ws, ctx) = sketch_with(&[shape]);
        ws.settings.animate_camera = false;
        ws.tool = Tool::Idle;
        ws.zoom_to_fit();
        for _ in 0..5 {
            frame(&ctx, &mut ws, Vec::new());
        }
        let at = on_spline(&ws, true);
        (ws, ctx, at)
    }

    #[test]
    fn holding_the_pen_on_a_picked_spline_adds_a_point() {
        let (mut ws, ctx, at) = a_spline(false);
        let mut pen = Pen::new(&ctx);
        // Not picked, the curve is like anything else: the wheel opens.
        pen.hold(&mut ws, at);
        assert!(ws.wheel.is_some() && points(&ws) == 4);
        ws.wheel = None;
        pen.lift(&mut ws, at);
        ws.session.selection.clear();
        // A tap picks it, and then holding the pen on it adds a point, even with the wheel off.
        for (on, n) in [(true, 5), (false, 6)] {
            ws.settings.pen_wheel = on;
            ws.escape();
            let at = if on { at } else { on_spline(&ws, false) };
            pen.frame(&mut ws, Some((PointerPhase::Hover, at)));
            pen.frame(&mut ws, Some((PointerPhase::Down, at)));
            pen.lift(&mut ws, at);
            assert!(matches!(ws.session.selection[..], [Pick::SketchEntity { entity: 0, .. }]), "{:?}", ws.session.selection);
            std::thread::sleep(std::time::Duration::from_millis(500));
            pen.hold(&mut ws, at);
            assert_eq!(points(&ws), n);
            assert!(ws.wheel.is_none());
            let picked = ws.session.selection.clone();
            assert!(matches!(picked[..], [Pick::SketchPoint { entity: 0, .. }]), "{picked:?}");
            // As in the reference, the rest of the press does nothing: no drag, no menu, no other pick.
            let before = ws.session.active_sketch().unwrap().entities.clone();
            let to = at + vec2(-60.0, -40.0);
            pen.slide(&mut ws, at, to);
            pen.lift(&mut ws, to);
            assert_eq!(ws.session.active_sketch().unwrap().entities, before);
            assert_eq!(ws.session.selection, picked);
            assert!(ws.context_menu.is_none() && ws.wheel.is_none() && ws.area.is_none());
        }
        // The Delete key takes the point away again, and then the pen boxes as before.
        let delete = Event::Key { key: egui::Key::Delete, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        frame(&ctx, &mut ws, vec![delete]);
        assert_eq!(points(&ws), 5);
        assert!(ws.session.selection.is_empty());
        let (from, to) = (pos2(700.0, 750.0), pos2(850.0, 820.0));
        pen.frame(&mut ws, Some((PointerPhase::Hover, from)));
        pen.frame(&mut ws, Some((PointerPhase::Down, from)));
        pen.slide(&mut ws, from, to);
        assert!(ws.area.is_some());
        pen.lift(&mut ws, to);
        // With a drawing tool in hand it's the same, and the tool stays on.
        ws.tool = super::super::pen_lift::tests::CURVE;
        let at = on_spline(&ws, false);
        pen.frame(&mut ws, Some((PointerPhase::Hover, at)));
        pen.frame(&mut ws, Some((PointerPhase::Down, at)));
        pen.lift(&mut ws, at);
        assert!(matches!(ws.session.selection[..], [Pick::SketchEntity { entity: 0, .. }]), "{:?}", ws.session.selection);
        std::thread::sleep(std::time::Duration::from_millis(500));
        pen.hold(&mut ws, at);
        pen.lift(&mut ws, at);
        assert!(points(&ws) == 6 && elements(&ws) == 1 && ws.wheel.is_none());
        assert!(matches!(ws.session.selection[..], [Pick::SketchPoint { entity: 0, .. }]), "{:?}", ws.session.selection);
        assert!(matches!(&ws.tool, Tool::Spline { points, .. } if points.is_empty()), "{:?}", ws.tool);
        // But a pen that rests on its end before it draws on from there does draw on, out of the wheel or without it.
        let sketch = ws.session.active_sketch.unwrap();
        for (on, n) in [(false, 7), (true, 8)] {
            ws.settings.pen_wheel = on;
            ws.session.selection = vec![Pick::SketchEntity { sketch, entity: 0 }];
            let line: Vec<Pos2> = ws.session.active_sketch().unwrap().entities[0].outline().iter().map(|p| screen(&ws, *p)).collect();
            let from = *line.iter().rev().find(|p| p.distance(line[line.len() - 1]) > 10.0).unwrap();
            assert!(ws.open_spline(ws.pick_at(from).map(|(p, _)| p)).is_some(), "a little way from its end, on the curve");
            std::thread::sleep(std::time::Duration::from_millis(500));
            pen.hold(&mut ws, from);
            assert_eq!((points(&ws), ws.wheel.is_some()), (n - 1, on));
            pen.slide(&mut ws, from, from + vec2(20.0, -170.0));
            pen.lift(&mut ws, from + vec2(20.0, -170.0));
            assert_eq!((points(&ws), elements(&ws), ws.wheel.is_some()), (n, 1, false));
        }
    }

    #[test]
    fn the_pen_drags_a_splines_handle_at_once_or_after_a_rest() {
        let (mut ws, ctx, at) = a_spline(false);
        let mut pen = Pen::new(&ctx);
        pen.frame(&mut ws, Some((PointerPhase::Hover, at)));
        pen.frame(&mut ws, Some((PointerPhase::Down, at)));
        pen.lift(&mut ws, at);
        let set = |ws: &Workspace| match &ws.session.active_sketch().unwrap().entities[0] {
            shapecraft_doc::SketchEntity::Spline { handles, .. } => handles.get(1).copied().flatten(),
            e => panic!("{e:?}"),
        };
        for rest in [false, true] {
            assert!(matches!(ws.session.selection[..], [Pick::SketchEntity { entity: 0, .. }]), "{:?}", ws.session.selection);
            let picked = ws.session.selection.clone();
            let dot = ws.spline_handles().into_iter().find(|d| d.index == 1 && d.side > 0.0).unwrap();
            // The tip lands a little beside the dot.
            let (from, by) = (screen(&ws, dot.end) + vec2(3.0, -4.0), vec2(35.0, -45.0));
            let before = set(&ws);
            if rest {
                pen.hold(&mut ws, from);
            } else {
                std::thread::sleep(std::time::Duration::from_millis(500));
                pen.frame(&mut ws, Some((PointerPhase::Hover, from)));
                pen.frame(&mut ws, Some((PointerPhase::Down, from)));
            }
            assert!(ws.wheel.is_none() && points(&ws) == 4 && set(&ws) == before, "resting on it does nothing");
            pen.slide(&mut ws, from, from + by);
            pen.lift(&mut ws, from + by);
            let now = ws.spline_handles().into_iter().find(|d| d.index == 1 && d.side > 0.0).unwrap();
            assert!(now.set && screen(&ws, now.end).distance(from + by - vec2(3.0, -4.0)) < 1.0, "{now:?}");
            assert_eq!(ws.session.selection, picked);
            assert!(ws.wheel.is_none() && ws.context_menu.is_none() && ws.area.is_none() && points(&ws) == 4);
        }
    }

    #[test]
    fn a_held_control_spline_gets_a_point_and_nothing_is_picked() {
        let (mut ws, ctx, at) = a_spline(true);
        let mut pen = Pen::new(&ctx);
        pen.frame(&mut ws, Some((PointerPhase::Hover, at)));
        pen.frame(&mut ws, Some((PointerPhase::Down, at)));
        pen.lift(&mut ws, at);
        std::thread::sleep(std::time::Duration::from_millis(500));
        pen.hold(&mut ws, at);
        assert_eq!(points(&ws), 5, "one point for one hold");
        pen.lift(&mut ws, at);
        assert_eq!(points(&ws), 5);
        assert!(ws.session.selection.is_empty() && ws.context_menu.is_none() && ws.wheel.is_none(), "{:?}", ws.session.selection);
    }

    #[test]
    fn the_right_click_menu_over_a_spline_adds_a_point() {
        use super::super::in_app::painted;
        let (mut ws, ctx, at) = a_spline(false);
        let right = |pressed| Event::PointerButton { pos: at, button: egui::PointerButton::Secondary, pressed, modifiers: Modifiers::NONE };
        frame(&ctx, &mut ws, vec![Event::PointerMoved(at)]);
        frame(&ctx, &mut ws, vec![right(true)]);
        frame(&ctx, &mut ws, vec![right(false)]);
        frame(&ctx, &mut ws, Vec::new());
        assert!(ws.context_menu.is_some());
        let row = painted(&ctx, &mut ws).into_iter().find(|(t, ..)| t == "NewSplinePoint").unwrap().1;
        tap(&ctx, &mut ws, row);
        assert_eq!(points(&ws), 5);
        assert!(matches!(ws.session.selection[..], [Pick::SketchPoint { entity: 0, .. }]), "{:?}", ws.session.selection);
        // Over a line there is no such row.
        ws.session.execute("line", &json!({"a": [-20, -15], "b": [25, -15]})).unwrap();
        ws.session.selection.clear();
        frame(&ctx, &mut ws, Vec::new());
        let at = screen(&ws, DVec2::new(3.0, -15.0));
        let under = ws.pick_at(at).map(|(p, _)| p);
        assert!(matches!(under, Some(Pick::SketchEntity { entity: 1, .. })), "{under:?}");
        ws.context_menu = Some((at, under, ws.now));
        let rows = painted(&ctx, &mut ws);
        assert!(rows.iter().any(|(t, ..)| t == "FindOpenEnds") && !rows.iter().any(|(t, ..)| t == "NewSplinePoint"));
    }
    #[test]
    fn a_tap_off_the_wheel_only_closes_it_and_so_does_escape() {
        let (mut ws, ctx) = sketch_with(&[]);
        ws.tool = Tool::Line { first: None, last: None };
        let mut pen = Pen::new(&ctx);
        let at = pos2(700.0, 400.0);
        for off in [pos2(1000.0, 650.0), at] {
            pen.hold(&mut ws, at);
            pen.lift(&mut ws, at);
            assert!(ws.wheel.is_some());
            pen.frame(&mut ws, Some((PointerPhase::Down, off)));
            pen.lift(&mut ws, off);
            assert!(ws.wheel.is_none(), "closed by a tap at {off:?}");
            assert!(matches!(ws.tool, Tool::Line { last: None, .. }), "the tap did nothing else: {:?}", ws.tool);
        }
        pen.hold(&mut ws, at);
        pen.lift(&mut ws, at);
        ws.escape();
        assert!(ws.wheel.is_none() && matches!(ws.tool, Tool::Line { .. }), "Escape closes the wheel first");
        // So does any shortcut, which still does its own.
        pen.hold(&mut ws, at);
        pen.lift(&mut ws, at);
        let r = Event::Key { key: egui::Key::R, physical_key: None, pressed: true, repeat: false, modifiers: Modifiers::NONE };
        frame(&ctx, &mut ws, vec![r]);
        assert!(ws.wheel.is_none() && matches!(ws.tool, Tool::Rectangle { .. }), "{:?}", ws.tool);
    }

    #[test]
    fn sliding_out_past_the_rim_draws_from_where_the_pen_rested() {
        let (mut ws, ctx) = sketch_with(&[]);
        ws.tool = Tool::Line { first: None, last: None };
        let mut pen = Pen::new(&ctx);
        let (at, to) = (pos2(700.0, 400.0), pos2(1000.0, 400.0));
        pen.hold(&mut ws, at);
        assert!(ws.wheel.is_some());
        pen.slide(&mut ws, at, to);
        assert!(ws.wheel.is_none() && ws.sketch_drag == Some(at), "{:?}", ws.sketch_drag);
        pen.lift(&mut ws, to);
        assert_eq!(elements(&ws), 1, "one line");
        // With no tool on, it is an Area Selection from there.
        ws.tool = Tool::Idle;
        ws.session.selection.clear();
        let at = pos2(700.0, 600.0);
        pen.hold(&mut ws, at);
        pen.slide(&mut ws, at, pos2(1000.0, 700.0));
        assert!(ws.area.is_some_and(|a| a.start == at), "the box starts where the pen rested");
        pen.lift(&mut ws, pos2(1000.0, 700.0));
        assert!(ws.area.is_none() && ws.wheel.is_none());
    }

    #[test]
    fn over_a_face_the_actions_are_for_that_face() {
        let (mut ws, ctx, at) = a_box();
        let mut pen = Pen::new(&ctx);
        pen.hold(&mut ws, at);
        let shown = labels(&ws);
        for l in ["Sketch", "Extrude", "Offset Face", "Shell", "Fillet", "More", "Undo"] {
            assert!(shown.contains(&l), "{l} in {shown:?}");
        }
        assert!(ws.session.selection.is_empty(), "nothing is picked until one runs");
        let to = at_label(&ws, "Shell");
        pen.slide(&mut ws, at, to);
        pen.lift(&mut ws, to);
        assert!(matches!(ws.tool, Tool::Shell(_)), "{:?}", ws.tool);
        assert!(matches!(ws.session.selection[..], [Pick::Face { .. }]), "{:?}", ws.session.selection);
        // Now Shell is at work: the wheel offers to finish or drop it (off its arrow).
        let off = pos2(420.0, 760.0);
        pen.hold(&mut ws, off);
        assert_eq!(labels(&ws)[..2], ["Done", "Cancel"]);
        let to = at_label(&ws, "Cancel");
        pen.slide(&mut ws, off, to);
        pen.lift(&mut ws, to);
        assert!(!matches!(ws.tool, Tool::Shell(_)), "{:?}", ws.tool);
    }

    #[test]
    fn over_nothing_with_nothing_picked_the_wheel_starts_things() {
        let (mut ws, ctx, _) = a_box();
        let mut pen = Pen::new(&ctx);
        // In a corner, so the wheel moves in to fit.
        let at = pos2(ws.viewport_rect.right() - 60.0, ws.viewport_rect.bottom() - 60.0);
        pen.hold(&mut ws, at);
        let Some(w) = ws.wheel.clone() else { panic!("no wheel") };
        assert!(ws.viewport_rect.contains_rect(Rect::from_center_size(w.center, vec2(2.0, 2.0) * RIM)), "{:?}", w.center);
        assert_eq!(w.lit, None, "nothing is lit before the pen moves");
        assert_eq!(labels(&ws), ["Sketch", "Box", "Measure", "Zoom to Fit", "More", "Redo", "Undo", "Cylinder"]);
        let to = at_label(&ws, "Cylinder");
        pen.slide(&mut ws, at, to);
        pen.lift(&mut ws, to);
        assert!(matches!(&ws.tool, Tool::Primitive(t) if t.name() == "Cylinder"), "{:?}", ws.tool);
    }

    #[test]
    fn a_pen_on_an_arrow_pulls_it_and_opens_no_wheel() {
        let (mut ws, ctx, at) = a_box();
        tap(&ctx, &mut ws, at);
        assert!(matches!(ws.tool, Tool::OffsetFace(_)), "{:?}", ws.tool);
        let arrow = (0..1400)
            .step_by(4)
            .flat_map(|x| (0..900).step_by(4).map(move |y| pos2(x as f32, y as f32)))
            .find(|p| ws.single_arrow_hit(*p))
            .unwrap();
        let mut pen = Pen::new(&ctx);
        pen.hold(&mut ws, arrow);
        assert!(ws.wheel.is_none());
        pen.lift(&mut ws, arrow);
    }

    #[test]
    fn two_pen_taps_a_little_apart_take_the_whole_body() {
        let (mut ws, ctx, at) = a_box();
        // Farther apart and slower than a mouse's double-click.
        for (apart, wait, whole) in [(11.0, 0.3, true), (11.0, 0.7, false), (24.0, 0.1, false)] {
            ws.session.selection.clear();
            ws.tool = Tool::Idle;
            frame_after(&ctx, &mut ws, Vec::new(), 1.0);
            ws.pen_input = true;
            let second = at + vec2(apart, 0.0);
            frame(&ctx, &mut ws, vec![Event::PointerMoved(at), button(at, true)]);
            frame(&ctx, &mut ws, vec![button(at, false)]);
            assert!(matches!(ws.session.selection[..], [Pick::Face { .. }]), "one tap: the face, not {:?}", ws.session.selection);
            frame_after(&ctx, &mut ws, vec![Event::PointerMoved(second)], wait);
            frame(&ctx, &mut ws, vec![button(second, true)]);
            frame(&ctx, &mut ws, vec![button(second, false)]);
            let body = matches!(ws.session.selection[..], [Pick::Body { .. }]);
            assert_eq!(body, whole, "{apart} points apart after {wait} s: {:?}", ws.session.selection);
        }
    }

    #[test]
    fn quick_taps_of_a_drawing_tool_stay_points() {
        let (mut ws, ctx) = sketch_with(&[]);
        ws.settings.show_grid = false;
        // (The one tool whose points the pen taps: the others draw in one stroke, `pen_shapes`.)
        ws.tool = Tool::ByPoints { shape: crate::workspace::tools::PointShape::Circle3, pts: Vec::new() };
        (ws.snap_opts.grid, ws.snap_opts.guide_lines, ws.snap_opts.guide_points) = (false, false, false);
        ws.pen_input = true;
        let (a, b) = (screen(&ws, DVec2::ZERO), screen(&ws, DVec2::ZERO) + vec2(12.0, 0.0));
        for (k, at) in [a, b].into_iter().enumerate() {
            tap(&ctx, &mut ws, at);
            assert!(ws.tool.placed().len() == k + 1 && ws.pen_tap.is_none(), "{k}: {:?} {:?}", ws.tool, ws.pen_tap);
        }
    }

    /// The pen with a key held, dragging and then hovering.
    #[test]
    fn a_modifier_lets_the_pen_move_the_view() {
        let (mut ws, ctx, _) = a_box();
        let held = |ws: &mut Workspace, m: Modifiers, mut events: Vec<Event>| {
            let screen_rect = Some(Rect::from_min_size(Pos2::ZERO, vec2(1400.0, 900.0)));
            ws.pen_input = true;
            events.insert(0, Event::ModifiersChanged(m));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| ws.ui(ui, None));
            out.textures_delta.clear();
        };
        let from = pos2(420.0, 760.0);
        for (m, what) in [(Modifiers::SHIFT, "orbit"), (Modifiers::CTRL, "pan"), (Modifiers::ALT, "zoom")] {
            for touching in [true, false] {
                let was = ws.camera;
                held(&mut ws, m, vec![Event::PointerMoved(from)]);
                held(&mut ws, m, Vec::new());
                if touching {
                    held(&mut ws, m, vec![button(from, true)]);
                }
                held(&mut ws, m, vec![Event::PointerMoved(from + vec2(4.0, 0.0))]);
                assert!((was.yaw, was.distance, was.target) == (ws.camera.yaw, ws.camera.distance, ws.camera.target), "{what} waits");
                for k in 1..=6 {
                    held(&mut ws, m, vec![Event::PointerMoved(from + vec2(10.0, 10.0) * k as f32)]);
                }
                assert!(ws.area.is_none(), "{what}: no box");
                if touching {
                    held(&mut ws, m, vec![button(from + vec2(60.0, 60.0), false)]);
                }
                let now = ws.camera;
                let moved = (now.yaw != was.yaw, now.distance != was.distance, now.target != was.target);
                match what {
                    "orbit" => assert!(moved.0 && !moved.1, "{what} (touching: {touching}): {moved:?}"),
                    "pan" => assert!(!moved.0 && !moved.1 && moved.2, "{what} (touching: {touching}): {moved:?}"),
                    _ => assert!(!moved.0 && moved.1, "{what} (touching: {touching}): {moved:?}"),
                }
                held(&mut ws, Modifiers::NONE, vec![Event::PointerMoved(from)]);
            }
        }
        assert!(ws.session.selection.is_empty());
    }

    /// The pen's button pressed twice opens what Preferences say where the pen is, and twice again closes it.
    #[test]
    fn the_button_pressed_twice_opens_search_or_the_wheel() {
        let (mut ws, ctx, _) = a_box();
        let mut pen = Pen::new(&ctx);
        let at = pos2(760.0, 780.0);
        for _ in 0..2 {
            pen.frame(&mut ws, Some((PointerPhase::Hover, at)));
        }
        ws.context_menu = Some((at, None, ws.now));
        ws.pen_button_twice("Search Commands", at);
        pen.frame(&mut ws, Some((PointerPhase::Hover, at)));
        assert!(ws.search.as_ref().is_some_and(|s| s.at_pointer) && ws.context_menu.is_none());
        ws.pen_button_twice("Search Commands", at);
        pen.frame(&mut ws, Some((PointerPhase::Hover, at)));
        assert!(ws.search.is_none(), "twice again closes it");
        ws.pen_button_twice("Action Wheel", at);
        for _ in 0..2 {
            pen.frame(&mut ws, Some((PointerPhase::Hover, at)));
        }
        // It waits for a tap, though the pen never touched.
        let more = ws.wheel.as_ref().map(|w| w.place(MORE_AT)).unwrap();
        pen.frame(&mut ws, Some((PointerPhase::Hover, more)));
        assert_eq!(ws.wheel.as_ref().and_then(|w| w.lit), Some(MORE_AT));
        for phase in [PointerPhase::Down, PointerPhase::Up] {
            pen.frame(&mut ws, Some((phase, more)));
        }
        assert!(ws.wheel.is_none() && ws.context_menu.is_some(), "a tap on More opens the menu");
        // With a window open that takes the keys, nothing.
        ws.context_menu = None;
        ws.prefs_open = true;
        ws.pen_button_twice("Search Commands", at);
        ws.pen_button_twice("Action Wheel", at);
        assert!(ws.search.is_none() && ws.wheel.is_none());
    }

    /// Two fingers turned clockwise turn what's drawn clockwise.
    #[test]
    fn two_fingers_turn_a_flat_view_a_quarter() {
        let (mut ws, ctx) = sketch_with(&[]);
        super::super::in_app::look_from(&ctx, &mut ws, shapecraft_render::StandardView::Top);
        let mid = screen(&ws, DVec2::ZERO);
        let up = |ws: &Workspace| {
            let d = screen(ws, DVec2::new(0.0, 10.0)) - mid;
            (d.x, d.y)
        };
        let before = up(&ws);
        ws.touch_turn(true);
        for _ in 0..3 {
            frame(&ctx, &mut ws, Vec::new());
        }
        let after = up(&ws);
        // Turned clockwise on screen (y runs down): (x, y) becomes (-y, x).
        assert!((after.0 + before.1).abs() < 0.5 && (after.1 - before.0).abs() < 0.5, "{before:?} → {after:?}");
    }

    /// The fingers that turn the view also slide and pinch a little: the turn still ends square, and two quick ones are
    /// a half turn. A slide in any other camera move stops it, as before.
    #[test]
    fn a_turn_ends_square_while_the_fingers_go_on_moving() {
        for quarters in [1, 2, 3] {
            let (mut ws, ctx) = sketch_with(&[]);
            super::super::in_app::look_from(&ctx, &mut ws, shapecraft_render::StandardView::Top);
            ws.settings.animate_camera = true;
            let (distance, target, right, up) = (ws.camera.distance, ws.camera.target, ws.camera.basis().0, ws.camera.basis().1);
            for k in 0..60 {
                if k % 5 == 0 && k / 5 < quarters {
                    ws.touch_turn(true);
                }
                if k < 30 {
                    ws.touch_pan(vec2(2.0, -1.0));
                    ws.touch_zoom(1.01, pos2(700.0, 420.0));
                }
                frame_after(&ctx, &mut ws, Vec::new(), 0.03);
            }
            assert!(ws.anim.is_none(), "it ended");
            // Clockwise on screen: what pointed right points down, then left, then up.
            let (now, back) = (ws.camera.basis().0, ws.camera.back());
            let want = [right, up, -right, -up][quarters as usize];
            assert!(now.distance(want) < 1e-9 && back.distance(glam::DVec3::Z) < 1e-9, "{quarters}: {now}, not {want}");
            assert!((ws.camera.distance * 1.01f64.powi(30) - distance).abs() < 1e-2 * distance, "the pinch counted");
            assert!(ws.camera.target.distance(target) > 1e-3, "and the slide");
        }
        let (mut ws, ctx) = sketch_with(&[]);
        ws.settings.animate_camera = true;
        ws.standard_view(shapecraft_render::StandardView::Top);
        frame_after(&ctx, &mut ws, Vec::new(), 0.03);
        assert!(ws.anim.is_some());
        ws.touch_pan(vec2(2.0, -1.0));
        assert!(ws.anim.is_none());
    }
}
