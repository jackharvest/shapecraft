//! The guide's card: a list of its topics, and a page for each with a moving picture, the steps and what else there is to
//! know. The app stays free behind it, to try the steps right away.

use std::sync::Arc;
use std::time::Duration;

use egui::epaint::RectShape;
use egui::{Align2, Color32, CursorIcon, FontId, Id, Pos2, Rect, Response, Sense, Stroke, StrokeKind, TextureId, Ui, Vec2, pos2, vec2};
use egui_wgpu::RenderState;
use shapecraft_kernel::Kernel;

use super::hand::Hand;
use super::player::Player;
use super::stage::SEEN;
use super::topics::{Part, TOPICS, Topic};
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::settings::Settings;
use crate::theme::{self, Tokens, radius};

const TITLE: &str = "Pen and Touch Guide";
const HEAD_H: f32 = 48.0;
const FOOT_H: f32 = 52.0;
/// The room beside the text.
const SIDE: f32 = 14.0;
/// Longer than a closing card takes to fade, in seconds.
const FADES_S: f64 = 1.0;
/// A picture that isn't there after this long shows that it's coming.
const PATIENT: Duration = Duration::from_millis(350);

const PEN: &str = "The pen picks and draws. It never moves the view, so you can put it down anywhere.";
const FINGERS: &str = "When you use a pen, fingers only move the view and press buttons. They never draw and never pick.";

/// What each move does: with the pen, and with fingers.
const MOVES: &[[&str; 3]] = &[
    ["Tap", "Pick a face, edge, curve or point, also with a drawing tool on", "Press a button"],
    ["Two quick taps", "Pick the whole body", "Look straight at the face"],
    ["Drag", "Draw a whole shape, pull an arrow or a dot, or draw a box to pick", "Turn the view"],
    ["Hold still", "Action wheel. On a picked curve: a new point", "On a list or panel: the right-click menu"],
    ["Two fingers", "", "Move and zoom"],
    ["Three-finger swipe", "", "Left: Undo. Right: Redo"],
    ["Back of the pen", "Rub out sketch curves", ""],
    ["Side button", "Once: Undo. Twice: Search Commands", ""],
    ["With a key held", "Shift: turn. Ctrl: move. Alt: zoom", ""],
];

const GOOD_TO_KNOW: &[&str] = &[
    "After you draw a circle or a rectangle, its sizes show. Tap its middle point to pick it.",
    "Older versions of ShapeCraft can't open a file with a green handle, a closed curve or an exact copy. For them, use File ▸ Save a Copy for Older Versions.",
];

/// The card's own window in egui.
pub(super) fn id() -> Id {
    Id::unique("pen-touch-guide")
}

/// The card lies there, over everything else.
pub(in crate::workspace) fn covers(ctx: &egui::Context, at: Pos2) -> bool {
    ctx.layer_id_at(at).is_some_and(|l| l.id == id())
}

/// What the card asks of the app.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Ask {
    /// Preferences ▸ Tablet, where the pen's other end and its button are set.
    PenSettings,
}

#[derive(Default)]
pub(crate) struct Guide {
    open: bool,
    /// The topic on the page; none: the list of them.
    at: Option<usize>,
    pub(super) wide: bool,
    /// How far it was dragged from where it comes up.
    moved: Vec2,
    /// It comes up, or has another size: all of it goes into the window.
    fits: bool,
    player: Option<Player>,
    /// The player's texture in the app's painter, and which one of the player's it is.
    shown: Option<(TextureId, u64)>,
    /// Players that were told to end.
    ending: Vec<Player>,
    /// Pictures to give back, and since when (0: not yet noted): a closing card still shows its own.
    gone: Vec<(TextureId, f64)>,
}

