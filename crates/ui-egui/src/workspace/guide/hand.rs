//! The guide's pen and fingers, drawn over its stage: an orange ring where the pen touches, a blue circle for a finger.

use egui::{Align2, Color32, Painter, Pos2, Shape, Stroke, Vec2, vec2};

use crate::theme::{self, Tokens};

const TOUCH: Color32 = Color32::from_rgb(255, 122, 0);
const FINGER: Color32 = Color32::from_rgb(40, 140, 255);
/// The way from the pen's tip to its other end: it leans to the right.
const LEAN: Vec2 = Vec2::new(0.574, -0.819);
const LENGTH: f32 = 168.0;
/// Half the barrel's width.
const HALF: f32 = 5.0;
/// How far off the glass a pen that doesn't touch is drawn.
const ABOVE: f32 = 11.0;
/// The other end, which rubs out.
const RUBBER: u32 = 0xe0655f;
/// How long a touch's ring spreads, and a side button stays lit, in seconds.
const SPREAD: f32 = 0.4;
const PRESSED: f32 = 0.3;

#[derive(Default)]
pub(super) struct Hand {
    pen: Option<Pos2>,
    /// Where a pen that went away was.
    last: Pos2,
    down: bool,
    /// Its other end points at the glass.
    pub back: bool,
    lift: f32,
    seen: f32,
    fingers: Vec<Pos2>,
    fingers_down: bool,
    fingers_here: bool,
    fingers_seen: f32,
    /// Rings of touches, with their age.
    rings: Vec<(Pos2, f32)>,
    /// Since the side button was pressed.
    side: Option<f32>,
    /// The name of what the pen goes to, right of this place, and how well it's seen.
    word: Option<(String, Pos2)>,
    word_here: bool,
    word_seen: f32,
}

/// Goes from `v` toward `to` by at most `by`.
fn toward(v: &mut f32, to: f32, by: f32) -> bool {
    let was = *v;
    *v += (to - was).clamp(-by, by);
    *v != was
}

impl Hand {
    /// A pen that touches there and doesn't move.
    pub fn still(at: Pos2) -> Self {
        Self { pen: Some(at), last: at, down: true, seen: 1.0, ..Self::default() }
    }

    /// Where the pen is, if it's there.
    pub fn place(&self) -> Option<Pos2> {
        self.pen
    }

    pub fn pen_at(&mut self, at: Pos2) {
        if self.pen.is_none() {
            self.lift = 1.0;
        }
        (self.pen, self.last) = (Some(at), at);
    }

    pub fn pen_gone(&mut self) {
        (self.pen, self.down) = (None, false);
    }

    pub fn touches(&mut self, down: bool) {
        self.down = down;
        if down {
            self.rings.push((self.last, 0.0));
        }
    }

    pub fn press_side(&mut self) {
        self.side = Some(0.0);
    }

    /// Fingers come near: they're seen before they touch.
    pub fn fingers_come(&mut self, at: Vec<Pos2>) {
        (self.fingers, self.fingers_here, self.fingers_down) = (at, true, false);
    }

    pub fn fingers_at(&mut self, at: Vec<Pos2>, down: bool) {
        if down && !self.fingers_down {
            self.rings.extend(at.iter().map(|p| (*p, 0.0)));
        }
        (self.fingers, self.fingers_down) = (at, down);
    }

    pub fn fingers_gone(&mut self) {
        (self.fingers_here, self.fingers_down) = (false, false);
    }

    pub fn say(&mut self, word: String, right_of: Pos2) {
        (self.word, self.word_here) = (Some((word, right_of)), true);
    }

    pub fn hush(&mut self) {
        self.word_here = false;
    }

    /// Lets time pass; whether that changes the picture.
    pub fn tick(&mut self, dt: f32) -> bool {
        for r in &mut self.rings {
            r.1 += dt;
        }
        self.side = self.side.map(|s| s + dt);
        let mut moves = !self.rings.is_empty() || self.side.is_some();
        self.rings.retain(|r| r.1 < SPREAD);
        self.side = self.side.filter(|s| *s < PRESSED);
        moves |= toward(&mut self.lift, if self.down { 0.0 } else { 1.0 }, dt / 0.09);
        moves |= toward(&mut self.seen, if self.pen.is_some() { 1.0 } else { 0.0 }, dt / 0.18);
        moves |= toward(&mut self.fingers_seen, if self.fingers_here { 1.0 } else { 0.0 }, dt / 0.18);
        moves |= toward(&mut self.word_seen, if self.word_here { 1.0 } else { 0.0 }, dt / 0.15);
        moves
    }

