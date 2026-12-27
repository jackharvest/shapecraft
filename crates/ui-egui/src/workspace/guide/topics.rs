//! What the guide says about the pen and about fingers, and how each topic is played. A topic is short sentences in plain
//! words, and its play does exactly those steps: it ends early when one doesn't come out as the words say, which a test
//! looks for.

use egui::{Pos2, Vec2, pos2, vec2};
use shapecraft_doc::{Pick, SketchEntity};

use super::stage::{Played, SEEN, Stage};
use crate::icons::Icon;
use crate::tutorials::Cmd;
use crate::workspace::Tool;
use crate::workspace::toolbar::ToolKind;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Part {
    Pen,
    Fingers,
}

/// What stands on the stage when a topic starts.
pub(super) enum Scene {
    /// Bodies, seen from the usual corner.
    Model(&'static [Cmd]),
    /// An open sketch on the floor with these curves in it, seen from above.
    Sketch(&'static [Cmd]),
}

pub(super) struct Topic {
    pub id: &'static str,
    pub part: Part,
    pub icon: Icon,
    pub title: &'static str,
    pub steps: &'static [&'static str],
    pub notes: &'static [&'static str],
    pub scene: Scene,
    /// How high the stage is, for the tools this one needs to have room in the left column. (The picture shows its upper
    /// part; 0: as high as the picture.)
    pub high: f32,
    pub play: fn(&mut Stage) -> Played,
}