impl Guide {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// The topic on the page, by its name.
    pub fn topic(&self) -> Option<&'static str> {
        self.at.and_then(|i| TOPICS.get(i)).map(|t| t.id)
    }

    /// Every topic's name, in the list's order.
    pub fn topics() -> Vec<&'static str> {
        TOPICS.iter().map(|t| t.id).collect()
    }

    /// Opens the list, or a topic by its name. False: there's none of that name.
    pub fn open(&mut self, topic: Option<&str>) -> bool {
        let at = topic.map(|name| TOPICS.iter().position(|t| t.id == name));
        if at == Some(None) {
            return false;
        }
        self.fits |= !self.open;
        self.open = true;
        self.go(at.flatten());
        true
    }

    pub fn close(&mut self) {
        self.open = false;
        self.stop();
    }

    /// The app ends, and with it what the picture is drawn with.
    pub fn quit(&mut self) {
        self.close();
        let since = std::time::Instant::now();
        while self.ending.iter().any(|p| !p.ended()) && since.elapsed() < Duration::from_secs(3) {
            std::thread::sleep(Duration::from_millis(3));
        }
    }

    fn go(&mut self, to: Option<usize>) {
        self.at = to;
        // One that failed gets another try with another topic.
        if self.player.as_ref().is_some_and(Player::ended) {
            self.stop();
        }
    }

    fn stop(&mut self) {
        if let Some(p) = self.player.take() {
            p.end();
            self.ending.push(p);
        }
        self.gone.extend(self.shown.take().map(|s| (s.0, 0.0)));
    }

    pub fn ui(&mut self, ui: &mut Ui, rs: Option<&RenderState>, kernel: &Arc<dyn Kernel>, settings: &Settings) -> Option<Ask> {
        self.ending.retain(|p| !p.ended());
        if let Some(rs) = rs.filter(|_| !self.gone.is_empty()) {
            let now = ui.input(|i| i.time);
            self.gone.retain_mut(|(id, since)| {
                if *since == 0.0 {
                    *since = now;
                }
                let keep = now - *since < FADES_S;
                if !keep {
                    rs.renderer.write().free_texture(id);
                }
                keep
            });
        }
        if !self.open {
            return None;
        }
        // (It gets ready while the list is read.)
        if let (Some(rs), None) = (rs, &self.player) {
            self.player = Some(Player::start(rs, kernel.clone(), settings, ui.ctx()));
        }
        let ctx = ui.ctx().clone();
        let full = ctx.content_rect();
        let most = full.size() - vec2(16.0, Tokens::TITLEBAR_H + 20.0);
        let size = (if self.wide { vec2(720.0, 880.0) } else { vec2(440.0, 700.0) }).min(most).max(vec2(240.0, 200.0));
        // Beside the right column where there's room.
        let right = if full.width() > size.x + 300.0 { 54.0 } else { (full.width() - size.x) / 2.0 };
        let home = pos2(full.right() - right - size.x, full.top() + Tokens::TITLEBAR_H + 10.0);
        // Its head stays within reach.
        let mut at =
            (home + self.moved).clamp(pos2(full.left() + 90.0 - size.x, full.top()), pos2(full.right() - 90.0, full.bottom() - HEAD_H));
        if std::mem::take(&mut self.fits) {
            let room = full.shrink(8.0);
            at = at.min(room.max - size).max(room.min);
        }
        self.moved = at - home;
        // Over the view and its buttons, under every menu and window.
        let area = egui::Area::new(id()).order(egui::Order::Middle).fixed_pos(at).constrain(false);
        area.show(&ctx, |ui| self.card(ui, Rect::from_min_size(at, size), rs, settings)).inner
    }

    fn card(&mut self, ui: &mut Ui, card: Rect, rs: Option<&RenderState>, settings: &Settings) -> Option<Ask> {
        // What's behind takes nothing that lands on it.
        ui.allocate_rect(card, Sense::click_and_drag());
        let p = ui.painter().clone();
        let shade = Color32::from_black_alpha(if theme::is_light() { 40 } else { 110 });
        p.add(egui::epaint::Shadow { offset: [0, 6], blur: 28, spread: 0, color: shade }.as_shape(card, radius(12)));
        p.rect_filled(card, radius(12), Tokens::panel());
        p.rect_stroke(card, radius(12), Stroke::new(1.0, Tokens::panel_border()), StrokeKind::Inside);

        // The head: the way back, the title, bigger, close. It moves the card.
        let head = Rect::from_min_size(card.min, vec2(card.width(), HEAD_H));
        let grab = ui.interact(head, ui.scope_id().with("head"), Sense::click_and_drag()).on_hover_cursor(CursorIcon::Grab);
        if grab.dragged() {
            self.moved += grab.drag_delta();
            ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
            ui.ctx().request_repaint();
        }
        let spot = |k: f32| Rect::from_center_size(pos2(head.right() - 24.0 - 34.0 * k, head.center().y), vec2(30.0, 30.0));
        if key(ui, spot(0.0), "close", Icon::Close).clicked() {
            self.close();
            return None;
        }
        let r = spot(1.0);
        let bigger = quiet(ui, r, "bigger");
        arrows(ui, r.center(), self.wide);
        if bigger.clicked() {
            (self.wide, self.fits) = (!self.wide, true);
        }
        let topic = self.at.and_then(|i| TOPICS.get(i).map(|t| (i, t)));
        let mut left = head.left() + SIDE;
        if topic.is_some() {
            let r = Rect::from_center_size(pos2(head.left() + 24.0, head.center().y), vec2(30.0, 30.0));
            if key(ui, r, "back", Icon::ChevronLeft).clicked() {
                self.go(None);
            }
            left = r.right() + 6.0;
        }
        let title = tr(topic.map_or(TITLE, |(_, t)| t.title));
        p.with_clip_rect(head.with_max_x(spot(1.0).left() - 6.0)).text(
            pos2(left, head.center().y),
            Align2::LEFT_CENTER,
            title,
            theme::strong(15.0),
            Tokens::text_strong(),
        );

        let foot = if topic.is_some() { FOOT_H } else { 8.0 };
        let body = Rect::from_min_max(pos2(card.left(), head.bottom()), pos2(card.right(), card.bottom() - foot));
        let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(body));
        let mut ask = None;
        // A pen's or a finger's drag scrolls it, as the wheel does.
        egui::ScrollArea::vertical()
            .id_salt(("page", self.at))
            .auto_shrink([false, false])
            .scroll_source(egui::scroll_area::ScrollSource::ALL)
            .show(&mut inner, |ui| {
                ui.spacing_mut().item_spacing = Vec2::ZERO;
                match topic {
                    Some((i, t)) => ask = self.page(ui, i, t, rs, settings),
                    None => self.list(ui),
                }
            });
        if let Some((i, _)) = topic {
            self.feet(ui, card, i);
        }
        ask
    }

    fn list(&mut self, ui: &mut Ui) {
        if let Some(p) = &self.player {
            p.leave();
        }
        para(ui, tr("Tap a topic to see it done in a moving picture. The card stays open, so you can try it beside it."), Look::Dim);
        for part in [Part::Pen, Part::Fingers] {
            let (name, says) = if part == Part::Pen { ("Pen", PEN) } else { ("Fingers", FINGERS) };
            para(ui, tr(name), Look::Heading);
            para(ui, tr(says), Look::Dim);
            ui.add_space(4.0);
            for (i, t) in TOPICS.iter().enumerate().filter(|(_, t)| t.part == part) {
                if row(ui, t) {
                    self.go(Some(i));
                }
            }
        }
        para(ui, tr("All in one table"), Look::Heading);
        table(ui);
        para(ui, tr("Good to know"), Look::Heading);
        for note in GOOD_TO_KNOW {
            dot(ui, tr(note));
        }
        ui.add_space(12.0);
    }

    fn page(&mut self, ui: &mut Ui, i: usize, topic: &Topic, rs: Option<&RenderState>, settings: &Settings) -> Option<Ask> {
        let step = self.picture(ui, i, rs, settings);
        ui.add_space(6.0);
        for (k, text) in topic.steps.iter().enumerate() {
            let now = step == k + 1;
            let g = lay(ui, tr(text), theme::body(14.0), if now { Tokens::text_strong() } else { Tokens::text() }, 34.0);
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y.max(22.0) + 10.0), Sense::hover());
            let c = pos2(r.left() + SIDE + 11.0, r.top() + 16.0);
            let p = ui.painter();
            if now {
                p.rect_filled(r.shrink2(vec2(6.0, 0.0)), radius(8), Tokens::accent().gamma_multiply(0.16));
            }
            p.circle_filled(c, 11.0, if now { Tokens::accent() } else { theme::c(0x48484b) });
            p.text(c, Align2::CENTER_CENTER, format!("{}", k + 1), theme::strong(12.0), if now { Color32::WHITE } else { Tokens::text() });
            p.galley(pos2(r.left() + SIDE + 32.0, r.top() + 16.0 - (g.size().y.min(20.0)) / 2.0), g, Color32::PLACEHOLDER);
        }
        if !topic.notes.is_empty() {
            para(ui, tr("Good to know"), Look::Heading);
            for note in topic.notes {
                dot(ui, tr(note));
            }
        }
        let mut ask = None;
        if topic.id == "back" {
            let g = ui.painter().layout_no_wrap(tr("Pen Settings…").to_string(), theme::strong(13.0), Tokens::text_strong());
            let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), 48.0), Sense::hover());
            let r = Rect::from_min_size(pos2(r.left() + SIDE, r.top() + 10.0), vec2(g.size().x + 28.0, 30.0));
            if button(ui, r, "pen-settings", g, false).clicked() {
                ask = Some(Ask::PenSettings);
            }
        }
        ui.add_space(12.0);
        ask
    }

    /// The moving picture; the step it's at, from 1. A click stops it and lets it go on.
    fn picture(&mut self, ui: &mut Ui, i: usize, rs: Option<&RenderState>, settings: &Settings) -> usize {
        let (Some(rs), Some(player)) = (rs, &self.player) else { return 0 };
        let w = ui.available_width() - 2.0 * SIDE;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), w * SEEN.height() / SEEN.width()), Sense::hover());
        let ppp = ui.ctx().pixels_per_point();
        // On whole pixels, so every pixel of the picture is one of the screen.
        let whole = |v: f32| (v * ppp).round() / ppp;
        let r = Rect::from_min_size(pos2(whole(r.left() + SIDE), whole(r.top())), vec2(whole(w), whole(r.height())));
        let px = |v: f32| (v * ppp).round() as u32;
        // (With the title bar, which is cut off here.)
        let size = [px(r.width()), px(r.width() * SEEN.bottom() / SEEN.right())];
        player.watch(i, size, settings);
        let mut step = None;
        if let Some((now, view, n)) = player.shown() {
            let id = match self.shown {
                Some((id, was)) if was == n => id,
                Some((id, _)) => {
                    let mut painter = rs.renderer.write();
                    painter.update_egui_texture_from_wgpu_texture(&rs.device, &view, wgpu::FilterMode::Linear, id);
                    id
                }
                None => rs.renderer.write().register_native_texture(&rs.device, &view, wgpu::FilterMode::Linear),
            };
            self.shown = Some((id, n));
            step = Some((now, id));
        }
        let resp = ui.interact(r, ui.scope_id().with("picture"), Sense::click()).on_hover_cursor(CursorIcon::PointingHand);
        let p = ui.painter();
        p.rect_filled(r, radius(8), Tokens::window());
        if let Some((_, id)) = step {
            let uv = Rect::from_min_max(pos2(0.0, SEEN.top() / SEEN.bottom()), pos2(1.0, 1.0));
            p.add(RectShape::filled(r, radius(8), Color32::WHITE).with_texture(id, uv));
        }
        p.rect_stroke(r, radius(8), Stroke::new(1.0, Tokens::panel_border()), StrokeKind::Inside);
        if player.ended() {
            return 0;
        }
        let Some((step, _)) = step else {
            if player.watched() > PATIENT {
                disc(ui, r.center(), 20.0);
                crate::report::spinner(p, r.center(), ui.input(|i| i.time));
            }
            ui.ctx().request_repaint_after(Duration::from_millis(40));
            return 0;
        };
        let resting = player.resting();
        if resting {
            p.rect_filled(r, radius(8), Color32::from_black_alpha(90));
            triangle(ui, r.center(), 30.0);
        } else if resp.hovered() {
            bars(ui, r.right_bottom() - vec2(24.0, 24.0), 14.0);
        }
        if resp.clicked() {
            player.set_resting(!resting);
            ui.ctx().request_repaint();
        }
        step
    }

    /// The topic before, how far along this one is, and the one after.
    fn feet(&mut self, ui: &mut Ui, card: Rect, i: usize) {
        let y = card.bottom() - FOOT_H / 2.0;
        ui.painter().line_segment(
            [pos2(card.left(), card.bottom() - FOOT_H), pos2(card.right(), card.bottom() - FOOT_H)],
            Stroke::new(1.0, Tokens::panel_border()),
        );
        ui.painter().text(
            pos2(card.center().x, y),
            Align2::CENTER_CENTER,
            format!("{} / {}", i + 1, TOPICS.len()),
            theme::body(12.0),
            Tokens::text_dim(),
        );
        let label = |s: &str, c: Color32| ui.painter().layout_no_wrap(tr(s).to_string(), theme::strong(13.0), c);
        let (back, on) = (label("Previous", Tokens::text_strong()), label("Next", Color32::WHITE));
        let w = |g: &egui::Galley| vec2(g.size().x + 34.0, 32.0);
        let l = Rect::from_min_size(pos2(card.left() + SIDE, y - 16.0), w(&back));
        let r = Rect::from_min_size(pos2(card.right() - SIDE - w(&on).x, y - 16.0), w(&on));
        if button(ui, l, "previous", back, false).clicked() {
            self.go(i.checked_sub(1));
        }
        if button(ui, r, "next", on, true).clicked() {
            self.go((i + 1 < TOPICS.len()).then_some(i + 1));
        }
    }
}