    pub fn paint(&self, p: &Painter) {
        for (at, age) in &self.rings {
            let u = age / SPREAD;
            let color = if self.fingers_seen > 0.0 { FINGER } else { TOUCH };
            p.circle_stroke(*at, 11.0 + 20.0 * u, Stroke::new(3.0 * (1.0 - u) + 0.5, color.gamma_multiply(1.0 - u)));
        }
        if self.fingers_seen > 0.0 {
            let far = if self.fingers_down { 0.0 } else { 1.0 };
            for at in &self.fingers {
                let r = 17.0 + 5.0 * far;
                let a = self.fingers_seen * (1.0 - 0.45 * far);
                p.circle_filled(*at, r, FINGER.gamma_multiply(0.62 * a));
                p.circle_stroke(*at, r, Stroke::new(2.5, Color32::WHITE.gamma_multiply(0.92 * a)));
            }
        }
        if let Some((word, at)) = self.word.as_ref().filter(|_| self.word_seen > 0.0) {
            let ink = Color32::WHITE.gamma_multiply(self.word_seen);
            let text = p.layout_no_wrap(word.clone(), theme::strong(15.0), ink);
            let r = Align2::LEFT_CENTER.anchor_size(*at + vec2(9.0, 0.0), text.size() + vec2(20.0, 12.0));
            p.rect_filled(r, 7.0, Tokens::accent().gamma_multiply(self.word_seen));
            p.galley(r.center() - text.size() / 2.0, text, ink);
        }
        if self.seen > 0.0 {
            self.pen(p);
        }
    }

    fn pen(&self, p: &Painter) {
        let (a, at) = (self.seen, self.last);
        if self.down {
            p.circle_stroke(at, 11.0, Stroke::new(3.0, TOUCH.gamma_multiply(a)));
        } else {
            // Where it points.
            p.circle_filled(at, 2.5, TOUCH.gamma_multiply(0.8 * a));
        }
        let tip = at + LEAN * (ABOVE * self.lift);
        let side = vec2(-LEAN.y, LEAN.x);
        let ink = |c: u32| Color32::from_rgb((c >> 16) as u8, (c >> 8) as u8, c as u8).gamma_multiply(a);
        // From the end at the glass: each part's start and end along the pen, half its width at both, and its colour.
        let part = |from: f32, to: f32, w0: f32, w1: f32, off: Vec2, color: Color32| {
            let at = |t: f32, w: f32| tip + LEAN * t + side * w + off;
            p.add(Shape::convex_polygon(vec![at(from, -w0), at(to, -w1), at(to, w1), at(from, w0)], color, Stroke::NONE));
        };
        let shade = vec2(5.0, 7.0) * (0.5 + 0.5 * self.lift);
        let dark = Color32::from_black_alpha(60).gamma_multiply(a);
        part(8.0, LENGTH, 1.6, HALF, shade, dark);
        let edge = 1.3;
        let parts: [(f32, f32, f32, f32, u32); 4] = if self.back {
            [
                (0.0, 15.0, 3.4, HALF, RUBBER),
                (15.0, LENGTH - 27.0, HALF, HALF, 0xe9e9ee),
                (LENGTH - 27.0, LENGTH - 9.0, HALF, 1.7, 0xc4c4cc),
                (LENGTH - 9.0, LENGTH, 1.7, 0.4, 0x2f2f34),
            ]
        } else {
            [
                (0.0, 9.0, 0.4, 1.7, 0x2f2f34),
                (9.0, 27.0, 1.7, HALF, 0xc4c4cc),
                (27.0, LENGTH - 15.0, HALF, HALF, 0xe9e9ee),
                (LENGTH - 15.0, LENGTH, HALF, 3.4, RUBBER),
            ]
        };
        // A dark rim first, so it stands out on light and dark alike.
        for (from, to, w0, w1, _) in parts {
            part(from, to, w0 + edge, w1 + edge, Vec2::ZERO, ink(0x3a3a40));
        }
        for (from, to, w0, w1, color) in parts {
            part(from, to, w0, w1, Vec2::ZERO, ink(color));
        }
        // The barrel's shaded side, and its button.
        let (b0, b1) = if self.back { (15.0, LENGTH - 27.0) } else { (27.0, LENGTH - 15.0) };
        part(b0, b1, 1.6, 1.6, side * (HALF - 1.6), ink(0xc9c9d2));
        let k = if self.back { LENGTH - 66.0 } else { 40.0 };
        let button = if self.side.is_some() { TOUCH.gamma_multiply(a) } else { ink(0x85858f) };
        part(k, k + 26.0, 1.9, 1.9, side * -1.2, button);
    }
}