const BOX: Cmd = ("primitive", r#"{"kind": "box", "width": 40, "depth": 40, "length": 40, "height": 20}"#);
const SMALL: Cmd = ("primitive", r#"{"kind": "box", "width": 24, "length": 24, "height": 12, "at": [48, 0, 0]}"#);
const CURVE: Cmd = ("spline", r#"{"points": [[-44, -26], [-20, 12], [16, 4], [42, -30]]}"#);

pub(super) const TOPICS: &[Topic] = &[
    Topic {
        id: "pick",
        part: Part::Pen,
        icon: Icon::Select,
        title: "Tap to pick",
        steps: &[
            "One tap on a face or an edge picks it.",
            "Two quick taps pick the whole body.",
            "A tap on an empty place lets go of everything.",
        ],
        notes: &[],
        scene: Scene::Model(&[BOX]),
        high: 0.0,
        play: |s| {
            s.step(1)?;
            s.tap(s.model(-4.0, 2.0, 20.0)?)?;
            s.expect(matches!(s.picked(), [Pick::Face { .. }]), "a face is picked")?;
            s.wait(0.7)?;
            s.tap(EMPTY)?;
            s.tap(s.model(2.0, -20.0, 20.0)?)?;
            s.expect(matches!(s.picked(), [Pick::Edge { .. }]), "an edge is picked")?;
            s.wait(0.7)?;
            s.tap(EMPTY)?;
            s.step(2)?;
            s.tap_twice(s.model(4.0, -20.0, 9.0)?)?;
            s.expect(matches!(s.picked(), [Pick::Body { .. }]), "the body is picked")?;
            s.wait(0.9)?;
            s.step(3)?;
            s.tap(EMPTY)?;
            s.expect(s.picked().is_empty(), "nothing is picked")
        },
    },
    Topic {
        id: "box",
        part: Part::Pen,
        icon: Icon::DeselectAll,
        title: "Draw a box to pick many",
        steps: &[
            "Put the pen on an empty place and pull.",
            "To the right: the box picks only what is completely inside.",
            "To the left: it picks everything it touches.",
        ],
        notes: &[],
        scene: Scene::Model(&[BOX, SMALL]),
        high: 0.0,
        play: |s| {
            s.step(1)?;
            let (big, small) = (s.body(0)?, s.body(1)?);
            let from = big.left_top() - vec2(26.0, 14.0);
            s.aim(from)?;
            s.wait(0.3)?;
            s.step(2)?;
            s.stroke(&[from, big.right_bottom() + vec2(16.0, 16.0)], 1.3)?;
            s.expect(s.bodies() == 1, "the body inside is picked")?;
            s.wait(1.0)?;
            s.tap(EMPTY)?;
            s.step(3)?;
            s.stroke(&[small.right_bottom() + vec2(22.0, 16.0), big.center() - vec2(24.0, 0.0)], 1.3)?;
            s.expect(s.bodies() == 2, "both bodies are picked")
        },
    },
    Topic {
        id: "pull",
        part: Part::Pen,
        icon: Icon::OffsetFace,
        title: "Pull a face",
        steps: &["Tap the face. A blue arrow comes up.", "Put the pen on the arrow and pull.", "Tap Done at the bottom."],
        notes: &[],
        scene: Scene::Model(&[BOX]),
        high: 0.0,
        play: |s| {
            s.step(1)?;
            s.tap(s.model(-4.0, 2.0, 20.0)?)?;
            s.wait(0.6)?;
            s.step(2)?;
            s.pull(9.0, 1.4)?;
            s.wait(0.5)?;
            s.step(3)?;
            s.tap(s.text("Done")?)?;
            let top = s.ws.session.doc.bounds().map_or(0.0, |(_, max)| max.z);
            s.expect(top > 27.0, "the body is taller")
        },
    },
    Topic {
        id: "round",
        part: Part::Pen,
        icon: Icon::Fillet,
        title: "Round or cut an edge",
        steps: &[
            "Tap the edge. An arrow comes up.",
            "Pull the arrow one way: the edge gets round (Fillet).",
            "Pull it the other way: a flat cut (Chamfer).",
            "Tap Done at the bottom.",
        ],
        notes: &[],
        scene: Scene::Model(&[BOX]),
        high: 0.0,
        play: |s| {
            s.step(1)?;
            s.tap(s.model(2.0, -20.0, 20.0)?)?;
            s.wait(0.6)?;
            let (from, round) = s.arrow(7.0)?;
            let (_, cut) = s.arrow(-6.0)?;
            s.step(2)?;
            s.aim(from)?;
            s.wait(0.15)?;
            s.down()?;
            s.slide(&[from, round], 1.1)?;
            s.wait(0.7)?;
            s.step(3)?;
            s.slide(&[round, cut], 1.7)?;
            s.wait(0.7)?;
            s.up()?;
            s.step(4)?;
            s.tap(s.text("Done")?)?;
            s.expect(s.faces() == 7, "the edge is cut")
        },
    },
    Topic {
        id: "size",
        part: Part::Pen,
        icon: Icon::Variable,
        title: "Type an exact size",
        steps: &["Tap a face. The small label shows its size.", "Tap the label. A number pad opens.", "Tap the new size, then the blue ✓."],
        notes: &["The number pad comes up when the keyboard hasn't been used for about two minutes."],
        scene: Scene::Model(&[BOX]),
        high: 0.0,
        play: |s| {
            s.step(1)?;
            s.tap(s.model(-4.0, 2.0, 20.0)?)?;
            s.wait(0.6)?;
            s.step(2)?;
            s.tap(s.text("20 mm")?)?;
            s.wait(0.7)?;
            s.step(3)?;
            s.tap(s.text("2")?)?;
            s.tap(s.text("5")?)?;
            s.wait(0.3)?;
            s.tap(s.text("✓")?)?;
            let top = s.ws.session.doc.bounds().map_or(0.0, |(_, max)| max.z);
            s.expect((top - 25.0).abs() < 1e-6, "the body is 25 mm high")
        },
    },
    Topic {
        id: "wheel",
        part: Part::Pen,
        icon: Icon::More,
        title: "Hold still: the action wheel",
        steps: &[
            "Hold the tip still for half a second. A wheel opens.",
            "Slide to an action. It turns blue.",
            "Lift the pen. The action starts.",
        ],
        notes: &[
            "Changed your mind? Slide back to the middle and lift.",
            "The wheel fits what is under the pen: on a face it has Sketch, Extrude, Shell, Fillet, Offset Face and Delete, in a sketch the drawing tools.",
            "More, at the bottom, opens the full menu, like a right-click. Undo is always on the left.",
        ],
        scene: Scene::Model(&[BOX]),
        high: 0.0,
        play: |s| {
            s.step(1)?;
            s.rest_on(s.model(-4.0, 2.0, 20.0)?)?;
            s.wait(0.6)?;
            s.step(2)?;
            let (from, to) = (s.place(), s.wheel("Shell")?);
            s.slide(&[from, to], 0.7)?;
            s.wait(0.8)?;
            s.step(3)?;
            s.up()?;
            s.wait(0.6)?;
            s.expect(matches!(s.ws.tool, Tool::Shell(_)), "Shell runs")
        },
    },
    Topic {
        id: "wheel-tap",
        part: Part::Pen,
        icon: Icon::Ellipsis,
        title: "The wheel, the second way",
        steps: &["Hold the tip still, then lift. The wheel stays open.", "Tap the action you want.", "Or tap outside to close the wheel."],
        notes: &[],
        scene: Scene::Model(&[BOX]),
        high: 0.0,
        play: |s| {
            s.step(1)?;
            s.rest_on(s.model(-4.0, 2.0, 20.0)?)?;
            s.wait(0.4)?;
            s.up()?;
            s.wait(0.6)?;
            s.step(2)?;
            s.tap(s.wheel("Extrude")?)?;
            s.expect(matches!(s.ws.tool, Tool::Extrude(_)), "Extrude runs")?;
            s.wait(0.8)?;
            s.tap(s.text("Cancel")?)?;
            s.rest_on(s.model(-4.0, 2.0, 20.0)?)?;
            s.wait(0.2)?;
            s.up()?;
            s.wait(0.2)?;
            s.step(3)?;
            s.tap(EMPTY)?;
            s.expect(s.ws.wheel.is_none(), "the wheel is closed")
        },
    },
    Topic {
        id: "draw",
        part: Part::Pen,
        icon: Icon::Sketch,
        title: "Draw",
        steps: &[
            "Tap Sketch on the left.",
            "Draw on the ground or on a face: the first stroke starts the sketch there.",
            "Straight stroke: a line. Bent stroke: an arc. Closed round stroke: a circle.",
        ],
        notes: &[
            "Lift the pen after a stroke, and the shape stays.",
            "Normal to Sketch turns the view so that you look straight at the sketch.",
        ],
        scene: Scene::Model(&[]),
        high: 612.0,
        play: |s| {
            s.step(1)?;
            s.press("Sketch")?;
            s.wait(0.4)?;
            s.step(2)?;
            s.stroke(&[s.model(-30.0, -10.0, 0.0)?, s.model(14.0, -16.0, 0.0)?], 0.9)?;
            s.drawn("line")?;
            s.wait(0.4)?;
            s.tap(s.text("Normal to Sketch")?)?;
            s.wait(0.6)?;
            s.step(3)?;
            s.stroke(&s.sketch_way(&[(14.0, -16.0), (26.0, 0.0), (12.0, 16.0)], true)?, 0.9)?;
            s.drawn("line arc")?;
            s.wait(0.3)?;
            s.stroke(&s.ring(-16.0, 8.0, 9.0)?, 1.3)?;
            s.drawn("line arc circle")
        },
    },
    Topic {
        id: "strokes",
        part: Part::Pen,
        icon: Icon::Rectangle,
        title: "Every shape is one stroke",
        steps: &["Tap a drawing tool.", "Put the pen down, pull, lift: the shape is finished.", "The tool stays on for the next shape."],
        notes: &[
            "Line, Rectangle, Circle, Polygon: pull from the start to the end.",
            "Arc: it bends the way you pull.",
            "Slot: pull along its middle, then turn sharply to the side.",
            "Rectangle with 3 points: draw two sides with a corner between them.",
            "Circle with 3 points: one bent stroke, or three taps.",
            "Ellipse: pull from the middle.",
            "Other kinds, like 3 Points: tap the tool's button a second time and choose. Slot and Polygon are under More (the three dots).",
            "A second tap on Line or Arc puts the tool away.",
            "Changed your mind while pulling? Go back to where you started and lift: nothing is drawn. After a stroke, Undo takes it back.",
        ],
        scene: Scene::Sketch(&[]),
        high: 800.0,
        play: |s| {
            s.step(1)?;
            s.press("Arc")?;
            s.step(2)?;
            s.stroke(&s.sketch_way(&[(-46.0, -2.0), (-38.0, 16.0), (-22.0, 16.0), (-13.0, -2.0)], true)?, 1.0)?;
            s.drawn("arc")?;
            s.step(1)?;
            s.press("Rectangle")?;
            s.step(2)?;
            s.stroke(&s.sketch_way(&[(4.0, 20.0), (42.0, 0.0)], false)?, 0.9)?;
            s.drawn("arc line line line line")?;
            s.step(1)?;
            s.press("Circle")?;
            s.step(2)?;
            s.stroke(&s.sketch_way(&[(-28.0, -19.0), (-18.0, -24.0)], false)?, 0.8)?;
            s.drawn("arc line line line line circle")?;
            s.step(3)?;
            s.stroke(&s.sketch_way(&[(22.0, -18.0), (34.0, -22.0)], false)?, 0.8)?;
            s.drawn("arc line line line line circle circle")
        },
    },
    Topic {
        id: "curve",
        part: Part::Pen,
        icon: Icon::Spline,
        title: "Draw a smooth curve",
        steps: &[
            "Tap Spline on the left.",
            "Pull the pen from the first point to the second. Lift.",
            "Put the pen on the end of the curve and pull to the next point.",
            "To close the curve, pull to its other end.",
        ],
        notes: &[
            "A purple ring shows when the pen is over an end, so you see where to start.",
            "A stroke that starts away from the ends begins a new curve.",
        ],
        scene: Scene::Sketch(&[]),
        high: 800.0,
        play: |s| {
            s.step(1)?;
            s.press("Spline")?;
            s.step(2)?;
            s.stroke(&s.sketch_way(&[(-42.0, -16.0), (-36.0, 5.0), (-18.0, 19.0)], true)?, 1.0)?;
            s.drawn("spline2")?;
            s.wait(0.4)?;
            s.step(3)?;
            s.stroke(&s.sketch_way(&[(-18.0, 19.0), (4.0, 23.0), (22.0, 15.0)], true)?, 0.9)?;
            s.stroke(&s.sketch_way(&[(22.0, 15.0), (38.0, 3.0), (42.0, -14.0)], true)?, 0.9)?;
            s.drawn("spline4")?;
            s.wait(0.4)?;
            s.step(4)?;
            s.stroke(&s.sketch_way(&[(42.0, -14.0), (4.0, -25.0), (-42.0, -16.0)], true)?, 1.2)?;
            s.expect(s.closed(), "the curve is closed")
        },
    },
    Topic {
        id: "handle",
        part: Part::Pen,
        icon: Icon::SplineControl,
        title: "The green handle",
        steps: &[
            "Tap a point in the middle of the curve. Two dots come up beside it.",
            "Pull a dot. The curve follows, and the handle turns green.",
            "Tap an empty place to let go of the point.",
            "The small corner button under a point makes a sharp corner there.",
        ],
        notes: &[
            "Purple handle: the curve finds its own way there. Green handle: you set it, and it stays.",
            "The first piece of a new curve already has a green handle at its start: tap the curve to see it. It goes away when you draw the next piece.",
        ],
        scene: Scene::Sketch(&[CURVE]),
        high: 612.0,
        play: |s| {
            s.step(1)?;
            s.tap(s.sketch(-20.0, 12.0)?)?;
            s.expect(matches!(s.picked(), [Pick::SketchPoint { .. }]), "the point is picked")?;
            s.wait(0.9)?;
            s.step(2)?;
            let dot = s.dot(0)?;
            s.stroke(&[dot, dot + vec2(48.0, -52.0), dot + vec2(74.0, -58.0)], 1.5)?;
            s.expect(s.greens() == 1, "the handle is green")?;
            s.wait(1.0)?;
            s.step(3)?;
            s.tap(s.sketch(6.0, -34.0)?)?;
            s.expect(s.picked().is_empty(), "nothing is picked")?;
            s.wait(0.4)?;
            s.step(4)?;
            s.tap(s.sketch(16.0, 4.0)?)?;
            s.wait(0.5)?;
            s.tap(s.corner()?)?;
            s.drawn("spline3 spline2")
        },
    },
    Topic {
        id: "points",
        part: Part::Pen,
        icon: Icon::Plus,
        title: "Add or remove a point",
        steps: &[
            "Tap the curve to pick it.",
            "Hold the pen still on the curve. A new point comes there.",
            "To remove a point, tap it, then tap Delete on the left.",
        ],
        notes: &["Hold away from the pink dots: on a dot the pen waits to pull it.", "This works with a drawing tool on, too."],
        scene: Scene::Sketch(&[CURVE]),
        high: 612.0,
        play: |s| {
            s.step(1)?;
            let on = s.on_curve(1, 0.5)?;
            s.tap(on)?;
            s.expect(matches!(s.picked(), [Pick::SketchEntity { .. }]), "the curve is picked")?;
            s.wait(0.6)?;
            s.step(2)?;
            s.rest_on(on)?;
            s.wait(0.4)?;
            s.up()?;
            s.drawn("spline5")?;
            s.wait(0.8)?;
            s.step(3)?;
            s.tap(on)?;
            s.wait(0.3)?;
            s.press("Delete")?;
            s.drawn("spline4")
        },
    },
    Topic {
        id: "back",
        part: Part::Pen,
        icon: Icon::Pencil,
        title: "The pen's back and side button",
        steps: &[
            "The back of the pen rubs out sketch curves.",
            "The side button, pressed once: Undo.",
            "Pressed twice quickly: Search Commands.",
        ],
        notes: &["Choose what they do in Preferences, under Tablet."],
        scene: Scene::Sketch(&[
            ("line", r#"{"a": [-40, -20], "b": [36, -20]}"#),
            ("line", r#"{"a": [-40, 4], "b": [36, 16]}"#),
            ("circle", r#"{"center": [0, 20], "radius": 12}"#),
        ]),
        high: 612.0,
        play: |s| {
            s.step(1)?;
            s.rub_out(&s.sketch_way(&[(20.0, -34.0), (24.0, -8.0)], false)?, 0.9)?;
            s.drawn("line circle")?;
            s.wait(0.6)?;
            s.step(2)?;
            s.aim(at(0.42, 0.40))?;
            s.press_side()?;
            s.undo()?;
            s.drawn("line line circle")?;
            s.wait(0.9)?;
            s.step(3)?;
            s.press_side()?;
            s.press_side()?;
            let at = s.place();
            s.change(|ws| ws.pen_button_twice("Search Commands", at));
            s.wait(0.6)?;
            s.expect(s.ws.search.is_some(), "Search Commands is open")
        },
    },
    Topic {
        id: "turn",
        part: Part::Fingers,
        icon: Icon::RotateAxis,
        title: "One finger turns the view",
        steps: &["Drag one finger over the view."],
        notes: &[],
        scene: Scene::Model(&[BOX]),
        high: 0.0,
        play: |s| {
            s.step(1)?;
            let was = s.ws.camera.back();
            s.swipe(&[at(0.30, 0.74)], vec2(300.0, -10.0), 1.4)?;
            s.expect(s.ws.camera.back().distance(was) > 0.3, "the view turned")?;
            s.swipe(&[at(0.74, 0.70)], vec2(-190.0, 60.0), 1.3)
        },
    },
    Topic {
        id: "move",
        part: Part::Fingers,
        icon: Icon::Translate,
        title: "Two fingers move and zoom",
        steps: &["Drag two fingers together to move the view.", "Spread them to come closer.", "Pinch them to go away."],
        notes: &[],
        scene: Scene::Model(&[BOX]),
        high: 0.0,
        play: |s| {
            s.step(1)?;
            let (was, far) = (s.ws.camera.target, s.ws.camera.distance);
            s.swipe(&[at(0.42, 0.66), at(0.56, 0.60)], vec2(110.0, -70.0), 1.1)?;
            s.expect(s.ws.camera.target.distance(was) > 1.0, "the view moved")?;
            s.swipe(&[at(0.54, 0.50), at(0.68, 0.44)], vec2(-110.0, 70.0), 1.1)?;
            s.step(2)?;
            s.pinch(at(0.58, 0.54), 45.0, 130.0)?;
            s.expect(s.ws.camera.distance < far * 0.8, "it came closer")?;
            s.wait(0.3)?;
            s.step(3)?;
            s.pinch(at(0.58, 0.54), 140.0, 48.0)
        },
    },
    Topic {
        id: "quarter",
        part: Part::Fingers,
        icon: Icon::Retry,
        title: "Turn two fingers: a quarter turn",
        steps: &["Look at the model from the top.", "Turn two fingers like a knob. The view turns by a quarter and ends straight."],
        notes: &[],
        scene: Scene::Model(&[BOX, SMALL]),
        high: 0.0,
        play: |s| {
            s.step(1)?;
            s.look_down()?;
            s.wait(0.4)?;
            s.step(2)?;
            let was = s.ws.camera.basis().0;
            s.twist(at(0.58, 0.52), 105.0, 80.0)?;
            s.wait(0.9)?;
            s.expect(s.ws.camera.basis().0.dot(was).abs() < 1e-3, "a quarter turn")
        },
    },
    Topic {
        id: "face",
        part: Part::Fingers,
        icon: Icon::PlaneFlat,
        title: "Two quick taps look straight at a face",
        steps: &["Tap a face twice with one finger. The view turns to it, and the face fills the view."],
        notes: &[],
        scene: Scene::Model(&[BOX]),
        high: 0.0,
        play: |s| {
            s.step(1)?;
            let on = s.model(4.0, -20.0, 9.0)?;
            s.finger_taps(on)?;
            s.wait(1.2)?;
            s.expect(s.ws.camera.back().y < -0.99, "it looks straight at the face")
        },
    },
    Topic {
        id: "undo",
        part: Part::Fingers,
        icon: Icon::Undo,
        title: "Three fingers: Undo and Redo",
        steps: &["Swipe left with three fingers: Undo.", "Swipe right: Redo."],
        notes: &[
            "On Windows, three fingers on the screen switch between apps. To have them here, turn off Three- and four-finger touch gestures in Windows Settings, Bluetooth & devices, Touch.",
            "Undo and Redo are also buttons at the bottom of the left column.",
        ],
        scene: Scene::Model(&[BOX, SMALL]),
        high: 0.0,
        play: |s| {
            let three = [at(0.66, 0.44), at(0.70, 0.56), at(0.66, 0.68)];
            s.step(1)?;
            s.swipe(&three, vec2(-190.0, 0.0), 0.5)?;
            s.expect(s.ws.session.doc.bodies.len() == 1, "the last body is gone")?;
            s.wait(0.9)?;
            s.step(2)?;
            s.swipe(&three.map(|p| p - vec2(190.0, 0.0)), vec2(190.0, 0.0), 0.5)?;
            s.expect(s.ws.session.doc.bodies.len() == 2, "it is back")
        },
    },
    Topic {
        id: "both",
        part: Part::Fingers,
        icon: Icon::Transform,
        title: "Both hands together",
        steps: &["Draw with the pen.", "Turn and move the view with your fingers. The tool stays on.", "Draw on."],
        notes: &["While the pen draws, your palm on the screen does nothing."],
        scene: Scene::Sketch(&[]),
        high: 612.0,
        play: |s| {
            s.step(1)?;
            s.press("Line")?;
            s.stroke(&s.sketch_way(&[(-34.0, -18.0), (20.0, -12.0)], false)?, 0.9)?;
            s.drawn("line")?;
            s.step(2)?;
            s.swipe(&[at(0.78, 0.34)], vec2(-170.0, 60.0), 1.1)?;
            s.swipe(&[at(0.44, 0.40), at(0.58, 0.36)], vec2(50.0, 60.0), 0.9)?;
            s.step(3)?;
            s.stroke(&s.sketch_way(&[(20.0, -12.0), (8.0, 22.0)], false)?, 0.9)?;
            s.drawn("line line")
        },
    },
];

/// A place with nothing under it, right of the tools.
const EMPTY: Pos2 = pos2(196.0, 470.0);

/// A place in the picture, as parts of its width and height.
fn at(x: f32, y: f32) -> Pos2 {
    SEEN.min + Vec2::new(SEEN.width() * x, SEEN.height() * y)
}

/// What only some topics do or look at.
impl Stage<'_> {
    fn picked(&self) -> &[Pick] {
        &self.ws.session.selection
    }

    /// How many bodies are picked.
    fn bodies(&self) -> usize {
        self.picked().iter().filter(|p| matches!(p, Pick::Body { .. })).count()
    }

    /// How many faces the first body has.
    fn faces(&self) -> usize {
        self.ws.session.doc.bodies.first().and_then(|b| b.mesh.triangle_faces.iter().max()).map_or(0, |m| *m as usize + 1)
    }

    fn curves(&self) -> &[SketchEntity] {
        self.ws.session.active_sketch().map(|s| &s.entities[..]).unwrap_or_default()
    }

    /// The sketch's shapes in a row, a curve with the number of its points: "line spline3".
    fn made(&self) -> String {
        let name = |e: &SketchEntity| match e {
            SketchEntity::Line { .. } => "line".to_string(),
            SketchEntity::Rectangle { .. } => "rectangle".to_string(),
            SketchEntity::Circle { .. } => "circle".to_string(),
            SketchEntity::Arc { .. } => "arc".to_string(),
            SketchEntity::Spline { points, .. } => format!("spline{}", points.len()),
            _ => "other".to_string(),
        };
        self.curves().iter().map(name).collect::<Vec<_>>().join(" ")
    }

    /// Ends the play if the sketch has other shapes than these (see [`Self::made`]).
    fn drawn(&self, want: &str) -> Played {
        let made = self.made();
        self.expect(made == want, &format!("{want}: drawn is {made}"))
    }

    fn closed(&self) -> bool {
        matches!(self.curves(), [SketchEntity::Spline { points, closed, .. }] if shapecraft_doc::is_loop(points, *closed))
    }

    /// How many handles of the first curve are set.
    fn greens(&self) -> usize {
        match self.curves().first() {
            Some(SketchEntity::Spline { handles, .. }) => handles.iter().flatten().count(),
            _ => 0,
        }
    }

    /// Where the pen is.
    fn place(&self) -> Pos2 {
        self.hand().place().unwrap_or_default()
    }

    /// The running tool's arrow pulled by `mm`.
    fn pull(&mut self, mm: f64, secs: f64) -> Played {
        let (from, to) = self.arrow(mm)?;
        self.stroke(&[from, to], secs)
    }

    /// The pen comes down there and stays until something opens (or a point is made).
    fn rest_on(&mut self, at: Pos2) -> Played {
        self.aim(at)?;
        self.wait(0.15)?;
        self.down()?;
        self.wait(0.75)
    }

    /// The view turns to look down on the floor.
    fn look_down(&mut self) -> Played {
        self.change(|ws| ws.standard_view(shapecraft_render::StandardView::Top));
        self.wait(0.8)
    }

    /// A round stroke that ends where it starts.
    fn ring(&self, x: f64, y: f64, r: f64) -> Played<Vec<Pos2>> {
        let round: Vec<(f64, f64)> =
            (0..=40).map(|k| (f64::from(k) * std::f64::consts::TAU / 40.0).sin_cos()).map(|(s, c)| (x + r * s, y + r * c)).collect();
        self.sketch_way(&round, false)
    }

    /// A place on the first curve, `t` (0 to 1) of the way from its point `k` to the next.
    fn on_curve(&self, k: usize, t: f64) -> Played<Pos2> {
        let Some(SketchEntity::Spline { points, handles, closed }) = self.curves().first() else { return self.sketch(0.0, 0.0) };
        let all = shapecraft_doc::spline_points(points, handles, *closed, 20);
        let p = all.get(((k as f64 + t) * 20.0).round() as usize).copied().unwrap_or_default();
        self.sketch(p.x, p.y)
    }

    /// The pen's other end along these places: what it touches is rubbed out.
    fn rub_out(&mut self, way: &[Pos2], secs: f64) -> Played {
        let Some(first) = way.first() else { return Ok(()) };
        self.hand_mut().back = true;
        self.aim(*first)?;
        self.wait(0.2)?;
        let tool = std::mem::replace(&mut self.ws.tool, Tool::Idle);
        self.change(|ws| ws.start_tool(ToolKind::Trim));
        self.stroke(way, secs)?;
        self.change(|ws| ws.tool = tool);
        self.wait(0.2)?;
        self.away()?;
        self.wait(0.3)?;
        self.hand_mut().back = false;
        Ok(())
    }

    fn press_side(&mut self) -> Played {
        self.hand_mut().press_side();
        self.wait(0.18)
    }

    fn undo(&mut self) -> Played {
        self.change(|ws| ws.act(crate::workspace::toolbar::Action::Command("undo"), "undo"));
        self.wait(0.1)
    }

    /// Two fingers around `mid`, from one distance to another.
    fn pinch(&mut self, mid: Pos2, from: f32, to: f32) -> Played {
        self.fingers(1.2, |u| {
            let d = vec2(0.86, -0.5) * (from + (to - from) * u);
            vec![mid - d, mid + d]
        })
    }

    /// Two fingers around `mid` that turn by `degrees`.
    fn twist(&mut self, mid: Pos2, r: f32, degrees: f32) -> Played {
        self.fingers(1.2, |u| {
            let a = (20.0 + degrees * u).to_radians();
            let d = vec2(a.cos(), a.sin()) * r;
            vec![mid - d, mid + d]
        })
    }
}