/// The guide's card on Home ▸ Get Started: the pen drawing a curve. True when it's pressed.
pub(crate) fn home_card(ui: &Ui, r: Rect) -> bool {
    let p = ui.painter();
    let hit = ui.interact(r.intersect(ui.clip_rect()), ui.scope_id().with("pen-guide-card"), Sense::click());
    p.rect_filled(r, radius(5), theme::hex(0x505050));
    p.galley(r.min + vec2(16.0, 15.0), p.layout(tr(TITLE).to_string(), theme::strong(14.0), Color32::WHITE, 140.0), Color32::WHITE);
    let tip = r.left_bottom() + vec2(48.0, -30.0);
    let ink = Stroke::new(2.0, Color32::WHITE);
    let way = [pos2(r.right() - 22.0, r.bottom() - 74.0), pos2(r.right() - 34.0, r.bottom() - 6.0), tip + vec2(34.0, 30.0), tip];
    p.add(egui::epaint::CubicBezierShape::from_points_stroke(way, false, Color32::TRANSPARENT, ink));
    p.circle_filled(way[0], 3.5, Color32::WHITE);
    Hand::still(tip).paint(p);
    if hit.hovered() {
        p.rect_stroke(r, radius(5), Stroke::new(2.0, Color32::from_white_alpha(70)), StrokeKind::Inside);
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    hit.clicked()
}

/// A round button of the head: nothing but its sign until the pointer is on it.
fn quiet(ui: &Ui, r: Rect, name: &str) -> Response {
    let resp = ui.interact(r, ui.scope_id().with(name), Sense::click());
    if resp.hovered() {
        ui.painter().rect_filled(r, radius(8), theme::c(0x48484b));
    }
    resp
}

fn key(ui: &Ui, r: Rect, name: &str, icon: Icon) -> Response {
    let resp = quiet(ui, r, name);
    icons::paint(ui.painter(), Rect::from_center_size(r.center(), vec2(15.0, 15.0)), icon, Tokens::text_strong());
    resp
}

fn button(ui: &Ui, r: Rect, name: &str, label: Arc<egui::Galley>, primary: bool) -> Response {
    let resp = ui.interact(r, ui.scope_id().with(name), Sense::click());
    let fill = if primary { Tokens::accent() } else { theme::c(0x3a3a3e) };
    ui.painter().rect_filled(r, radius(8), if resp.hovered() { fill.gamma_multiply(1.15) } else { fill });
    ui.painter().galley(r.center() - label.size() / 2.0, label, Tokens::text_strong());
    resp
}

/// Two arrows apart (the card gets bigger) or toward each other.
fn arrows(ui: &Ui, c: Pos2, together: bool) {
    let ink = Stroke::new(1.5, Tokens::text_strong());
    for s in [1.0, -1.0] {
        let at = |x: f32, y: f32| c + vec2(x, -y) * s;
        let (tip, turn) = if together { (1.6, 1.0) } else { (6.0, -1.0) };
        ui.painter().line_segment([at(1.6, 1.6), at(6.0, 6.0)], ink);
        ui.painter().line_segment([at(tip, tip), at(tip + 4.2 * turn, tip)], ink);
        ui.painter().line_segment([at(tip, tip), at(tip, tip + 4.2 * turn)], ink);
    }
}

fn disc(ui: &Ui, c: Pos2, r: f32) {
    ui.painter().circle_filled(c, r, Color32::from_black_alpha(150));
    ui.painter().circle_stroke(c, r, Stroke::new(1.5, Color32::from_white_alpha(200)));
}

/// "Play", in a circle.
fn triangle(ui: &Ui, c: Pos2, r: f32) {
    disc(ui, c, r);
    let at = |x: f32, y: f32| c + vec2(x, y) * r;
    ui.painter().add(egui::Shape::convex_polygon(vec![at(-0.27, -0.42), at(0.47, 0.0), at(-0.27, 0.42)], Color32::WHITE, Stroke::NONE));
}

/// "Pause", in a circle.
fn bars(ui: &Ui, c: Pos2, r: f32) {
    disc(ui, c, r);
    for x in [-0.24, 0.24] {
        ui.painter().rect_filled(Rect::from_center_size(c + vec2(x * r, 0.0), vec2(0.2, 0.8) * r), 1.0, Color32::WHITE);
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Heading,
    Dim,
}

/// A text as wide as the page, `indent` from its left.
fn lay(ui: &Ui, text: &str, font: FontId, color: Color32, indent: f32) -> Arc<egui::Galley> {
    ui.painter().layout(text.to_string(), font, color, (ui.available_width() - 2.0 * SIDE - indent).max(40.0))
}

fn para(ui: &mut Ui, text: &str, look: Look) {
    let (font, color, above, below) = match look {
        Look::Heading => (theme::strong(14.0), Tokens::text_strong(), 14.0, 4.0),
        Look::Dim => (theme::body(12.5), Tokens::text_dim(), 0.0, 2.0),
    };
    let g = lay(ui, text, font, color, 0.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), above + g.size().y + below), Sense::hover());
    ui.painter().galley(pos2(r.left() + SIDE, r.top() + above), g, color);
}

fn dot(ui: &mut Ui, text: &str) {
    let g = lay(ui, text, theme::body(13.0), Tokens::text(), 14.0);
    let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), g.size().y + 6.0), Sense::hover());
    ui.painter().circle_filled(pos2(r.left() + SIDE + 4.0, r.top() + 9.0), 2.0, Tokens::text_dim());
    ui.painter().galley(pos2(r.left() + SIDE + 14.0, r.top()), g, Tokens::text());
}

/// A topic in the list; true when it's picked.
fn row(ui: &mut Ui, t: &Topic) -> bool {
    let g = lay(ui, tr(t.title), theme::body(14.0), Tokens::text_strong(), 62.0);
    let (r, resp) = ui.allocate_exact_size(vec2(ui.available_width(), (g.size().y + 16.0).max(40.0)), Sense::click());
    let p = ui.painter();
    if resp.hovered() {
        p.rect_filled(r.shrink2(vec2(6.0, 1.0)), radius(8), theme::c(0x3a3a3e));
    }
    let tile = Rect::from_center_size(pos2(r.left() + SIDE + 15.0, r.center().y), vec2(30.0, 30.0));
    p.rect_filled(tile, radius(7), theme::c(0x48484b));
    icons::paint(p, Rect::from_center_size(tile.center(), vec2(18.0, 18.0)), t.icon, Tokens::text_strong());
    p.galley(pos2(tile.right() + 12.0, r.center().y - g.size().y / 2.0), g, Tokens::text_strong());
    let end = Rect::from_center_size(pos2(r.right() - SIDE - 6.0, r.center().y), vec2(11.0, 11.0));
    icons::paint(p, end, Icon::ChevronRight, Tokens::text_dim());
    resp.clicked()
}

fn table(ui: &mut Ui) {
    let w = ui.available_width() - 2.0 * SIDE;
    // Where each column starts, as a part of the width.
    let starts = [0.0, 0.27, 0.66, 1.0];
    let heads = ["You do", "With the pen", "With fingers"];
    for (k, cells) in std::iter::once(&heads).chain(MOVES).enumerate() {
        let laid: Vec<_> = (0..3)
            .map(|c| {
                let (font, color) = match (k, c) {
                    (0, _) => (theme::body(11.5), Tokens::text_dim()),
                    (_, 0) => (theme::strong(12.0), Tokens::text_strong()),
                    _ => (theme::body(12.0), Tokens::text()),
                };
                let text = if cells[c].is_empty() { "" } else { tr(cells[c]) };
                ui.painter().layout(text.to_string(), font, color, (starts[c + 1] - starts[c]) * w - 10.0)
            })
            .collect();
        let h = laid.iter().map(|g| g.size().y).fold(0.0, f32::max) + 12.0;
        let (r, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), Sense::hover());
        let p = ui.painter();
        for (g, start) in laid.into_iter().zip(starts) {
            p.galley(pos2(r.left() + SIDE + start * w, r.top() + 6.0), g, Tokens::text());
        }
        p.line_segment([pos2(r.left() + SIDE, r.bottom()), pos2(r.right() - SIDE, r.bottom())], Stroke::new(1.0, Tokens::panel_border()));
    }
}
