//! The Parameter Card of 26.200 (observed s16-005..011, s29-011..027): a frosted card over the foot of the Items
//! sidebar with the feature's settings. The running Extrude or Fillet opens it from its ≡; clicking a History step
//! opens the same card for that step ("Extrude 01"), and a change there rebuilds the model. Its ⋯ menu says when it
//! opens by itself (Show on Tool Start / Show on History Edit); dragging its title moves it, and the spot is kept.

use egui::{Align2, Color32, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use serde_json::{Map, Value, json};
use shapecraft_doc::{Pick, format_length};
use shapecraft_engine::history::{self, BREAKPOINT, FieldKind};

use super::Workspace;
use super::step_picks::{self, Slot};
use super::tools::{
    BodyMirrorTool, DRAFT_MAX, ExtrudeTool, FilletTool, LinearDir, MirrorField, MirrorPlane, OffsetFaceTool, OffsetField, OffsetKind,
    Target, ThreadTool, Tool, TurnField,
};
use crate::i18n::tr;
use crate::icons::{self, Icon};
use crate::theme::{self, Tokens, radius};
use shapecraft_engine::thread::Standard;

/// Which pop-up is open and which number is being typed.
#[derive(Default)]
pub struct CardUi {
    popup: Option<&'static str>,
    pub(super) editing: Option<(&'static str, String, bool)>,
    /// A number being scrubbed: its key, the value when the drag began, and how far it has gone (points).
    scrub: Option<(&'static str, f64, f32)>,
    /// The ⋯ menu is open.
    more: bool,
    /// Where the menu of the ⋯ beside a profile row's Done is open.
    clear_at: Option<egui::Pos2>,
    /// How far a long pop-up list (a thread's sizes) is scrolled, in rows.
    list_scroll: f32,
    /// How far the settings of a card taller than the window are scrolled, in points.
    scroll: f32,
    /// The card's title is being dragged: where the card's corner was and how far the pointer has gone.
    drag: Option<(egui::Pos2, egui::Vec2)>,
    /// The tool the card last saw, so Show on Tool Start opens it once per tool.
    seen_tool: Option<&'static str>,
    /// The opened step (and model) the canvas tool was last set up for, so letting it go doesn't bring it back.
    pub(super) step_tool_for: Option<(usize, u64)>,
    /// The opened Offset Face step whose face can be measured in several ways, and the types its card offers.
    offset_types: Option<(usize, Choices)>,
    /// An opened circular pattern step: its parameters when its canvas tool was last built from them, and what the
    /// tool asked for then (only what the tool changes since goes into the step).
    circular_base: Option<(usize, Value, Value)>,
    /// The same for an opened linear pattern step.
    linear_base: Option<(usize, Value, Value)>,
    /// The same for an opened Rotate Around Axis step, with the model's revision then: what its picks belong to changes
    /// with the steps before it and with what is hidden.
    rotate_base: Option<(usize, u64, Value, Value)>,
    /// An opened Offset Face step's parameters when its canvas tool was last built from them.
    offset_base: Option<Value>,
    /// The model from before the opened Rotate Around Axis or Offset Face step, which its picks belong to.
    pub(super) tool_before: Option<shapecraft_engine::Session>,
    /// The model right after the opened Offset Face step, without the later ones: what shows while its faces are edited.
    /// With the content revision it was made from.
    pub(super) tool_after: Option<(u64, shapecraft_doc::Document)>,
    /// The model from before the opened Offset Plane step, which what its plane is measured from is picked in.
    pub(super) plane_before: Option<shapecraft_engine::Session>,
    /// What the opened tool last asked that step to change to. Asked for and still not so, the step can't be that.
    pub(super) rotate_asked: Option<Value>,
    /// A face or edge just clicked for that step goes into it at this time ([`super::Workspace::now`]), unless a second
    /// click takes the whole body first.
    pub(super) rotate_wait: Option<f64>,
    /// The open step's card is put away by its tool's button on the toolbar, or by Show on History Edit being off. Set
    /// anew for each step opened.
    pub(super) hidden: bool,
    /// It was said that the open step's earlier model can't be made. Set anew for each step opened.
    pub(super) no_model_said: bool,
    /// An edit of the open step that waits for the model before it, with the step and the content revision it is for.
    /// Dropped for each step opened.
    pub(super) held_edit: Option<(usize, u64, HeldEdit)>,
    /// The rollback made to edit a field of a Mirror step. Kept here, so it is taken back whatever becomes of the tool.
    mirror_at: Option<step_picks::RolledBack>,
    /// What a Mirror step's card goes on with once the History is rebuilt.
    mirror_next: Option<MirrorNext>,
}

/// An edit that needs the model before the open step.
#[derive(Clone, Copy)]
pub(super) enum HeldEdit {
    /// A chamfer's Type goes to Two-Distance.
    TwoDistance,
    /// The × on a circular pattern's chip: its row and place there.
    LetGo { row: usize, k: usize },
}

/// A field of a Mirror step to edit.
#[derive(Clone)]
struct MirrorOpen {
    field: MirrorField,
    /// The picks to put back in it; None: the step's own.
    tool: Option<BodyMirrorTool>,
    /// What to let go of right away: a pick, or the plane (None).
    off: Option<Option<Pick>>,
}

/// What is left to do for a Mirror step once the History is rebuilt, which can go on in the background.
enum MirrorNext {
    /// Rolled back: the field opens.
    Open(step_picks::RollingBack, MirrorOpen),
    /// The rollback is being taken back, the field closed: canceled or failed, it opens again if its card is still open.
    Restore(step_picks::RolledBack, Option<MirrorOpen>),
    /// The rollback is taken back: these changes go into the step. Refused, `refused` opens; else `then` does.
    Write { at: step_picks::RolledBack, changes: Map<String, Value>, refused: MirrorOpen, then: Option<MirrorField> },
    /// The step was asked to change.
    Written(MirrorWritten),
}

/// A change asked of a Mirror step.
struct MirrorWritten {
    step: usize,
    changes: Map<String, Value>,
    /// The session's revision before.
    revision: u64,
    /// The steps that failed before.
    failing: Vec<bool>,
    /// What opens when it's refused.
    refused: Option<MirrorOpen>,
    /// The field that opens when it isn't.
    then: Option<MirrorField>,
}

impl CardUi {
    /// Puts the open step's card away, or brings it back, with none of its menus open.
    pub(in crate::workspace) fn toggle_hidden(&mut self) {
        self.hidden = !self.hidden;
        self.popup = None;
        self.more = false;
    }

    /// Opens a number of the card for typing, as a click on it does (the control channel's `ui.card_edit`); the
    /// field comes up focused and empty on the next frame. Only the card's own number keys are taken.
    pub(crate) fn edit(&mut self, key: &str) -> bool {
        const KEYS: &[&str] = &["distance", "radius", "angle", "thickness", "draft", "offset", "length", "count", "spacing", "size"];
        let Some(k) = KEYS.iter().chain(DIR_KEYS.iter().flat_map(|d| &d[1..])).find(|k| **k == key) else { return false };
        self.editing = Some((k, String::new(), true));
        true
    }
}

/// Measured on s16-005 (full-size points).
const CARD_W: f32 = 320.0;
const ROW: f32 = 42.0;
/// How many chips of a [`Row::Chips`] sit side by side, and how far below one another their lines are.
const CHIPS_A_LINE: usize = 3;
const CHIP_LINE: f32 = 20.0;
/// A heading between two panels of settings.
const SECTION: f32 = 40.0;
// Frosted: the model shows through a little (s29-014).
fn card_bg() -> Color32 {
    theme::c(0x2a2727).gamma_multiply(0.94)
}
fn inner_bg() -> Color32 {
    theme::c(0x2d2a2a).gamma_multiply(0.94)
}
fn rule() -> Color32 {
    theme::c(0x413f3f)
}
fn pill_grey() -> Color32 {
    theme::c(0x555559)
}
fn seg_bg() -> Color32 {
    theme::c(0x3a3838)
}
fn seg_on() -> Color32 {
    theme::c(0x6a6868)
}
fn link_blue() -> Color32 {
    theme::c(0x5b7cf9)
}

/// What the card shows: the running tool's settings, or a History step's.
enum Source {
    Tool(Box<ExtrudeTool>),
    Fillet(Box<FilletTool>),
    /// Thread (Faces to Thread, Extent, Length, Flip Start Side, Standard, Size, Pitch, Direction; then
    /// ours: Print Fit and its Clearance).
    Thread(Box<ThreadTool>),
    /// Split Body (s29-027): what's split, what it's split with, Keep Originals.
    Split {
        items: usize,
        with: usize,
        keep: bool,
    },
    /// Loft, Sweep or Fill, running.
    Feature(&'static str),
    /// Shell, running: the faces to open, Thickness, Corner Type.
    Shell(Box<super::tools::ShellTool>),
    /// A running tool whose ≡ held a short options list before it became a card (Union, Subtract, Intersect,
    /// Move/Rotate, Mirror, Translate, Pattern - Circular): its picks and switches ([`options_card`]).
    Options,
    /// Tools ▸ Primitives, placed: its sizes and Result.
    Primitive(Box<super::tools::PrimitiveTool>),
    Step(usize),
}

const PRIMITIVE_RESULTS: &[(&str, &str, bool)] =
    &[("New Body", "new", true), ("Union", "union", true), ("Subtract", "subtract", true), ("Intersect", "intersect", true)];

/// The Primitives card (the article's parameter list; Base Center isn't picked again here).
fn primitive_rows(t: &super::tools::PrimitiveTool) -> Vec<Row> {
    let n = |label, key, v: f64| Row::Number(label, key, FieldKind::Length, v, None);
    let mut rows = match t.kind {
        0 => vec![n("Length", "length", t.length), n("Width", "width", t.width), n("Height", "height", t.height)],
        1 => vec![n("Diameter", "diameter", t.diameter)],
        2 => vec![n("Base Diameter", "diameter", t.diameter), n("Top Diameter", "top", t.top), n("Height", "height", t.height)],
        _ => vec![n("Diameter", "diameter", t.diameter), n("Height", "height", t.height)],
    };
    let shown = PRIMITIVE_RESULTS.iter().find(|r| r.1 == t.result).map_or("New Body", |r| r.0);
    rows.push(Row::Choice("Result", "result", shown, PRIMITIVE_RESULTS));
    rows
}

const LOFT_ENDS: &[(&str, &str, bool)] = &[("None", "none", true), ("G1", "g1", true), ("G2", "g2", true)];

/// The settings of Loft, Sweep and Fill, running or as a step: `counts` is how many of each pick, `get` a setting.
fn feature_rows(kind: &str, counts: &[usize], get: &dyn Fn(&str) -> Option<Value>) -> (Vec<Row>, String) {
    let text = |key: &str, choices: &'static [(&'static str, &'static str, bool)]| {
        let set = get(key).and_then(|v| v.as_str().map(str::to_string));
        choices.iter().find(|c| Some(c.1) == set.as_deref()).unwrap_or(&choices[0]).0
    };
    let number = |key: &str, default: f64| get(key).and_then(|v| v.as_f64()).unwrap_or(default);
    let on = |key: &str| get(key).and_then(|v| v.as_bool()).unwrap_or(false);
    let expr = |key: &str| get(key).and_then(|v| v.as_str().map(str::to_string));
    let count = |i: usize| counts.get(i).copied().unwrap_or(0);
    let mut rows = match kind {
        "loft" => vec![
            Row::Picks("Profiles", "face", count(0)),
            Row::Switch("Periodic Loft", "periodic", on("periodic")),
            Row::Picks("Guides", "edge", count(1)),
            Row::Choice("Start Continuity", "start_continuity", text("start_continuity", LOFT_ENDS), LOFT_ENDS),
            Row::Number("Start Magnitude", "start_magnitude", FieldKind::Factor, number("start_magnitude", 1.0), expr("start_magnitude")),
            Row::Choice("End Continuity", "end_continuity", text("end_continuity", LOFT_ENDS), LOFT_ENDS),
            Row::Number("End Magnitude", "end_magnitude", FieldKind::Factor, number("end_magnitude", 1.0), expr("end_magnitude")),
            Row::Switch("Ruled", "ruled", on("ruled")),
        ],
        "sweep" => vec![
            Row::Picks("Profile", "face", count(0)),
            Row::Picks("Path", "edge", count(1)),
            Row::Choice("Profile Position", "position", text("position", POSITIONS), POSITIONS),
            Row::Choice("Orientation", "orientation", text("orientation", ORIENTATIONS), ORIENTATIONS),
            Row::Number("Twist", "twist", FieldKind::Angle, number("twist", 0.0), expr("twist")),
            Row::Number("Scale", "scale", FieldKind::Factor, number("scale", 1.0), expr("scale")),
            Row::Choice("Corner Type", "corners", text("corners", CORNERS), CORNERS),
        ],
        _ => vec![Row::Picks("Boundary Profiles", "face", count(0)), Row::Picks("Guide Curves", "edge", count(1))],
    };
    let result = get("result").and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let lit = RESULTS.iter().position(|r| *r == result).unwrap_or(0);
    rows.push(Row::Segments("Result", "", &[Icon::Body, Icon::Union, Icon::Subtract, Icon::Intersect], lit, "result", RESULTS));
    (rows, ["New Body", "Union", "Subtract", "Intersect"][lit].to_string())
}

/// A pick row with nothing in it says what to pick.
/// The card of a running tool that shows a card instead of an options list (Union
/// "To Unite" + Keep Originals; Subtract "Subtract From", "To Subtract", Keep Modified Bodies, Keep Subtracted Bodies;
/// Intersect Body Set #1/#2 and Keep each; Move/Rotate Auto-Orientation). Mirroring curves and Translate carry the
/// switch their options list had; Pattern - Linear and Pattern - Circular list every setting ([`linear_rows`],
/// [`circular_rows`]), Rotate Around Axis and Mirror too ([`rotate_rows`], [`mirror_rows`]). `None` for other tools.
fn options_card(ws: &Workspace) -> Option<(&'static str, Vec<Row>)> {
    Some(match &ws.tool {
        Tool::Boolean(t) => match t.op {
            "subtract" => (
                "Subtract",
                vec![
                    Row::Picks("Subtract From", "body", t.targets.len()),
                    Row::Picks("To Subtract", "body", t.tools.len()),
                    Row::Switch("Keep Modified Bodies", "keep1", t.keep & 1 != 0),
                    Row::Switch("Keep Subtracted Bodies", "keep2", t.keep & 2 != 0),
                ],
            ),
            "intersect" => (
                "Intersect",
                vec![
                    Row::Picks("Body Set #1", "body", t.targets.len().min(1)),
                    Row::Picks("Body Set #2", "body", t.targets.len().saturating_sub(1)),
                    Row::Switch("Keep Body Set #1", "keep1", t.keep & 1 != 0),
                    Row::Switch("Keep Body Set #2", "keep2", t.keep & 2 != 0),
                ],
            ),
            _ => ("Union", vec![Row::Picks("To Unite", "body", t.targets.len()), Row::Switch("Keep Originals", "keep_all", t.keep == 3)]),
        },
        Tool::Move(t) if !t.items.is_empty() => ("Move/Rotate", vec![Row::Switch("Auto-Orientation", "option", ws.auto_orient())]),
        Tool::Mirror(t) if !t.split && ws.session.active_sketch.is_none() => {
            ("Mirror", vec![Row::Switch("Keep Originals", "option", t.keep)])
        }
        Tool::BodyMirror(t) => ("Mirror", mirror_rows(t.selection(), t.plane_noun(), t.keep, "option")),
        Tool::Translate { copy, .. } => ("Translate", vec![Row::Switch("Copy", "option", *copy)]),
        Tool::Pattern(t) if !t.on_curves() => (
            "Pattern - Linear",
            // Found when the pattern is made.
            linear_rows(t.items.len(), t.faces.as_ref().map_or(0, |f| f.1.len()), &t.dirs, t.result, 0),
        ),
        Tool::CircularPattern(t) if !t.items.is_empty() || t.faces.is_some() => (
            "Pattern - Circular",
            circular_rows(
                t.items.len(),
                t.faces.as_ref().map_or(0, |f| f.1.len()),
                t.about.is_some(),
                t.spacing,
                t.angle,
                t.uniform,
                i64::from(t.count),
                t.result,
                // Found when the pattern is made.
                0,
            ),
        ),
        Tool::RotateAxis(t) if !t.curves && t.step.is_none() => {
            ("Rotate Around Axis", rotate_rows(t.selection(), t.about.as_ref().map(super::tools::axis_noun), t.angle, None, t.copy))
        }
        // (A fillet's face changes that fillet, which has its own card.)
        Tool::OffsetFace(t) if t.fillet.is_none() && t.step.is_none() => {
            let faces = t.faces.len() + t.more.iter().map(|(_, f)| f.len()).sum::<usize>();
            let kind = t.kind();
            ("Offset Face", offset_rows(faces, kind, offset_types(t), t.shown(kind), None))
        }
        _ => return None,
    })
}

/// The settings of Rotate Around Axis: what turns, what the axis is, the angle and Copy.
fn rotate_rows(picks: Vec<Pick>, axis: Option<&'static str>, angle: f64, expr: Option<String>, copy: bool) -> Vec<Row> {
    vec![
        Row::Chips("To Rotate", step_picks::turned_order(picks)),
        Row::Picks("Axis", axis.unwrap_or("axis"), usize::from(axis.is_some())),
        Row::Number("Angle", "angle", FieldKind::Angle, angle, expr),
        Row::Switch("Copy", "copy", copy),
    ]
}

/// The settings of Mirror: what is mirrored, what the plane is and Keep Original, whose switch has this key.
fn mirror_rows(picks: Vec<Pick>, plane: Option<&'static str>, keep: bool, key: &'static str) -> Vec<Row> {
    vec![
        Row::Chips("To Mirror", step_picks::turned_order(picks)),
        Row::Picks("Mirror Plane", plane.unwrap_or("plane"), usize::from(plane.is_some())),
        Row::Switch("Keep Original", key, keep),
    ]
}

const ANGLE_TYPES: &[(&str, &str, bool)] = &[("Total", "total", true), ("Spacing", "spacing", true)];
const ORIENTATION_KINDS: &[(&str, &str, bool)] = &[("Uniform", "uniform", true), ("Rotated", "rotated", true)];

const DISTANCE_TYPES: &[(&str, &str, bool)] = &[("Spacing", "spacing", true), ("Total", "total", true)];

/// The keys of a linear pattern's three directions on its card: Distance Type, Distance and Quantity of each.
const DIR_KEYS: [[&str; 3]; 3] = [
    ["distance_type.0", "distance.0", "count.0"],
    ["distance_type.1", "distance.1", "count.1"],
    ["distance_type.2", "distance.2", "count.2"],
];

/// The settings of a linear pattern of bodies or faces, as plain values (the running tool's card and a pattern step's
/// card both list them): what is patterned and its Result (bodies only) first, then the distance and how many of
/// each direction under its own heading.
fn linear_rows(bodies: usize, faces: usize, dirs: &[LinearDir; 3], result: &str, targets: usize) -> Vec<Row> {
    let mut rows = vec![Row::Picks("Bodies", "body", bodies), Row::Picks("Faces", "face", faces)];
    if faces == 0 {
        rows.extend(result_rows(result, targets));
    }
    for ((d, [kind, distance, count]), heading) in dirs.iter().zip(DIR_KEYS).zip(["Direction #1", "Direction #2", "Direction #3"]) {
        rows.extend([
            Row::Section(heading),
            Row::Choice("Distance Type", kind, DISTANCE_TYPES[usize::from(d.total)].0, DISTANCE_TYPES),
            Row::Number("Distance", distance, FieldKind::Length, d.distance, None),
            Row::Number("Quantity", count, FieldKind::Count, f64::from(d.count), None),
        ]);
    }
    rows
}

/// A card `full` points tall in a window with `room` for it: how tall it is drawn, and how far its settings scroll.
fn card_fit(full: f32, room: f32) -> (f32, f32) {
    let height = full.min(room);
    (height, full - height)
}

/// A direction's key on the card (`"distance.1"`) as its setting and which direction; any other key as it is.
fn dir_key(key: &str) -> (&str, Option<usize>) {
    match key.rsplit_once('.').and_then(|(field, k)| Some((field, k.parse().ok().filter(|k| *k < 3)?))) {
        Some((field, k)) => (field, Some(k)),
        None => (key, None),
    }
}

/// A pattern's Result row, in its own order, and the bodies it works on under it (none for New Body).
fn result_rows(result: &str, targets: usize) -> Vec<Row> {
    let lit = CIRCULAR_RESULTS.iter().position(|r| *r == result).unwrap_or(0);
    let name = ["New Body", "Union", "Intersect", "Subtract"][lit];
    let mut rows =
        vec![Row::Segments("Result", name, &[Icon::Body, Icon::Union, Icon::Intersect, Icon::Subtract], lit, "result", CIRCULAR_RESULTS)];
    if let Some(label) = target_label(result) {
        rows.push(Row::Picks(label, "body", targets));
    }
    rows
}

/// The settings of a circular pattern of bodies or faces, as plain values (the running tool's card and a
/// pattern step's card both list them). The Result row is for bodies only.
#[allow(clippy::too_many_arguments)]
fn circular_rows(
    bodies: usize,
    faces: usize,
    has_axis: bool,
    spacing: bool,
    angle: f64,
    uniform: bool,
    count: i64,
    result: &str,
    targets: usize,
) -> Vec<Row> {
    let mut rows = vec![
        Row::Picks("Bodies", "body", bodies),
        Row::Picks("Faces", "face", faces),
        Row::Picks("Center", "point", usize::from(has_axis)),
        Row::Choice("Angle Type", "spacing", ANGLE_TYPES[usize::from(spacing)].0, ANGLE_TYPES),
        Row::Number("Angle", "angle", FieldKind::Angle, angle, None),
        Row::Choice("Orientation", "orientation", ORIENTATION_KINDS[usize::from(!uniform)].0, ORIENTATION_KINDS),
        Row::Number("Quantity", "count", FieldKind::Count, count as f64, None),
    ];
    if faces == 0 {
        rows.extend(result_rows(result, targets));
    }
    rows
}

/// Whether the running tool's ≡ opens an options card ([`options_card`]).
pub(super) fn has_options_card(ws: &Workspace) -> bool {
    options_card(ws).is_some()
}

fn nothing_picked(label: &str) -> &'static str {
    match label {
        "Guides" => "Select edges or curves...",
        "Guide Curves" => "Select sketch edges...",
        "Path" => "Select edges or curves...",
        "To Object" | "Mirror Plane" | "Plane" => "Select a face or a plane...",
        "To Mirror" => "Select bodies or faces...",
        "Opposite Face" => "Select a face...",
        "Union With" | "Intersect With" | "Subtract From" => "Select bodies...",
        _ => "Select...",
    }
}

/// The running Loft, Sweep or Fill: its picks, row by row.
fn tool_picks(tool: &Tool) -> [Vec<shapecraft_doc::Pick>; 2] {
    match tool {
        Tool::Loft(t) => [t.profiles.clone(), t.guides.clone()],
        Tool::Sweep(t) => [vec![t.profile], t.path.clone()],
        Tool::Fill(t) => [t.profiles.clone(), t.guides.clone()],
        _ => [Vec::new(), Vec::new()],
    }
}

/// One setting of the card.
enum Row {
    /// What the feature was made from: label, what one of them is called, how many.
    Picks(&'static str, &'static str, usize),
    /// Picks of more than one kind under one label, a chip each, in order.
    Chips(&'static str, Vec<Pick>),
    /// Label, key, on.
    Switch(&'static str, &'static str, bool),
    /// Label, sub-label, icons, the lit one, the parameter values they stand for.
    Segments(&'static str, &'static str, &'static [Icon], usize, &'static str, &'static [&'static str]),
    /// Label, key, current value, (shown name, value, enabled).
    Choice(&'static str, &'static str, &'static str, &'static [(&'static str, &'static str, bool)]),
    Number(&'static str, &'static str, FieldKind, f64, Option<String>),
    /// A choice whose options are worked out (a thread standard's sizes): label, key, shown value, (shown, value).
    List(&'static str, &'static str, String, Vec<(String, String)>),
    /// A heading over the settings that follow it, which sit in a panel of their own.
    Section(&'static str),
}

impl Row {
    fn height(&self) -> f32 {
        match self {
            Row::Picks(..) => 62.0,
            Row::Chips(_, picks) => 62.0 + CHIP_LINE * picks.len().div_ceil(CHIPS_A_LINE).saturating_sub(1) as f32,
            Row::Section(_) => SECTION,
            _ => ROW,
        }
    }
}

const HANDS: &[(&str, &str, bool)] = &[("Right Hand", "right", true), ("Left Hand", "left", true)];
const EXTENT_KINDS: &[&str] = &["full", "custom"];

/// A thread's settings, whichever way they're held.
struct Thread {
    faces: usize,
    custom: bool,
    length: f64,
    flip: bool,
    standard: Standard,
    size: String,
    pitch: f64,
    left: bool,
    clearance: f64,
    machining: bool,
    class: Option<String>,
    internal: bool,
}

const MANUFACTURING: &[(&str, &str, bool)] = &[("3D Printing", "printing", true), ("Machining", "machining", true)];

fn thread_rows(t: &Thread) -> Vec<Row> {
    let mut rows = vec![
        Row::Picks("Faces to Thread", "face", t.faces),
        Row::Segments(
            "Extent",
            if t.custom { "Custom Length" } else { "Full Length" },
            &[Icon::ThreadFull, Icon::ThreadCustom],
            usize::from(t.custom),
            "extent",
            EXTENT_KINDS,
        ),
    ];
    if t.custom {
        rows.push(Row::Number("Length", "length", FieldKind::Length, t.length, None));
        rows.push(Row::Switch("Flip Start Side", "flip", t.flip));
    }
    // Manufacturing decides the profiles on offer and the fit (Extra Clearance or a Class).
    rows.push(Row::Choice("Manufacturing", "manufacturing", if t.machining { "Machining" } else { "3D Printing" }, MANUFACTURING));
    let profiles: &[Standard] = if t.machining { &Standard::MACHINING } else { &Standard::ALL };
    rows.push(Row::List(
        "Profile",
        "standard",
        t.standard.label().to_string(),
        profiles.iter().map(|s| (s.label().to_string(), s.key().to_string())).collect(),
    ));
    let sizes = t.standard.sizes();
    let pitches = sizes.iter().find(|s| s.name == t.size).map(|s| s.pitches.clone()).unwrap_or_else(|| vec![t.pitch]);
    rows.push(Row::List("Size", "size", t.size.clone(), sizes.into_iter().map(|s| (s.name.clone(), s.name)).collect()));
    rows.push(Row::List(
        if t.standard.per_inch() { "Threads per Inch" } else { "Pitch" },
        "pitch",
        t.standard.pitch_label(t.pitch),
        pitches.iter().map(|&p| (t.standard.pitch_label(p), format!("{p}"))).collect(),
    ));
    rows.push(Row::Choice("Direction", "hand", if t.left { "Left Hand" } else { "Right Hand" }, HANDS));
    if t.machining {
        let classes = t.standard.classes(t.internal);
        let shown = t.class.clone().unwrap_or_else(|| classes[0].to_string());
        rows.push(Row::List("Class", "class", shown, classes.iter().map(|c| (c.to_string(), c.to_string())).collect()));
    } else {
        rows.push(Row::Number("Extra Clearance", "clearance", FieldKind::Length, t.clearance, None));
    }
    rows
}

fn tool_thread(t: &ThreadTool) -> Thread {
    Thread {
        faces: t.faces.len(),
        custom: t.custom,
        length: t.length,
        flip: t.flip,
        standard: t.standard,
        size: t.size.clone(),
        pitch: t.pitch,
        left: t.left,
        clearance: t.clearance,
        machining: t.machining,
        class: t.class.clone(),
        internal: t.face.internal,
    }
}

fn step_thread(ws: &Workspace, i: usize) -> Option<Thread> {
    let all = ws.session.all_steps();
    let e = all.get(i)?.entries.first()?;
    let p = &e.params;
    let standard = p.get("standard").and_then(Value::as_str).and_then(Standard::from_key).unwrap_or(Standard::Iso);
    let size = p.get("size").and_then(Value::as_str).map(str::to_string).unwrap_or_default();
    let pitch = p.get("pitch").and_then(Value::as_f64).or_else(|| standard.size(&size).map(|s| s.default_pitch())).unwrap_or(1.0);
    Some(Thread {
        faces: p.get("faces").and_then(Value::as_array).map_or(1, Vec::len),
        custom: p.get("extent").and_then(Value::as_str) == Some("custom"),
        length: p.get("length").and_then(Value::as_f64).unwrap_or(0.0),
        flip: p.get("flip").and_then(Value::as_bool).unwrap_or(false),
        standard,
        size,
        pitch,
        left: p.get("hand").and_then(Value::as_str) == Some("left"),
        clearance: p.get("clearance").and_then(Value::as_f64).unwrap_or(0.0),
        machining: p.get("manufacturing").and_then(Value::as_str) == Some("machining"),
        class: p.get("class").and_then(Value::as_str).map(str::to_string),
        // Not kept in the step: the step's classes are offered for a bolt unless a nut's class was picked.
        internal: p.get("class").and_then(Value::as_str).is_some_and(|c| c.ends_with(|ch: char| ch.is_ascii_uppercase())),
    })
}

const EXTENTS: &[(&str, &str, bool)] =
    &[("Distance", "distance", true), ("To Object", "to_object", true), ("Through All", "through_all", true)];
const STARTS: &[(&str, &str, bool)] = &[("From Profile", "profile", true), ("Offset", "offset", true), ("From Plane", "plane", true)];
const SIDES: &[&str] = &["one", "symmetric"];
/// With ShapeCraft Extras: Two-Sided too.
const SIDES3: &[&str] = &["one", "symmetric", "two"];
const RESULTS: &[&str] = &["new", "union", "subtract", "intersect"];
/// A pattern's Result row, in its own order.
const CIRCULAR_RESULTS: &[&str] = &["new", "union", "intersect", "subtract"];

/// The row under a pattern's Result that lists the bodies the copies go into (none for New Body).
fn target_label(result: &str) -> Option<&'static str> {
    match result {
        "union" => Some("Union With"),
        "intersect" => Some("Intersect With"),
        "subtract" => Some("Subtract From"),
        _ => None,
    }
}

/// A row of bodies a step works on, picked again with Edit... ([`cut_begin`]).
fn is_target_row(label: &str) -> bool {
    matches!(label, "Union With" | "Intersect With" | "Subtract From")
}
const POSITIONS: &[(&str, &str, bool)] = &[
    ("Auto", "auto", true),
    ("Path Intersection", "intersection", true),
    ("Closest Point", "point", true),
    ("Closest Endpoint", "endpoint", true),
];
const ORIENTATIONS: &[(&str, &str, bool)] = &[("Normal to Path", "normal", true), ("Parallel to Profile", "parallel", true)];
const CORNERS: &[(&str, &str, bool)] = &[("Mitre", "mitre", true), ("Round", "round", true)];
const SHELL_CORNERS: &[(&str, &str, bool)] = &[("Sharp", "sharp", true), ("Round", "round", true)];

/// Shell's card: the faces to open, Thickness, Corner Type.
fn shell_rows(faces: usize, thickness: f64, expr: Option<String>, round: bool) -> Vec<Row> {
    vec![
        Row::Picks("Open Faces", "face", faces),
        Row::Number("Thickness", "thickness", FieldKind::Length, thickness, expr),
        Row::Choice("Corner Type", "corners", if round { "Round" } else { "Sharp" }, SHELL_CORNERS),
    ]
}
const OFFSET_TYPES: &[(&str, &str, bool)] = &[("Offset", "offset", true), ("Total", "total", true)];
const ROUND_TYPES: &[(&str, &str, bool)] = &[("Offset", "offset", true), ("Radius", "radius", true), ("Diameter", "diameter", true)];

/// A menu row's choices: the label, its value and whether it can be picked.
type Choices = &'static [(&'static str, &'static str, bool)];

/// The Distance Types the tool's face offers; none when it only offsets.
fn offset_types(t: &OffsetFaceTool) -> Choices {
    match (t.kinds, t.radius.is_some()) {
        (false, _) => &[],
        (true, false) => OFFSET_TYPES,
        (true, true) => ROUND_TYPES,
    }
}

/// Offset Face's card: the faces moved, Distance Type (one of `types`, when there's a choice), the distance it measures
/// and under Total the opposite face.
fn offset_rows(faces: usize, kind: OffsetKind, types: Choices, value: f64, expr: Option<String>) -> Vec<Row> {
    let mut rows = vec![Row::Picks("Face", "face", faces)];
    if !types.is_empty() {
        rows.push(Row::Choice("Distance Type", "distance_type", kind.label(), types));
    }
    let label = match kind {
        OffsetKind::Offset => "Offset Distance",
        OffsetKind::Total => "Total Distance",
        OffsetKind::Radius | OffsetKind::Diameter => kind.label(),
    };
    rows.push(Row::Number(label, "distance", FieldKind::Length, value, expr));
    if kind == OffsetKind::Total {
        rows.push(Row::Picks("Opposite Face", "face", 1));
    }
    rows
}

/// The rows of an Offset Face step.
fn step_offset_rows(ws: &Workspace, i: usize, step: &shapecraft_doc::HistoryStep) -> Option<Vec<Row>> {
    let kind = super::offset_face::step_kind(step)?;
    let field = history::feature("offset_face")?.fields.first()?;
    let (value, expr) = match &ws.tool {
        // Its arrow held on the canvas: the card shows the pull.
        Tool::OffsetFace(t) if t.step.is_some_and(|(s, _)| s == i) && t.dragging.is_some() => (t.measured(t.distance), None),
        _ => (history::value(step, field, &ws.session.doc.variables), history::expression(step, field).map(str::to_string)),
    };
    // While its picks are edited the step is a place further down.
    let place = ws.pick_edit.as_ref().filter(|e| e.step == i).map_or(i, |e| e.orig);
    // A failed or suppressed step has no tool to change its type with.
    let works = !step.suppressed && step.error.is_none();
    let types = match ws.card.offset_types {
        _ if !works => &[],
        Some((i, types)) if i == place => types,
        _ if kind == OffsetKind::Total => OFFSET_TYPES,
        _ => &[],
    };
    let faces = match &ws.tool {
        // On every body, and as they are being picked.
        Tool::OffsetFace(t) if t.step.is_some_and(|(s, _)| s == i) => t.picks().len(),
        _ => step_picks::picks(step, &step_picks::slots("offset_face")[0]).len(),
    };
    Some(offset_rows(faces, kind, types, value, expr))
}

/// Whether `step` is an Offset Plane one left with nothing to measure from.
fn plane_unpicked(step: &shapecraft_doc::HistoryStep) -> bool {
    let from = step.entries.first().and_then(|e| e.params.get("from"));
    step.kind == "offset_plane" && from.and_then(Value::as_object).is_some_and(Map::is_empty)
}

/// An Offset Plane step, as its card lists it: what the plane is measured from, how far (the pull while its arrow is
/// held) and how big it is drawn. Without a size of its own the step's plane says how big that is.
fn step_plane_rows(ws: &Workspace, i: usize, step: &shapecraft_doc::HistoryStep) -> Option<Vec<Row>> {
    let params = &step.entries.first()?.params;
    let vars = &ws.session.doc.variables;
    let offset = history::feature("offset_plane")?.fields.first()?;
    let tool = if let Tool::OffsetPlane(t) = &ws.tool { Some(t).filter(|t| t.step.is_some_and(|(s, _)| s == i)) } else { None };
    let (value, expr) = match tool.filter(|t| t.dragging.is_some()) {
        Some(t) => (t.distance, None),
        None => (history::value(step, offset, vars), history::expression(step, offset).map(str::to_string)),
    };
    let mut rows = vec![
        Row::Picks("Plane", "face", usize::from(!plane_unpicked(step))),
        Row::Number(offset.label, offset.key, offset.kind, value, expr),
    ];
    let made = tool.and_then(|t| t.made.as_ref()).map(|p| p.size);
    if made.is_some() || params.get("size").is_some() {
        let size = history::Field { key: "size", label: "Size", kind: FieldKind::Length, default: made.unwrap_or_default() };
        let expr = history::expression(step, &size).map(str::to_string);
        rows.push(Row::Number(size.label, size.key, size.kind, history::value(step, &size, vars), expr));
    }
    Some(rows)
}

const SIZE_TYPES: &[&str] = &["radius", "chordal"];
const CORNER_TYPES: &[&str] = &["rolling_ball", "setback"];
const CONTINUITIES: &[(&str, &str, bool)] = &[("G1 - Tangent", "g1", true), ("G2 - Curvature", "g2", true)];
// Only Auto is built; the others are listed as the reference lists them (s29-012).
const OVERFLOWS: &[(&str, &str, bool)] =
    &[("Auto", "auto", true), ("Cliff", "cliff", false), ("Smooth", "smooth", false), ("Notch", "notch", false)];

/// The fillet settings, whichever way they're held.
struct Fillet {
    edges: usize,
    chordal: bool,
    radius: f64,
    expr: Option<String>,
    g2: bool,
    setback: bool,
    curvature: f64,
    tangent: bool,
}

/// The Fillet card (s29-011): Edge, Type, Radius, Continuity, Corner, Overflow, Curvature, Include Tangent Edges,
/// Y-Shaped Blend.
fn fillet_rows(f: &Fillet) -> Vec<Row> {
    vec![
        Row::Picks("Edge", "edge", f.edges),
        Row::Segments(
            "Type",
            if f.chordal { "Chordal" } else { "Radius" },
            &[Icon::FilletRadius, Icon::FilletChord],
            usize::from(f.chordal),
            "mode",
            SIZE_TYPES,
        ),
        Row::Number("Radius", "radius", FieldKind::Length, f.radius, f.expr.clone()),
        Row::Choice("Continuity", "continuity", if f.g2 { "G2 - Curvature" } else { "G1 - Tangent" }, CONTINUITIES),
        Row::Segments(
            "Corner",
            if f.setback { "Setback" } else { "Rolling Ball" },
            &[Icon::CornerRolling, Icon::CornerSetback],
            usize::from(f.setback),
            "corner",
            CORNER_TYPES,
        ),
        Row::Choice("Overflow", "overflow", "Auto", OVERFLOWS),
        Row::Number("Curvature", "curvature", FieldKind::Factor, f.curvature, None),
        Row::Switch("Include Tangent Edges", "tangent_edges", f.tangent),
        // No Y-shaped blends.
        Row::Switch("Y-Shaped Blend", "y_blend", false),
    ]
}

const CHAMFER_TYPES: &[(&str, &str, bool)] = &[("Equal Distance", "equal", true), ("Two-Distance", "two", true)];

/// The Chamfer card (the manual's list): Edge, Type, Distance (or Distance #1 and #2), Include Tangent Edges.
/// `key`: the first distance's parameter (the running tool calls it "radius", a step "distance").
fn chamfer_rows(edges: usize, d1: f64, d2: Option<f64>, key: &'static str, tangent: bool) -> Vec<Row> {
    let mut rows = vec![
        Row::Picks("Edge", "edge", edges),
        Row::Choice("Type", "type", if d2.is_some() { "Two-Distance" } else { "Equal Distance" }, CHAMFER_TYPES),
    ];
    match d2 {
        Some(d2) => {
            rows.push(Row::Number("Distance #1", key, FieldKind::Length, d1, None));
            rows.push(Row::Number("Distance #2", "distance2", FieldKind::Length, d2, None));
        }
        None => rows.push(Row::Number("Distance", key, FieldKind::Length, d1, None)),
    }
    rows.push(Row::Switch("Include Tangent Edges", "tangent_edges", tangent));
    rows
}

fn tool_fillet(t: &FilletTool) -> Fillet {
    Fillet {
        edges: t.edges.len().max(1),
        chordal: t.chordal,
        radius: t.radius,
        expr: None,
        g2: t.g2,
        setback: t.setback,
        curvature: t.curvature,
        tangent: t.tangent,
    }
}

fn step_fillet(ws: &Workspace, i: usize) -> Option<Fillet> {
    let all = ws.session.all_steps();
    let step = all.get(i)?;
    let e = step.entries.first()?;
    let get = |k: &str| e.params.get(k).and_then(Value::as_str);
    let fields = history::feature("fillet")?.fields;
    Some(Fillet {
        edges: e.params.get("edges").and_then(Value::as_array).map_or(0, Vec::len),
        chordal: matches!(get("mode").or(get("size_type")), Some("chordal" | "chord_width")),
        radius: history::value(step, &fields[0], &ws.session.doc.variables),
        expr: history::expression(step, &fields[0]).map(str::to_string),
        g2: get("continuity") == Some("g2"),
        setback: get("corner") == Some("setback") || e.params.get("setback").and_then(Value::as_bool) == Some(true),
        curvature: e.params.get("curvature").and_then(Value::as_f64).unwrap_or(0.0),
        tangent: e.params.get("tangent_edges").and_then(Value::as_bool) != Some(false),
    })
}

/// A linear pattern step's settings, read from its three directions or from the older single direction.
struct LinearStep {
    dirs: [LinearDir; 3],
    /// Each direction's distance and quantity as typed, where the step keeps an expression.
    exprs: [[Option<String>; 2]; 3],
    result: &'static str,
    /// Where the step keeps the gizmo.
    pivot: Option<glam::DVec3>,
    /// The single direction of an older step that lies along no world axis; it is Direction #1.
    off_axis: Option<glam::DVec3>,
}

impl LinearStep {
    /// The three directions as the command takes them, an expression as it was typed.
    fn directions(&self) -> [Value; 3] {
        std::array::from_fn(|k| {
            let (d, [distance, count]) = (self.dirs[k], &self.exprs[k]);
            let mut e = json!({
                "distance": distance.as_ref().map_or(json!(d.distance), |x| json!(x)),
                "count": count.as_ref().map_or(json!(d.count), |x| json!(x)),
            });
            if d.total {
                e["distance_type"] = json!("total");
            }
            e
        })
    }

    /// The change that puts `directions` into the step, whose parameters are `stored`, and takes the older
    /// single-direction settings out, so the step holds one form.
    fn directions_edit(&self, stored: &Value, directions: [Value; 3]) -> serde_json::Map<String, Value> {
        let mut params = serde_json::Map::new();
        params.insert("directions".into(), Value::Array(directions.into()));
        for old in ["direction", "spacing", "count", "distance_type", "merge"] {
            params.insert(old.into(), Value::Null);
        }
        // `"merge": true` was Union: it is said outright now.
        if stored.get("merge").and_then(Value::as_bool) == Some(true) && stored.get("result").is_none_or(Value::is_null) {
            params.insert("result".into(), json!(self.result));
        }
        params
    }
}

/// A linear pattern step of bodies or faces; `None` for one of sketch curves.
fn step_linear(ws: &Workspace, i: usize) -> Option<LinearStep> {
    let all = ws.session.all_steps();
    let h = all.get(i).filter(|h| h.kind == "pattern")?;
    if step_picks::slots(&h.kind).iter().all(|s| step_picks::picks(h, s).is_empty()) {
        return None;
    }
    let p = &h.entries.first()?.params;
    let vars = &ws.session.doc.variables;
    // A typed expression counts as what it works out to.
    let num = |v: Option<&Value>| match v {
        Some(Value::String(x)) => shapecraft_doc::expr::eval(x, vars).ok(),
        v => v.and_then(Value::as_f64),
    };
    let text = |v: Option<&Value>| v.and_then(Value::as_str).map(str::to_string);
    let point = |k: &str| -> Option<glam::DVec3> {
        let l: Vec<f64> = p.get(k)?.as_array()?.iter().filter_map(Value::as_f64).collect();
        let [x, y, z] = l.as_slice() else { return None };
        Some(glam::DVec3::new(*x, *y, *z)).filter(|v| v.is_finite())
    };
    // `"merge": true` is the older spelling of Union.
    let merge = p.get("merge").and_then(Value::as_bool) == Some(true);
    let result = p.get("result").and_then(Value::as_str).unwrap_or(if merge { "union" } else { "new" });
    let mut step = LinearStep {
        dirs: [LinearDir::OFF; 3],
        exprs: Default::default(),
        result: RESULTS.iter().find(|r| **r == result).copied().unwrap_or("new"),
        pivot: point("pivot"),
        off_axis: None,
    };
    if let Some(list) = p.get("directions").filter(|v| !v.is_null()) {
        for ((d, x), e) in step.dirs.iter_mut().zip(&mut step.exprs).zip(list.as_array()?) {
            *d = LinearDir {
                distance: num(e.get("distance")).filter(|v| v.is_finite()).unwrap_or(0.0),
                count: num(e.get("count")).and_then(|n| super::tools::pattern_dir_count(n.round()).ok()).unwrap_or(1),
                total: e.get("distance_type").and_then(Value::as_str) == Some("total"),
            };
            *x = [text(e.get("distance")), text(e.get("count"))];
        }
        return Some(step);
    }
    // The older form keeps the gap between neighbours along one direction; Total only changes how it shows.
    let direction = point("direction")?.try_normalize()?;
    let count = num(p.get("count")).and_then(|n| super::tools::pattern_count(n.round()).ok()).unwrap_or(2);
    let gap = num(p.get("spacing")).filter(|v| v.is_finite())?;
    let total = p.get("distance_type").and_then(Value::as_str) == Some("total");
    let world = super::tools::GizmoFrame::WORLD.axes;
    let (k, sign) = match world.iter().position(|a| a.cross(direction).length() < 1e-9) {
        Some(k) => (k, direction.dot(world[k]).signum()),
        None => {
            step.off_axis = Some(direction);
            (0, 1.0)
        }
    };
    let distance = sign * if total { gap * f64::from(count - 1) } else { gap };
    step.dirs[k] = LinearDir { distance, count, total };
    let quantity = text(p.get("count"));
    // A typed gap goes along as the distance it makes: times the gaps for Total, turned round for the far side.
    let typed = text(p.get("spacing")).map(|gap| match (sign < 0.0, total) {
        (false, false) => gap,
        (far, _) => {
            let gaps = match (&quantity, total) {
                (_, false) => String::new(),
                (Some(n), true) => format!(" * (({n}) - 1)"),
                (None, true) => format!(" * {}", count - 1),
            };
            format!("{}({gap}){gaps}", if far { "-" } else { "" })
        }
    });
    let same = |x: &String| shapecraft_doc::expr::eval(x, vars).is_ok_and(|v| (v - distance).abs() <= 1e-9 * distance.abs().max(1.0));
    step.exprs[k] = [typed.filter(same), quantity];
    Some(step)
}

/// A circular pattern step's settings: the angle as the whole spread, as the step keeps it.
struct CircularStep {
    count: u32,
    total: f64,
    spacing: bool,
    uniform: bool,
    result: &'static str,
    has_axis: bool,
}

fn step_circular(ws: &Workspace, i: usize) -> Option<CircularStep> {
    let all = ws.session.all_steps();
    let p = &all.get(i)?.entries.first()?.params;
    let vars = &ws.session.doc.variables;
    // A typed expression counts as what it works out to.
    let num = |k: &str| match p.get(k) {
        Some(Value::String(x)) => shapecraft_doc::expr::eval(x, vars).ok(),
        v => v.and_then(Value::as_f64),
    };
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    // `"merge": true` is the older spelling of Union.
    let merge = p.get("merge").and_then(Value::as_bool) == Some(true);
    let result = p.get("result").and_then(Value::as_str).unwrap_or(if merge { "union" } else { "new" });
    Some(CircularStep {
        count: num("count").and_then(|n| super::tools::pattern_count(n.round()).ok()).unwrap_or(2),
        total: num("angle").unwrap_or(360.0),
        spacing: p.get("spacing").and_then(Value::as_bool) == Some(true),
        uniform: p.get("orientation").and_then(Value::as_str) == Some("uniform"),
        result: RESULTS.iter().find(|r| **r == result).copied().unwrap_or("new"),
        has_axis: given("about") || given("axis"),
    })
}

/// The Result row lit, and whether that is auto's pick. `side`: which side of the profile's plane the body auto
/// works on is (-1 behind it), `None` when auto makes a new body.
fn result_index(result: &str, side: Option<f64>, distance: f64) -> (usize, bool) {
    match result {
        "new" => (0, false),
        "union" => (1, false),
        "subtract" => (2, false),
        "intersect" => (3, false),
        _ => match side {
            None => (0, true),
            // Not pulled yet: New Body (a circle on a face at 0 mm).
            Some(_) if distance.abs() < 1e-9 => (0, true),
            Some(side) => (if distance * side > 0.0 { 2 } else { 1 }, true),
        },
    }
}

/// The extrude settings, whichever way they're held.
struct Extrude {
    profile: usize,
    symmetric: bool,
    /// Two-Sided: the other side's length.
    two: Option<f64>,
    /// ShapeCraft Extras is on (Sides offers Two-Sided).
    extras: bool,
    through_all: bool,
    to_object: bool,
    from_plane: bool,
    offset: Option<f64>,
    distance: f64,
    draft: f64,
    result: String,
    /// Which side of the profile's plane auto's body is on, `None` for a new body (see [`result_index`]).
    side: Option<f64>,
    /// A depth being typed, which the Result row already counts (as the Result badge does).
    typed: Option<f64>,
    exprs: [Option<String>; 2],
    /// A step's To Object and Start Plane picks (how many), which its card can pick again.
    to_picks: Option<usize>,
    start_picks: Option<usize>,
    /// What one To Object / Start Plane pick is called on its chip ("1 face").
    to_noun: &'static str,
    start_noun: &'static str,
}

/// What a To Object or Start Plane target is called on its chip.
fn target_noun(v: Option<&Value>) -> &'static str {
    match v {
        Some(v) if v.get("plane").is_some() => "plane",
        Some(v) if v.get("face").is_some() => "face",
        Some(v) if v.get("body").is_some() => "body",
        _ => "item",
    }
}

fn extrude_rows(e: &Extrude) -> (Vec<Row>, String) {
    let (lit, auto) = result_index(&e.result, e.side, e.typed.unwrap_or(e.distance));
    let result_sub = format!("{}{}", ["New Body", "Union", "Subtract", "Intersect"][lit], if auto { " - Auto" } else { "" });
    let mut rows = vec![
        Row::Picks("Profile", "face", e.profile),
        if e.extras || e.two.is_some() {
            Row::Segments(
                "Sides",
                if e.two.is_some() {
                    "Two-Sided"
                } else if e.symmetric {
                    "Symmetric"
                } else {
                    "One-Sided"
                },
                &[Icon::Extrude, Icon::ExtrudeSymmetric, Icon::ExtrudeTwoSided],
                if e.two.is_some() { 2 } else { usize::from(e.symmetric) },
                "sides",
                SIDES3,
            )
        } else {
            Row::Segments(
                "Sides",
                if e.symmetric { "Symmetric" } else { "One-Sided" },
                &[Icon::Extrude, Icon::ExtrudeSymmetric],
                usize::from(e.symmetric),
                "sides",
                SIDES,
            )
        },
        Row::Choice(
            "Extent",
            "extent",
            if e.through_all {
                "Through All"
            } else if e.to_object {
                "To Object"
            } else {
                "Distance"
            },
            EXTENTS,
        ),
    ];
    if !e.through_all && !e.to_object {
        rows.push(Row::Number("Distance", "distance", FieldKind::Length, e.distance, e.exprs[0].clone()));
    }
    if let Some(d2) = e.two {
        rows.push(Row::Number("Distance 2", "distance2", FieldKind::Length, d2, None));
    }
    if e.to_object
        && let Some(n) = e.to_picks
    {
        rows.push(Row::Picks("To Object", e.to_noun, n));
    }
    rows.push(Row::Number("Draft Angle", "draft", FieldKind::Angle, e.draft, e.exprs[1].clone()));
    rows.push(Row::Choice(
        "Start",
        "start",
        if e.from_plane {
            "From Plane"
        } else if e.offset.is_some() {
            "Offset"
        } else {
            "From Profile"
        },
        STARTS,
    ));
    if e.from_plane
        && let Some(n) = e.start_picks
    {
        rows.push(Row::Picks("Start Plane", e.start_noun, n));
    }
    if let Some(o) = e.offset {
        rows.push(Row::Number("Start Offset", "start_offset", FieldKind::Length, o, None));
    }
    rows.push(Row::Segments("Result", "", &[Icon::Body, Icon::Union, Icon::Subtract, Icon::Intersect], lit, "result", RESULTS));
    // A cut names what it cuts (26.202, s39-cut-card: "Subtract From  1 body  Edit...").
    if lit == 2 {
        rows.push(Row::Picks("Subtract From", "body", 1));
    }
    (rows, result_sub)
}

fn tool_extrude(ws: &Workspace, t: &ExtrudeTool) -> Extrude {
    // Live, the cut is already in the part: read the side off the step, as the Result badge does.
    let side = ws.extrude_auto_side(t);
    Extrude {
        profile: 1 + t.more.len(),
        symmetric: t.symmetric,
        two: t.two,
        extras: ws.settings.extras,
        through_all: t.through_all,
        to_object: t.to.is_some() || t.picking == Some("to"),
        from_plane: t.start_plane.is_some() || t.picking == Some("start"),
        offset: t.start_offset,
        distance: t.distance,
        draft: t.draft,
        result: t.result.to_string(),
        side,
        typed: ws.numeric_len(),
        exprs: [None, None],
        // To Object names what it reaches, and Edit... picks another (#115).
        to_picks: (t.to.is_some() || t.picking == Some("to")).then_some(usize::from(t.to.is_some())),
        start_picks: None,
        to_noun: target_noun(t.to.as_ref()),
        start_noun: target_noun(t.start_plane.as_ref()),
    }
}

fn step_extrude(ws: &Workspace, i: usize) -> Option<Extrude> {
    let all = ws.session.all_steps();
    let step = all.get(i)?;
    let e = step.entries.first()?;
    let get = |k: &str| e.params.get(k);
    let fields = history::feature("extrude")?.fields;
    let vars = &ws.session.doc.variables;
    // A free-plane profile resting on a body: the side that body was on when the step ran.
    let on_body = e.params.get("face").is_some()
        || e.params
            .get("sketch")
            .and_then(Value::as_u64)
            .and_then(|id| ws.session.doc.sketch(shapecraft_doc::ItemId(id)))
            .is_some_and(|s| s.on_body.is_some());
    let side = if on_body { Some(-1.0) } else { e.params.get("auto_side").and_then(Value::as_f64) };
    Some(Extrude {
        profile: history::profile_count(step).unwrap_or(1),
        symmetric: get("sides").and_then(Value::as_str) == Some("symmetric"),
        two: (get("sides").and_then(Value::as_str) == Some("two")).then(|| get("distance2").and_then(Value::as_f64)).flatten(),
        extras: ws.settings.extras,
        through_all: get("extent").and_then(Value::as_str) == Some("through_all"),
        to_object: get("extent").and_then(Value::as_str) == Some("to_object"),
        from_plane: get("start_plane").is_some_and(|v| !v.is_null()),
        offset: get("start_offset").and_then(Value::as_f64),
        distance: history::value(step, &fields[0], vars),
        draft: history::value(step, &fields[1], vars),
        result: get("result").and_then(Value::as_str).unwrap_or("auto").to_string(),
        side,
        typed: None,
        exprs: [history::expression(step, &fields[0]).map(str::to_string), history::expression(step, &fields[1]).map(str::to_string)],
        to_picks: Some(usize::from(get("to").is_some_and(|v| !v.is_null()))),
        start_picks: Some(usize::from(get("start_plane").is_some_and(|v| !v.is_null()))),
        to_noun: target_noun(get("to")),
        start_noun: target_noun(get("start_plane")),
    })
    .map(|mut x| {
        // A To Object or Start Plane being picked shows on the card before Done puts it in the step.
        if let Some(ed) = ws.pick_edit.as_ref().filter(|ed| ed.step == i) {
            let noun = target_noun(ed.picks.first().map(step_picks::pick_json).as_ref());
            match ed.slot.key {
                "to" => {
                    (x.to_object, x.to_picks, x.to_noun) = (true, Some(ed.picks.len()), noun);
                    x.through_all = false;
                }
                "start_plane" => {
                    (x.from_plane, x.start_picks, x.start_noun) = (true, Some(ed.picks.len()), noun);
                    x.offset = None;
                }
                _ => {}
            }
        }
        x
    })
}

/// A turn made with Rotate Around Axis, as its card lists it: what turns and the axis as the step has them (or as they
/// are being picked again), the angle (the pull while its handle is held) and Copy.
fn step_rotate_rows(ws: &Workspace, i: usize, step: &shapecraft_doc::HistoryStep) -> Option<Vec<Row>> {
    let p = &step.entries.first()?.params;
    let slots = step_picks::step_slots(step);
    let picked = |slot: &Slot| match ws.pick_edit.as_ref().filter(|ed| ed.step == i && ed.slot == *slot) {
        Some(ed) => ed.picks.clone(),
        None => step_picks::picks(step, slot),
    };
    let open = if let Tool::RotateAxis(t) = &ws.tool { Some(t).filter(|t| t.step.is_some_and(|(s, _)| s == i)) } else { None };
    let turned = match open {
        Some(t) => t.with_gone(),
        None => slots.first().map(picked).unwrap_or_default(),
    };
    let given = |k: &str| p.get(k).filter(|v| !v.is_null());
    let edited = ws.pick_edit.as_ref().filter(|ed| ed.step == i && slots.get(1) == Some(&ed.slot));
    let axis = match (open, edited) {
        (Some(t), _) => t.about.as_ref().map(super::tools::axis_noun),
        (None, Some(ed)) => match ed.picks.first() {
            Some(a) => Some(axis_noun_of(Some(&step_picks::pick_json(a)))),
            None => ed.line.map(|_| "axis"),
        },
        _ if given("about").is_some() => Some(axis_noun_of(given("about"))),
        _ => (given("origin").is_some() && given("axis").is_some()).then_some("axis"),
    };
    let field = history::feature("rotate")?.fields.first()?;
    let (mut angle, mut expr) =
        (history::value(step, field, &ws.session.doc.variables), history::expression(step, field).map(str::to_string));
    // Its handle held on the canvas: the card shows the pull, as the handle's pill does.
    if let Some(t) = open.filter(|t| t.dragging.is_some()) {
        (angle, expr) = (t.angle, None);
    }
    let copy = p.get("copy").and_then(Value::as_bool).unwrap_or(false);
    Some(rotate_rows(turned, axis, angle, expr, copy))
}

/// What a turn's axis, as its step keeps it, is called on its chip.
fn axis_noun_of(about: Option<&Value>) -> &'static str {
    match about {
        Some(v) if v.get("edge").is_some() => "edge",
        Some(v) if v.get("face").is_some() => "face",
        _ => "axis",
    }
}

/// A plain feature step: its number fields.
fn step_rows(ws: &Workspace, i: usize) -> Option<(String, Vec<Row>, String)> {
    let doc = &ws.session.doc;
    let step = doc.history.iter().chain(&doc.future).nth(i)?;
    if step.kind == "extrude" {
        let mut e = step_extrude(ws, i)?;
        // Its distance or draft handle held on the canvas: the card shows the pull, as the handle's label does.
        if let Tool::Extrude(t) = &ws.tool
            && t.step.is_some_and(|(s, _)| s == i)
        {
            if t.dragging.is_some() {
                e.distance = t.distance;
                e.exprs[0] = None;
            }
            if t.drafting.is_some() {
                e.draft = t.draft;
                e.exprs[1] = None;
            }
            if t.two_dragging.is_some() {
                e.two = t.two;
            }
        }
        let (rows, sub) = extrude_rows(&e);
        return Some((step.label.clone(), rows, sub));
    }
    // Its arrow or profile slider held on the canvas: the card shows that value, as the handle's label does.
    let held = match &ws.tool {
        Tool::Fillet(t) if t.step.is_some_and(|(s, _)| s == i) => Some(t),
        _ => None,
    };
    if step.kind == "fillet" {
        let mut f = step_fillet(ws, i)?;
        if let Some(t) = held {
            if t.dragging.is_some() {
                f.radius = t.radius;
                f.expr = None;
            }
            if t.slider.is_some() {
                f.curvature = t.curvature;
            }
        }
        return Some((step.label.clone(), fillet_rows(&f), String::new()));
    }
    if step.kind == "chamfer" {
        let e = step.entries.first()?;
        let edges = e.params.get("edges").and_then(Value::as_array).map_or(1, Vec::len);
        let mut d1 = e.params.get("distance").and_then(Value::as_f64)?;
        if let Some(t) = held.filter(|t| t.dragging.is_some()) {
            d1 = t.radius;
        }
        let mut d2 = e.params.get("distance2").and_then(Value::as_f64);
        if let Some(two) = held.and_then(|t| t.two.as_ref()).filter(|w| w.dragging.is_some()) {
            d2 = Some(two.d2);
        }
        let tangent = e.params.get("tangent_edges").and_then(Value::as_bool) != Some(false);
        return Some((step.label.clone(), chamfer_rows(edges, d1, d2, "distance", tangent), String::new()));
    }
    if step.kind == "rotate" && step.entries.first().is_some_and(|e| history::by_axis_tool(&e.params)) {
        return Some((step.label.clone(), step_rotate_rows(ws, i, step)?, String::new()));
    }
    if step_picks::mirrors_bodies(step) {
        let rows = match &ws.tool {
            Tool::BodyMirror(t) if t.edit.is_some() => mirror_rows(t.with_gone(), t.plane_noun(), t.keep, "copy"),
            _ => {
                let e = step.entries.first()?;
                let plane = MirrorPlane::of_params(&e.params).map(|p| p.noun());
                let keep = e.params.get("copy").and_then(Value::as_bool).unwrap_or(true);
                mirror_rows(step_picks::turned(&e.params, &e.selection), plane, keep, "copy")
            }
        };
        return Some((step.label.clone(), rows, String::new()));
    }
    if matches!(step.kind.as_str(), "loft" | "sweep")
        || step.kind == "fill" && step.entries.first().is_some_and(|e| e.params.get("body").is_none())
    {
        let counts: Vec<usize> = step_picks::slots(&step.kind).iter().map(|s| step_picks::picks(step, s).len()).collect();
        let e = step.entries.first()?;
        let vars = &ws.session.doc.variables;
        let get = |key: &str| -> Option<Value> {
            let v = e.params.get(key)?.clone();
            // A typed expression shows as it was typed, and counts as what it works out to.
            match (&v, matches!(key, "twist" | "scale" | "start_magnitude" | "end_magnitude")) {
                (Value::String(x), true) => shapecraft_doc::expr::eval(x, vars).ok().map(|n| json!(n)),
                _ => Some(v),
            }
        };
        let (rows, sub) = feature_rows(&step.kind, &counts, &get);
        return Some((step.label.clone(), rows, sub));
    }
    if step.kind == "thread" {
        return Some((step.label.clone(), thread_rows(&step_thread(ws, i)?), String::new()));
    }
    if let Some(p) = step_linear(ws, i) {
        let picked =
            |label: &str| step_picks::slots(&step.kind).iter().find(|s| s.label == label).map_or(0, |s| step_picks::picks(step, s).len());
        let targets = cut_list(ws, i).map_or(0, |l| l.len());
        let rows = linear_rows(picked("Bodies"), picked("Faces"), &p.dirs, p.result, targets);
        return Some((step.label.clone(), rows, String::new()));
    }
    if step.kind == "pattern_circular" {
        let p = step_circular(ws, i)?;
        let picked =
            |label: &str| step_picks::slots(&step.kind).iter().find(|s| s.label == label).map_or(0, |s| step_picks::picks(step, s).len());
        let angle = if p.spacing { super::tools::spacing_step(p.total, p.count) } else { p.total };
        let targets = cut_list(ws, i).map_or(0, |l| l.len());
        let rows = circular_rows(
            picked("Bodies"),
            picked("Faces"),
            p.has_axis,
            p.spacing,
            angle,
            p.uniform,
            i64::from(p.count),
            p.result,
            targets,
        );
        return Some((step.label.clone(), rows, String::new()));
    }
    if step.kind == "offset_face"
        && let Some(rows) = step_offset_rows(ws, i, step)
    {
        return Some((step.label.clone(), rows, String::new()));
    }
    if step.kind == "offset_plane"
        && let Some(rows) = step_plane_rows(ws, i, step)
    {
        return Some((step.label.clone(), rows, String::new()));
    }
    if step.kind == "shell" {
        let e = step.entries.first()?;
        let field = history::feature("shell")?.fields.first()?;
        let faces = e.params.get("faces").and_then(Value::as_array).map_or(0, Vec::len);
        let round = e.params.get("corners").and_then(Value::as_str) == Some("round");
        let (th, expr) = match &ws.tool {
            // Its arrow held on the canvas: the card shows the pull.
            Tool::Shell(t) if t.step.is_some_and(|(s, _)| s == i) && t.dragging.is_some() => (t.thickness, None),
            _ => (history::value(step, field, &ws.session.doc.variables), history::expression(step, field).map(str::to_string)),
        };
        return Some((step.label.clone(), shell_rows(faces, th, expr, round), String::new()));
    }
    // A primitive's card from History: its sizes and Result (the article: Base Center isn't changed here).
    if step.kind == "primitive" {
        let e = step.entries.first()?;
        let num = |k: &str, d: f64| e.params.get(k).and_then(Value::as_f64).unwrap_or(d);
        let n = |label, key: &'static str, d: f64| Row::Number(label, key, FieldKind::Length, num(key, d), None);
        let mut rows = match e.params.get("kind").and_then(Value::as_str) {
            Some("sphere") => vec![n("Diameter", "diameter", 10.0)],
            Some("cone") => {
                vec![n("Base Diameter", "base_diameter", 10.0), n("Top Diameter", "top_diameter", 0.0), n("Height", "height", 10.0)]
            }
            Some("cylinder") => vec![n("Diameter", "diameter", 10.0), n("Height", "height", 10.0)],
            _ => vec![n("Length", "length", 10.0), n("Width", "width", 10.0), n("Height", "height", 10.0)],
        };
        let result = e.params.get("result").and_then(Value::as_str).unwrap_or("new");
        let shown = PRIMITIVE_RESULTS.iter().find(|r| r.1 == result).map_or("New Body", |r| r.0);
        rows.push(Row::Choice("Result", "result", shown, PRIMITIVE_RESULTS));
        return Some((step.label.clone(), rows, String::new()));
    }
    // An Unlinked Copy has nothing to set (s29-024).
    if step.kind == "unlinked_copy" {
        return None;
    }
    let feature = history::feature(&step.kind)?;
    let vars = &ws.session.doc.variables;
    let mut rows = Vec::new();
    if let Some(n) = history::profile_count(step) {
        rows.push(Row::Picks("Profile", "face", n));
    }
    for slot in step_picks::step_slots(step) {
        let line = usize::from(step_picks::free_line(step, slot).is_some());
        rows.push(Row::Picks(slot.label, slot.noun, step_picks::picks(step, slot).len().max(line)));
    }
    for f in feature.fields {
        rows.push(Row::Number(f.label, f.key, f.kind, history::value(step, f, vars), history::expression(step, f).map(str::to_string)));
    }
    Some((step.label.clone(), rows, String::new()))
}

fn show_value(kind: FieldKind, v: f64, units: shapecraft_doc::Units) -> String {
    match kind {
        FieldKind::Length => format_length(v, units),
        FieldKind::Angle => format!("{}°", format_length(v, shapecraft_doc::Units::Millimeter).trim_end_matches(" mm")),
        FieldKind::Count => format!("{}", v.round() as i64),
        FieldKind::Factor => format_length(v, shapecraft_doc::Units::Millimeter).trim_end_matches(" mm").to_string(),
    }
}

/// The step open from History, with its tool on the canvas or only its card, when that card can show now. One that waits
/// for the model before it has none yet, unless its tool is up already.
pub(in crate::workspace) fn carded_step(ws: &Workspace) -> Option<usize> {
    let step = match ws.tool.opened_step() {
        Some((i, _)) => Some(i),
        None => ws.history.open.filter(|_| matches!(ws.tool, Tool::Idle) && !awaits_model(ws) || ws.edits_mirror_step()),
    };
    step.filter(|&i| ws.show_history && ws.drawings.is_none() && !ws.visualizing && step_rows(ws, i).is_some())
}

/// Whether the open step's card is on screen.
pub(in crate::workspace) fn step_card_shown(ws: &Workspace) -> bool {
    !ws.card.hidden && carded_step(ws).is_some()
}

/// Applies the number still being typed in the open step's card, if it's a valid one. A click that closes the step or
/// hides its card is handled before the card is drawn, so the field wouldn't get to do it.
pub(in crate::workspace) fn settle_typed(ws: &mut Workspace) {
    let Some((key, text, _)) = ws.card.editing.take() else { return };
    let Some(step) = carded_step(ws) else { return };
    let kind = step_rows(ws, step).and_then(|(_, rows, _)| {
        rows.iter().find_map(|r| match r {
            Row::Number(_, k, kind, ..) if *k == key => Some(*kind),
            _ => None,
        })
    });
    let value = kind.and_then(|kind| super::history::parse_value(kind, &text, ws.session.doc.units, &ws.session.doc.variables));
    if let Some(value) = value {
        apply(ws, Source::Step(step), key, value);
    }
}

/// Draws the card when there's one to show, and applies what was changed.
pub(super) fn show(ws: &mut Workspace, ui: &mut Ui) {
    // Picking a step's edges, bodies or picks again from its card takes over from the step's canvas tool.
    if ws.tool.opened_step().is_some() && (ws.cut_edit.is_some() || ws.edge_edit.is_some() || ws.pick_edit.is_some()) {
        ws.tool = Tool::Idle;
    }
    // Picking a profile ends with its card, or when the step is gone (undone); the step's own handles stay up meanwhile.
    if ws.profile_edit.is_some_and(|(s, sketch)| {
        Some(s) != ws.history.open
            || step_profiles(ws, s).is_none_or(|(now, _)| now != sketch)
            || !(matches!(ws.tool, Tool::Idle) || ws.tool.opened_step().is_some_and(|(i, _)| i == s))
    }) {
        ws.profile_edit = None;
    }
    if ws.cut_edit.as_ref().is_some_and(|(s, _)| Some(*s) != ws.history.open || !matches!(ws.tool, Tool::Idle)) {
        ws.cut_edit = None;
    }
    if ws.edge_edit.as_ref().is_some_and(|e| Some(e.step) != ws.history.open || !matches!(ws.tool, Tool::Idle)) {
        edge_end(ws, false);
    }
    step_picks::tend(ws);
    mirror_tend(ws);
    step_tool(ws);
    sync_circular_step(ws);
    sync_linear_step(ws);
    sync_rotate_step(ws);
    say_no_model(ws);
    if !matches!(&ws.tool, Tool::RotateAxis(t) if t.step.is_some()) {
        ws.card.rotate_wait = None;
    }
    if let Some(at) = ws.card.rotate_wait.filter(|at| *at > ws.now) {
        ui.ctx().request_repaint_after(std::time::Duration::from_secs_f64(at - ws.now));
    }
    // Show on Tool Start: a card tool that has just started opens its card once.
    // (A tool a pick started counts: the reference lights it as running, s29-010.)
    let tool_name = match &ws.tool {
        t if t.opened_step().is_some() || ws.edits_mirror_step() => None,
        Tool::Extrude(_) => Some("extrude"),
        Tool::Fillet(t) if !t.chamfer => Some("fillet"),
        Tool::Fillet(_) => Some("chamfer"),
        Tool::Thread(_) => Some("thread"),
        Tool::Loft(_) => Some("loft"),
        Tool::Sweep(_) => Some("sweep"),
        Tool::Fill(_) => Some("fill"),
        Tool::Shell(_) => Some("shell"),
        Tool::Mirror(t) if t.split => Some("split"),
        _ if options_card(ws).is_some() => Some("options"),
        Tool::Primitive(t) if t.at.is_some() => Some("primitive"),
        _ => None,
    };
    if tool_name != ws.card.seen_tool {
        ws.card.seen_tool = tool_name;
        if tool_name.is_some() && ws.settings.card_on_tool_start && ws.options_menu.is_none() {
            ws.options_menu = Some(ws.viewport_rect.left_top());
        }
    }
    let source = match &ws.tool {
        // (A field of a Mirror step edited: the card is still the step's.)
        t if t.opened_step().is_some() || matches!(t, Tool::Idle) || ws.edits_mirror_step() => {
            match carded_step(ws).filter(|_| step_card_shown(ws)) {
                Some(i) => Source::Step(i),
                None => return,
            }
        }
        Tool::Extrude(t) if ws.options_menu.is_some() => Source::Tool(Box::new(t.clone())),
        Tool::Fillet(t) if ws.options_menu.is_some() => Source::Fillet(Box::new(t.clone())),
        Tool::Thread(t) if ws.options_menu.is_some() => Source::Thread(Box::new(t.clone())),
        Tool::Loft(_) if ws.options_menu.is_some() => Source::Feature("loft"),
        Tool::Sweep(_) if ws.options_menu.is_some() => Source::Feature("sweep"),
        Tool::Fill(_) if ws.options_menu.is_some() => Source::Feature("fill"),
        Tool::Shell(t) if ws.options_menu.is_some() => Source::Shell(Box::new(t.clone())),
        Tool::Mirror(t) if ws.options_menu.is_some() && t.split => Source::Split { items: t.items.len(), with: t.with.len(), keep: t.keep },
        _ if ws.options_menu.is_some() && options_card(ws).is_some() => Source::Options,
        Tool::Primitive(t) if ws.options_menu.is_some() && t.at.is_some() => Source::Primitive(Box::new(t.clone())),
        _ => return,
    };
    let (title, rows, result_sub) = match &source {
        Source::Tool(t) => {
            let (rows, sub) = extrude_rows(&tool_extrude(ws, t));
            ("Extrude".to_string(), rows, sub)
        }
        Source::Fillet(t) if t.chamfer => (
            "Chamfer".to_string(),
            chamfer_rows(t.edges.len().max(1), t.radius, t.two.as_ref().map(|d| d.d2), "radius", t.tangent),
            String::new(),
        ),
        Source::Fillet(t) => ("Fillet".to_string(), fillet_rows(&tool_fillet(t)), String::new()),
        Source::Thread(t) => ("Thread".to_string(), thread_rows(&tool_thread(t)), String::new()),
        Source::Shell(t) => ("Shell".to_string(), shell_rows(t.faces.len(), t.thickness, None, t.round), String::new()),
        Source::Split { items, with, keep } => (
            "Split Body".to_string(),
            vec![
                Row::Picks("To Split", "body", *items),
                Row::Picks("Split With", "item", *with),
                Row::Switch("Keep Originals", "keep", *keep),
            ],
            String::new(),
        ),
        Source::Feature(kind) => {
            let counts = tool_picks(&ws.tool).map(|p| p.len());
            let (set, result) = match &ws.tool {
                Tool::Loft(t) => (t.set.clone(), t.result),
                Tool::Sweep(t) => (t.set.clone(), t.result),
                Tool::Fill(t) => (serde_json::Map::new(), t.result),
                _ => return,
            };
            let get = |key: &str| if key == "result" { Some(json!(result)) } else { set.get(key).cloned() };
            let (rows, sub) = feature_rows(kind, &counts, &get);
            (["Loft", "Sweep", "Fill (Beta)"][["loft", "sweep", "fill"].iter().position(|k| k == kind).unwrap_or(0)].to_string(), rows, sub)
        }
        Source::Step(i) => match step_rows(ws, *i) {
            Some(r) => r,
            None => return,
        },
        Source::Primitive(t) => (t.name().to_string(), primitive_rows(t), String::new()),
        Source::Options => match options_card(ws) {
            Some((title, rows)) => (title.to_string(), rows, String::new()),
            None => return,
        },
    };
    // Why nothing comes of the picks, in a red bar over the settings.
    let error: Option<String> = match &source {
        Source::Feature(_) => ws.preview.as_ref().and_then(|p| p.error.clone()),
        // Mirror's waits, as its message does, for a second click that may take the whole body.
        Source::Step(i) => step_error(ws, *i).or_else(|| ws.mirror_refusal().map(str::to_string)),
        Source::Options => ws.mirror_refusal().map(str::to_string),
        _ => None,
    };
    let bar = if error.is_some() { 44.0 } else { 0.0 };
    let units = ws.session.doc.units;
    let bounds = ui.ctx().content_rect();
    // A card taller than the window keeps its title and scrolls its settings.
    let (height, max_scroll) = card_fit(bar + 42.0 + 10.0 + rows.iter().map(Row::height).sum::<f32>(), bounds.height());
    // Where it was dragged last (kept on screen), else over the foot of the Items sidebar.
    let home = pos2(bounds.left() + 4.0, bounds.bottom() - 5.0 - height);
    let mut corner = ws.settings.card_at.map_or(home, |[x, y]| pos2(x, y));
    if let Some((from, moved)) = ws.card.drag {
        corner = from + moved;
    }
    let corner = pos2(
        corner.x.clamp(bounds.left(), (bounds.right() - CARD_W).max(bounds.left())),
        corner.y.clamp(bounds.top(), (bounds.bottom() - height).max(bounds.top())),
    );
    let card = Rect::from_min_size(corner, vec2(CARD_W, height));
    let mut change: Option<(&'static str, Value)> = None;
    let mut pick_hint: Option<&'static str> = None;
    let mut open_popup: Option<(&'static str, egui::Pos2)> = None;
    let mut profile_click: Option<usize> = None;
    let mut cut_click: Option<usize> = None;
    let mut edge_click: Option<usize> = None;
    let mut cut_clear: Option<usize> = None;
    let mut target_off: Option<(usize, usize)> = None;
    let mut slot_click: Option<(usize, Slot)> = None;
    let mut center_click = false;
    let mut slot_drop: Option<(usize, Slot, usize)> = None;
    // A pick let go of in the running tool's card: which row, which pick.
    let mut drop_pick: Option<(usize, usize)> = None;
    // The running Extrude's To Object: pick it again (true) or let it go (false).
    let mut tool_to: Option<bool> = None;
    // A fillet's edge or an extrude's profile let go of by its own ×: the row, which one.
    let mut own_drop: Option<(&'static str, usize)> = None;
    // The running Rotate Around Axis: a × on a To Rotate chip (its pick) or on the Axis chip (None).
    let mut rotate_off: Option<Option<Pick>> = None;
    // Its To Rotate row (true) or Axis row (false) clicked.
    let mut rotate_row: Option<bool> = None;
    // A × on a To Rotate chip of a Rotate Around Axis step's card: the step, its slot and which pick.
    let mut turned_drop: Option<(usize, Slot, Pick)> = None;
    // Whether its clicks pick what turns (the To Rotate row's dot beats) or the axis (the Axis row's does).
    let rotate_turned = match &ws.tool {
        Tool::RotateAxis(t) if matches!(source, Source::Options) => Some(t.picking_turned || t.about.is_some() || !t.has_picks()),
        _ => None,
    };
    // The running Mirror: a × on a To Mirror chip (its pick) or on the Mirror Plane chip (None).
    let mut mirror_off: Option<Option<Pick>> = None;
    // Its row clicked.
    let mut mirror_row: Option<MirrorField> = None;
    // The row its clicks pick for (None: either).
    let mirror_field = match &ws.tool {
        Tool::BodyMirror(t) if matches!(source, Source::Options) => Some(t.field),
        _ => None,
    };
    // The field of a Mirror step being edited.
    let mirror_edited = match &ws.tool {
        Tool::BodyMirror(t) if t.edit.is_some() => t.field,
        _ => None,
    };
    egui::Area::new(ui.scope_id().with("step-card")).fixed_pos(card.min).order(egui::Order::Foreground).show(ui.ctx(), |ui| {
        let (rect, _) = ui.allocate_exact_size(card.size(), Sense::click());
        let p = ui.painter().clone();
        p.rect_filled(rect, radius(10), card_bg());
        p.rect_stroke(rect, radius(10), Stroke::new(1.0, theme::c(0x6f6d6d)), StrokeKind::Inside);
        let head = pos2(rect.left() + 16.0, rect.top() + 19.0);
        p.text(head, Align2::LEFT_CENTER, tr(&title), theme::strong(13.0), Tokens::text_strong());
        let more = pos2(rect.right() - 22.0, head.y);
        // The title row drags the card; the ⋯ ring opens when it opens by itself.
        let title_bar = Rect::from_min_max(rect.min, pos2(more.x - 12.0, rect.top() + 37.0));
        let grip = ui.interact(title_bar, ui.scope_id().with("card-title"), Sense::drag());
        if grip.drag_started() {
            ws.card.drag = Some((corner, vec2(0.0, 0.0)));
        }
        if let Some((_, moved)) = &mut ws.card.drag {
            *moved += grip.drag_delta();
            if grip.drag_stopped() {
                ws.settings.card_at = Some([corner.x, corner.y]);
                ws.card.drag = None;
            }
        }
        if grip.hovered() {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
        }
        if ui.interact(Rect::from_center_size(more, vec2(20.0, 20.0)), ui.scope_id().with("card-more"), Sense::click()).clicked() {
            ws.card.more = !ws.card.more;
            ws.popup_opened_at = ws.now;
        }
        more_dots(&p, more);
        p.hline(rect.x_range(), rect.top() + 37.0, Stroke::new(1.0, theme::c(0x4d4a4a)));
        if let Some(why) = &error {
            let r = Rect::from_min_size(pos2(rect.left() + 5.0, rect.top() + 42.0), vec2(rect.width() - 10.0, 38.0));
            p.rect_filled(r, radius(6), theme::c(0x6b2c30));
            icons::paint(
                &p,
                Rect::from_center_size(pos2(r.left() + 16.0, r.center().y), vec2(13.0, 13.0)),
                Icon::Warning,
                Tokens::danger(),
            );
            let text = p.layout(crate::i18n::tr_s(why.clone()), theme::body(11.5), Color32::WHITE, r.width() - 40.0);
            p.galley(pos2(r.left() + 30.0, r.center().y - text.size().y.min(36.0) / 2.0), text, Color32::WHITE);
        }
        let inner = Rect::from_min_max(pos2(rect.left() + 5.0, rect.top() + 42.0 + bar), pos2(rect.right() - 5.0, rect.bottom() - 5.0));
        if ui.rect_contains_pointer(rect) {
            ws.card.scroll -= ui.input(|i| i.smooth_scroll_delta.y);
        }
        ws.card.scroll = ws.card.scroll.clamp(0.0, max_scroll);
        if max_scroll > 0.0 {
            // A thin bar down the right edge: where the settings in view are among all of them.
            let seen = inner.height() / (inner.height() + max_scroll);
            let thumb =
                Rect::from_min_size(pos2(rect.right() - 4.0, inner.top() + ws.card.scroll * seen), vec2(3.0, inner.height() * seen));
            p.rect_filled(thumb, radius(2), pill_grey());
        }
        // Settings scrolled out of the card are neither drawn nor clicked.
        ui.set_clip_rect(inner);
        let p = p.with_clip_rect(inner);
        // One panel under the settings, or one per run of them between headings.
        let mut top = inner.top() - ws.card.scroll;
        for run in rows.split(|r| matches!(r, Row::Section(_))) {
            let h: f32 = run.iter().map(Row::height).sum();
            if h > 0.0 {
                p.rect_filled(Rect::from_min_size(pos2(inner.left(), top), vec2(inner.width(), h)), radius(7), inner_bg());
            }
            top += h + SECTION;
        }
        let lx = inner.left() + 11.0;
        let rx = inner.right() - 11.0;
        let mut y = inner.top() - ws.card.scroll;
        for (n, row) in rows.iter().enumerate() {
            let h = row.height();
            let cy = y + ROW / 2.0;
            // A rule between two settings of a panel.
            if n > 0 && !matches!(row, Row::Section(_)) && !matches!(rows[n - 1], Row::Section(_)) {
                p.hline(lx..=rx, y, Stroke::new(1.0, rule()));
            }
            match row {
                Row::Section(label) => {
                    p.text(pos2(lx, y + 27.0), Align2::LEFT_CENTER, tr(label), theme::body(11.0), Tokens::text_dim());
                }
                Row::Picks(label, noun, count) => {
                    p.text(pos2(lx, y + 18.0), Align2::LEFT_CENTER, tr(label), theme::body(13.0), Tokens::text());
                    // Edit... picks the step's regions again in the view; Done applies them.
                    let cut_step = match (&source, *label) {
                        (Source::Step(i), l) if is_target_row(l) => Some(*i),
                        _ => None,
                    };
                    // A setting with picks of its own (a path, a target, the bodies moved).
                    let slot = match &source {
                        Source::Step(i) => {
                            let all = ws.session.all_steps();
                            all.get(*i).and_then(|h| step_picks::step_slots(h).iter().find(|s| s.label == *label)).map(|s| (*i, *s))
                        }
                        _ => None,
                    };
                    let axis_editing = *label == "Axis" && matches!(&ws.tool, Tool::RotateAxis(t) if t.editing == Some(TurnField::Axis));
                    let plane_editing = *label == "Mirror Plane" && mirror_edited == Some(MirrorField::Plane);
                    if axis_editing || plane_editing {
                        beating_dot(ui, &p, pos2(rx - 6.0, y + 48.0));
                    }
                    let from_editing = *label == "Plane" && slot.is_some_and(|(i, _)| offset_plane_editing(ws, i) == Some(true));
                    let offset_editing = matches!(source, Source::Step(_))
                        && matches!(&ws.tool, Tool::OffsetFace(t)
                            if t.editing.is_some() && t.editing == slot.map(|(_, s)| offset_field(&s)));
                    let slot_editing = axis_editing
                        || from_editing
                        || plane_editing
                        || offset_editing
                        || slot.is_some_and(|(i, s)| ws.pick_edit.as_ref().is_some_and(|e| e.step == i && e.slot == s));
                    // Extrude's To Object and Start Plane: a chip clicked picks again, and a dot beats while picking.
                    let extrude_row = matches!(*label, "To Object" | "Start Plane");
                    let extrude_picking = extrude_row
                        && match &source {
                            Source::Step(i) => slot_editing && ws.session.all_steps().get(*i).is_some_and(|h| h.kind == "extrude"),
                            Source::Tool(t) => *label == "To Object" && t.picking == Some("to"),
                            _ => false,
                        };
                    let edge_editing = slot.is_none()
                        && *label == "Edge"
                        && matches!((&source, ws.edge_edit.as_ref()), (Source::Step(i), Some(e)) if e.step == *i);
                    // An opened circular pattern's Center, picked on the canvas by its tool.
                    let center_picking = matches!((&source, *label), (Source::Step(_), "Center"))
                        && matches!(&ws.tool, Tool::CircularPattern(t) if t.picking_center);
                    // The running Offset Face's Opposite Face: picked again only when asked, unlike its Face.
                    let opposite = matches!(source, Source::Options) && *label == "Opposite Face";
                    let opposite_picking = opposite && matches!(&ws.tool, Tool::OffsetFace(t) if t.picking_opposite);
                    let editing = slot_editing
                        || edge_editing
                        || opposite_picking
                        || center_picking
                        || match cut_step {
                            Some(i) => ws.cut_edit.as_ref().is_some_and(|(s, _)| *s == i),
                            None if slot.is_some() => false,
                            None => matches!((&source, ws.profile_edit.as_ref()), (Source::Step(i), Some((s, ..))) if s == i),
                        };
                    let link = Rect::from_min_max(pos2(rx - 50.0, y + 8.0), pos2(rx, y + 28.0));
                    // Split Body's rows are only their chips (s29-027); a running tool's are always being picked, as the dot
                    // at their right says.
                    let editable =
                        opposite || !matches!(source, Source::Split { .. } | Source::Feature(_) | Source::Options | Source::Thread(_));
                    // Rotate Around Axis's Axis row: its dot beats while clicks pick the axis, and a click on the row
                    // has them do so.
                    let rotate_axis = rotate_turned.filter(|_| *label == "Axis");
                    if let Some(turned) = rotate_axis {
                        if turned {
                            steady_dot(&p, pos2(rx - 6.0, y + 48.0));
                        } else {
                            beating_dot(ui, &p, pos2(rx - 6.0, y + 48.0));
                        }
                        if row_clicked(ui, n, Rect::from_min_max(pos2(lx, y), pos2(rx, y + 30.0)), pos2(rx - 6.0, y + 48.0)) {
                            rotate_row = Some(false);
                        }
                    } else if let Some(field) = mirror_field {
                        let dot = pos2(rx - 6.0, y + 48.0);
                        if field == Some(MirrorField::Items) {
                            steady_dot(&p, dot);
                        } else {
                            beating_dot(ui, &p, dot);
                        }
                        if row_clicked(ui, n, Rect::from_min_max(pos2(lx, y), pos2(rx, y + 30.0)), dot) {
                            mirror_row = Some(MirrorField::Plane);
                        }
                    } else if opposite {
                        if opposite_picking {
                            beating_dot(ui, &p, pos2(rx - 6.0, y + 48.0));
                        }
                    } else if matches!(source, Source::Feature(_) | Source::Options | Source::Thread(_)) {
                        p.circle_filled(pos2(rx - 6.0, y + 48.0), 6.5, Tokens::accent().gamma_multiply(0.3));
                        p.circle_filled(pos2(rx - 6.0, y + 48.0), 2.8, Tokens::accent());
                    }
                    if extrude_picking {
                        // A halo that swells and fades around a steady core, 0.4 s a beat.
                        let s = (0.5 - 0.5 * (std::f64::consts::TAU * ui.input(|i| i.time) / 0.4).cos()) as f32;
                        p.circle_filled(pos2(rx - 6.0, y + 48.0), 5.5 + 2.0 * s, Tokens::accent().gamma_multiply(0.15 + 0.3 * s));
                        p.circle_filled(pos2(rx - 6.0, y + 48.0), 2.8, Tokens::accent());
                        ui.ctx().request_repaint();
                    }
                    let mut done_left = rx;
                    if editable {
                        let text = p.text(
                            pos2(rx, y + 18.0),
                            Align2::RIGHT_CENTER,
                            tr(if editing {
                                "Done"
                            } else if (slot.is_some() && *label != "Plane" || matches!(source, Source::Tool(_))) && *count == 0 {
                                "Select..."
                            } else {
                                "Edit..."
                            }),
                            theme::body(12.5),
                            link_blue(),
                        );
                        done_left = text.left();
                    }
                    if editable && ui.interact(link, ui.scope_id().with(("profile-edit", n)), Sense::click()).clicked() {
                        match (&source, *label) {
                            _ if slot.is_some() => slot_click = slot,
                            _ if opposite => pick_opposite(ws, !opposite_picking),
                            (Source::Tool(_), "To Object") => tool_to = Some(true),
                            (Source::Step(i), "Profile") => profile_click = Some(*i),
                            (Source::Step(i), l) if is_target_row(l) => cut_click = Some(*i),
                            (_, l) if is_target_row(l) && matches!(ws.tool, Tool::CircularPattern(_) | Tool::Pattern(_)) => {
                                pick_hint = Some("The bodies are found when the pattern is made: open its step to pick them")
                            }
                            (_, "Subtract From") => pick_hint = Some("The cut goes into the body the profile rests on"),
                            (Source::Thread(_), _) => pick_hint = Some("Click cylindrical faces in the view to add or remove them"),
                            (Source::Step(_), "Faces to Thread") => {
                                pick_hint = Some("Pick the faces again: undo the thread and thread them anew")
                            }
                            (Source::Step(i), "Edge") => edge_click = Some(*i),
                            (Source::Step(_), "Center") => center_click = true,
                            (Source::Step(_), _) => pick_hint = Some("Pick the edges again: open the step's body and fillet them anew"),
                            (Source::Split { .. }, _) => {
                                pick_hint = Some("Click bodies, faces, planes or sketches in the view to change them")
                            }
                            _ => pick_hint = Some("Click edges in the view to add or remove them"),
                        }
                    }
                    // An Extrude's or Revolve's profiles, picked in the view while its dot beats.
                    let profile_row = slot.is_none() && matches!((&source, *label), (Source::Step(_), "Profile"));
                    if profile_row && editing {
                        beating_dot(ui, &p, pos2(rx - 6.0, y + 48.0));
                        if let Source::Step(i) = &source
                            && !takes_one_profile(ws, *i)
                        {
                            let at = pos2(done_left - 12.0, y + 18.0);
                            more_dots(&p, at);
                            let hit = Rect::from_center_size(at, vec2(18.0, 20.0));
                            if ui.interact(hit, ui.scope_id().with("profile-more"), Sense::click()).clicked() {
                                ws.card.clear_at = if ws.card.clear_at.is_some() { None } else { Some(at + vec2(-8.0, 10.0)) };
                                ws.popup_opened_at = ws.now;
                            }
                        }
                    }
                    let count = match (cut_step, editing) {
                        _ if slot_editing => ws.pick_edit.as_ref().map_or(*count, |e| e.count()),
                        _ if slot.is_some() => *count,
                        _ if edge_editing => ws.edge_edit.as_ref().map_or(*count, |e| e.edges.len()),
                        (Some(_), true) => ws.cut_edit.as_ref().map_or(*count, |(_, l)| l.len()),
                        (Some(i), false) => cut_list(ws, i).map_or(*count, |l| l.len()),
                        (None, _) => *count,
                    };
                    if count == 0 && profile_row {
                        p.text(
                            pos2(lx, y + 48.0),
                            Align2::LEFT_CENTER,
                            tr("Select sketch profiles..."),
                            theme::body(11.5),
                            Tokens::text_dim(),
                        );
                        y += h;
                        continue;
                    }
                    if count == 0 && (slot.is_some() || matches!(source, Source::Feature(_) | Source::Tool(_) | Source::Options)) {
                        // (Offset Face's Face row holds several.)
                        let many = *label == "Face" && slot.is_some_and(|(_, s)| s.held == step_picks::Held::Faces);
                        let asks = if many { "Select faces..." } else { nothing_picked(label) };
                        p.text(pos2(lx, y + 48.0), Align2::LEFT_CENTER, tr(asks), theme::body(11.5), Tokens::text_dim());
                        y += h;
                        continue;
                    }
                    // One chip for each pick while a few fit, else one for all of them. A fillet's edges and an extrude's
                    // profiles too, each with its own × (as observed).
                    let own = profile_row
                        || !editing && matches!((&source, *label), (Source::Step(_), "Edge" | "Profile") | (Source::Fillet(_), "Edge"));
                    // A circular pattern's bodies to work on, one chip each.
                    let targets =
                        !editing && cut_step.is_some_and(|i| ws.session.all_steps().get(i).is_some_and(|h| h.kind == "pattern_circular"));
                    let each = (slot.is_some() || matches!(source, Source::Feature(_) | Source::Options) || own || targets) && count <= 4;
                    let picking = slot_editing
                        || extrude_picking
                        || center_picking
                        || profile_row && editing
                        || opposite_picking
                        || !opposite && matches!(source, Source::Feature(_) | Source::Options | Source::Thread(_));
                    let row_of = rows.iter().take(n).filter(|r| matches!(r, Row::Picks(..))).count();
                    let mut cx = lx;
                    for k in 0..if each { count } else { 1 } {
                        let m = if each { 1 } else { count };
                        let g = p.layout_no_wrap(
                            crate::i18n::tr_s(format!("{m} {noun}{}", if m == 1 { "" } else { "s" })),
                            theme::strong(10.5),
                            Tokens::text_strong(),
                        );
                        let chip = Rect::from_min_size(pos2(cx, y + 39.0), vec2(g.size().x + 27.0, 18.0));
                        cx = chip.right() + 4.0;
                        p.rect_filled(chip, radius(9), if picking { Tokens::accent() } else { theme::c(0x4a4848) });
                        p.galley(pos2(chip.left() + 6.0, chip.center().y - g.size().y / 2.0), g, Tokens::text_strong());
                        let xc = pos2(chip.right() - 9.0, chip.center().y);
                        p.circle_filled(xc, 5.0, Color32::from_white_alpha(170));
                        p.text(xc, Align2::CENTER_CENTER, "×", theme::strong(8.0), theme::c(0x4a4848));
                        // The chip itself picks again, as Edit... does (the × over it keeps its own click).
                        if extrude_row
                            && !extrude_picking
                            && ui.interact(chip, ui.scope_id().with(("chip-pick", n, k)), Sense::click()).clicked()
                        {
                            match &source {
                                Source::Step(_) => slot_click = slot,
                                Source::Tool(_) => tool_to = Some(true),
                                _ => {}
                            }
                        }
                        // The × lets go of what the chip counts: for a cut, the bodies, picked again with Edit...
                        let off = ui.interact(
                            Rect::from_center_size(xc, vec2(16.0, 16.0)),
                            ui.scope_id().with(("chip-clear", n, k)),
                            Sense::click(),
                        );
                        if off.clicked() {
                            let which = if each { k } else { usize::MAX };
                            match (cut_step, slot) {
                                (Some(i), _) if targets && each => target_off = Some((i, k)),
                                (Some(i), _) => cut_clear = Some(i),
                                (None, Some((i, slot))) => slot_drop = Some((i, slot, which)),
                                _ if rotate_axis.is_some() => rotate_off = Some(None),
                                _ if mirror_field.is_some() => mirror_off = Some(None),
                                _ if matches!(source, Source::Feature(_) | Source::Options) => drop_pick = Some((row_of, which)),
                                _ if matches!(source, Source::Tool(_)) && *label == "To Object" => tool_to = Some(false),
                                _ if own && (which != usize::MAX || *label == "Profile") => own_drop = Some((*label, which)),
                                _ => {}
                            }
                        }
                    }
                }
                Row::Chips(label, chips) => {
                    p.text(pos2(lx, y + 18.0), Align2::LEFT_CENTER, tr(label), theme::body(13.0), Tokens::text());
                    // A step's row: Edit... picks it again in the view, Done applies that.
                    let slot = match &source {
                        Source::Step(i) => ws
                            .session
                            .all_steps()
                            .get(*i)
                            .and_then(|h| step_picks::step_slots(h).iter().find(|s| s.label == *label))
                            .map(|s| (*i, *s)),
                        _ => None,
                    };
                    let on_canvas = matches!(&ws.tool, Tool::RotateAxis(t) if t.editing == Some(TurnField::Turned))
                        || mirror_edited == Some(MirrorField::Items);
                    let editing = on_canvas || slot.is_some_and(|(i, s)| ws.pick_edit.as_ref().is_some_and(|e| e.step == i && e.slot == s));
                    if slot.is_some() {
                        if on_canvas {
                            beating_dot(ui, &p, pos2(rx - 6.0, y + 48.0));
                        }
                        p.text(
                            pos2(rx, y + 18.0),
                            Align2::RIGHT_CENTER,
                            tr(if editing { "Done" } else { "Edit..." }),
                            theme::body(12.5),
                            link_blue(),
                        );
                        let link = Rect::from_min_max(pos2(rx - 50.0, y + 8.0), pos2(rx, y + 28.0));
                        if ui.interact(link, ui.scope_id().with(("chips-edit", n)), Sense::click()).clicked() {
                            slot_click = slot;
                        }
                    } else {
                        let dot = pos2(rx - 6.0, y + 48.0);
                        match rotate_turned.or(mirror_field.map(|f| f != Some(MirrorField::Plane))) {
                            Some(true) => beating_dot(ui, &p, dot),
                            Some(false) => steady_dot(&p, dot),
                            None => {}
                        }
                        if row_clicked(ui, n, Rect::from_min_max(pos2(lx, y), pos2(rx, y + 30.0)), dot) {
                            if mirror_field.is_some() {
                                mirror_row = Some(MirrorField::Items);
                            } else {
                                rotate_row = Some(true);
                            }
                        }
                    }
                    if chips.is_empty() {
                        p.text(pos2(lx, y + 48.0), Align2::LEFT_CENTER, tr(nothing_picked(label)), theme::body(11.5), Tokens::text_dim());
                    }
                    // A chip for each pick; its × lets go of that one.
                    let mut cx = lx;
                    for (k, pick) in chips.iter().enumerate() {
                        let text = ["1 face", "1 edge", "1 body"][step_picks::turned_kind(pick)];
                        let g = p.layout_no_wrap(tr(text).into(), theme::strong(10.5), Tokens::text_strong());
                        if k % CHIPS_A_LINE == 0 {
                            cx = lx;
                        }
                        let top = y + 39.0 + CHIP_LINE * (k / CHIPS_A_LINE) as f32;
                        let chip = Rect::from_min_size(pos2(cx, top), vec2(g.size().x + 27.0, 18.0));
                        cx = chip.right() + 4.0;
                        p.rect_filled(chip, radius(9), if slot.is_none() || editing { Tokens::accent() } else { theme::c(0x4a4848) });
                        p.galley(pos2(chip.left() + 6.0, chip.center().y - g.size().y / 2.0), g, Tokens::text_strong());
                        let xc = pos2(chip.right() - 9.0, chip.center().y);
                        p.circle_filled(xc, 5.0, Color32::from_white_alpha(170));
                        p.text(xc, Align2::CENTER_CENTER, "×", theme::strong(8.0), theme::c(0x4a4848));
                        let off = Rect::from_center_size(xc, vec2(16.0, 16.0));
                        if ui.interact(off, ui.scope_id().with(("chips-clear", n, k)), Sense::click()).clicked() {
                            match slot {
                                Some((i, s)) => turned_drop = Some((i, s, *pick)),
                                None if mirror_field.is_some() => mirror_off = Some(Some(*pick)),
                                None => rotate_off = Some(Some(*pick)),
                            }
                        }
                    }
                }
                Row::Segments(label, sub, icons_, lit, key, values) => {
                    let label_sub = if *key == "result" && !result_sub.is_empty() { result_sub.as_str() } else { sub };
                    p.text(pos2(lx, cy - 6.0), Align2::LEFT_CENTER, tr(label), theme::body(13.0), Tokens::text());
                    p.text(pos2(lx, cy + 8.0), Align2::LEFT_CENTER, tr(label_sub), theme::body(10.0), Tokens::text_dim());
                    let cell = 34.0;
                    let seg = Rect::from_min_max(pos2(rx - cell * icons_.len() as f32, cy - 11.0), pos2(rx, cy + 11.0));
                    p.rect_filled(seg, radius(6), seg_bg());
                    for (k, icon) in icons_.iter().enumerate() {
                        let c = Rect::from_min_size(pos2(seg.left() + cell * k as f32, seg.top()), vec2(cell, seg.height()));
                        if k == *lit {
                            p.rect_filled(c.shrink(2.0), radius(5), seg_on());
                        }
                        // An option the kernel in use can't do is ghosted and says why.
                        let lacking = super::toolbar::option_feature(key, values[k]).is_some_and(super::toolbar::core_lacks);
                        let ink = if lacking { Tokens::text_ghost() } else { Tokens::text_strong() };
                        icons::paint(&p, Rect::from_center_size(c.center(), vec2(15.0, 15.0)), *icon, ink);
                        let resp = ui.interact(c, ui.scope_id().with(("card-seg", *key, k)), Sense::click());
                        let resp = if lacking { resp.on_hover_text(super::toolbar::NEEDS_OCCT) } else { resp };
                        if resp.clicked() && k != *lit && !lacking {
                            change = Some((key, json!(values[k])));
                        }
                    }
                }
                Row::Switch(label, key, on) => {
                    p.text(pos2(lx, cy), Align2::LEFT_CENTER, tr(label), theme::body(13.0), Tokens::text());
                    let track = Rect::from_min_max(pos2(rx - 34.0, cy - 10.0), pos2(rx, cy + 10.0));
                    p.rect_filled(track, radius(10), if *on { Tokens::accent() } else { seg_bg() });
                    let knob = if *on { track.right() - 10.0 } else { track.left() + 10.0 };
                    p.circle_filled(pos2(knob, cy), 8.0, Color32::WHITE);
                    if ui.interact(track, ui.scope_id().with(("card-switch", *key)), Sense::click()).clicked() {
                        if matches!(
                            *key,
                            "keep" | "flip" | "periodic" | "ruled" | "keep_all" | "keep1" | "keep2" | "option" | "tangent_edges" | "copy"
                        ) {
                            change = Some((key, json!(!*on)));
                        } else {
                            pick_hint = Some("Y-shaped blends aren't built yet");
                        }
                    }
                }
                Row::Choice(label, key, _, _) | Row::List(label, key, ..) => {
                    let value: &str = match row {
                        Row::Choice(_, _, v, _) => v,
                        Row::List(_, _, v, _) => v.as_str(),
                        _ => "",
                    };
                    p.text(pos2(lx, cy), Align2::LEFT_CENTER, tr(label), theme::body(13.0), Tokens::text());
                    // As wide as its text ("Auto" short, "G1 - Tangent" long), the text 8 in from the left.
                    let text_w = p.layout_no_wrap(tr(value).to_string(), theme::body(12.0), Tokens::text_strong()).size().x;
                    let w = (text_w + 54.0).clamp(60.0, 170.0);
                    let pill = Rect::from_min_max(pos2(rx - w, cy - 10.0), pos2(rx, cy + 10.0));
                    p.rect_filled(pill, radius(5), pill_grey());
                    p.text(pos2(pill.left() + 8.0, cy), Align2::LEFT_CENTER, tr(value), theme::body(12.0), Tokens::text_strong());
                    let knob = Rect::from_center_size(pos2(pill.right() - 9.5, cy), vec2(14.0, 15.0));
                    p.rect_filled(knob, radius(4), Tokens::accent());
                    icons::paint(
                        &p,
                        Rect::from_center_size(knob.center() - vec2(0.0, 2.5), vec2(7.0, 7.0)),
                        Icon::ChevronUp,
                        Color32::WHITE,
                    );
                    icons::paint(
                        &p,
                        Rect::from_center_size(knob.center() + vec2(0.0, 2.5), vec2(7.0, 7.0)),
                        Icon::ChevronDown,
                        Color32::WHITE,
                    );
                    if ui.interact(pill, ui.scope_id().with(("card-choice", *key)), Sense::click()).clicked() {
                        open_popup = Some((key, pos2(pill.left(), pill.top() - 2.0)));
                        ws.card.list_scroll = -1.0;
                    }
                }
                Row::Number(label, key, kind, value, expr) => {
                    p.text(pos2(lx, cy), Align2::LEFT_CENTER, tr(label), theme::body(13.0), Tokens::text());
                    let field = Rect::from_min_max(pos2(rx - 132.0, cy - 10.0), pos2(rx, cy + 10.0));
                    p.rect_stroke(field, radius(5), Stroke::new(1.0, theme::c(0x4d4a4a)), StrokeKind::Inside);
                    let minus = Rect::from_min_size(field.min, vec2(20.0, field.height()));
                    let plus = Rect::from_min_max(pos2(field.right() - 20.0, field.top()), field.max);
                    p.vline(minus.right(), field.y_range(), Stroke::new(1.0, theme::c(0x4d4a4a)));
                    p.vline(plus.left(), field.y_range(), Stroke::new(1.0, theme::c(0x4d4a4a)));
                    p.text(minus.center(), Align2::CENTER_CENTER, "−", theme::body(13.0), Tokens::text());
                    p.text(plus.center(), Align2::CENTER_CENTER, "+", theme::body(13.0), Tokens::text());
                    let mid = Rect::from_min_max(pos2(minus.right(), field.top()), pos2(plus.left(), field.bottom()));
                    let step = match kind {
                        FieldKind::Length => units.scale(),
                        _ if *key == "curvature" || key.ends_with("_magnitude") => 0.1,
                        _ => 1.0,
                    };
                    if ui.interact(minus, ui.scope_id().with(("card-minus", *key)), Sense::click()).clicked() {
                        change = Some((key, json!(value - step)));
                    }
                    if ui.interact(plus, ui.scope_id().with(("card-plus", *key)), Sense::click()).clicked() {
                        change = Some((key, json!(value + step)));
                    }
                    let typing = matches!(&ws.card.editing, Some((k, ..)) if k == key);
                    if typing {
                        if let Some((_, text, focus)) = &mut ws.card.editing {
                            let id = ui.scope_id().with(("card-edit", *key));
                            let resp = ui.put(mid, egui::TextEdit::singleline(text).id(id).font(theme::body(12.0)).margin(vec2(2.0, 2.0)));
                            if *focus {
                                resp.request_focus();
                                *focus = false;
                            }
                            let (enter, esc) = ui.input(|i| (i.key_pressed(egui::Key::Enter), i.key_pressed(egui::Key::Escape)));
                            if esc {
                                ws.card.editing = None;
                            } else if enter || resp.lost_focus() {
                                // A History step opened on the canvas: Return here finishes the field only, not the
                                // step's tool (it would put the tool's old value back). A running tool's card still
                                // applies and finishes with one Return.
                                if enter && ws.tool.opened_step().is_some() {
                                    ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Enter));
                                }
                                if let Some(v) = super::history::parse_value(*kind, text, units, &ws.session.doc.variables) {
                                    change = Some((key, v));
                                }
                                ws.card.editing = None;
                            }
                        }
                    } else {
                        // Dragging across the value scrubs it a step per 6 points; let go to apply. A click types.
                        let resp = ui.interact(mid, ui.scope_id().with(("card-value", *key)), Sense::click_and_drag());
                        if resp.drag_started() {
                            ws.card.scrub = Some((key, *value, 0.0));
                        }
                        let mut scrubbed = None;
                        if let Some((k, base, dx)) = &mut ws.card.scrub
                            && k == key
                        {
                            *dx += resp.drag_delta().x;
                            let v = *base + (*dx / 6.0).round() as f64 * step;
                            let v = if matches!(kind, FieldKind::Count) { v.max(1.0) } else { v };
                            scrubbed = Some(v);
                            if resp.drag_stopped() {
                                if (v - *base).abs() > 1e-12 {
                                    change = Some((key, json!(v)));
                                }
                                ws.card.scrub = None;
                            }
                        }
                        if resp.hovered() || scrubbed.is_some() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeHorizontal);
                        }
                        let (shown, color) = match (scrubbed, expr) {
                            (Some(v), _) => (show_value(*kind, v, units), Tokens::accent()),
                            (None, Some(e)) => (e.clone(), Tokens::icon_blue()),
                            (None, None) => (show_value(*kind, *value, units), Tokens::text_strong()),
                        };
                        p.text(mid.center(), Align2::CENTER_CENTER, &shown, theme::body(12.0), color);
                        if resp.clicked() {
                            ws.card.editing = Some((key, show_value(*kind, *value, units).trim_end_matches(" mm").to_string(), true));
                        }
                    }
                }
            }
            y += h;
        }
    });
    if let Some(text) = pick_hint {
        ws.toast(text);
    }
    if ws.card.more {
        let rows = [
            ("Show on Tool Start", None, ws.settings.card_on_tool_start),
            ("Show on History Edit", None, ws.settings.card_on_history_edit),
        ];
        let at = pos2(card.right() - 150.0, card.top() + 30.0);
        let (hit, rect) = super::popover::pull_down(ui, "step-card-more", at, 170.0, &rows);
        match hit {
            Some(0) => ws.settings.card_on_tool_start = !ws.settings.card_on_tool_start,
            Some(_) => {
                ws.settings.card_on_history_edit = !ws.settings.card_on_history_edit;
                ws.card.hidden = !ws.settings.card_on_history_edit;
            }
            None => {}
        }
        if hit.is_some()
            || ws.now - ws.popup_opened_at > 0.15
                && ui.input(|i| i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|q| !rect.contains(q)))
        {
            ws.card.more = false;
        }
    }
    // The ⋯ beside a profile row's Done, while the picking lasts.
    if let Some((step, _)) = ws.profile_edit
        && let Some(at) = ws.card.clear_at
    {
        let (hit, rect) = super::popover::pull_down(ui, "step-card-clear", at, 90.0, &[("Clear All", None, false)]);
        if hit.is_some() {
            drop_profile(ws, step, usize::MAX);
        }
        if hit.is_some()
            || ws.now - ws.popup_opened_at > 0.15
                && ui.input(|i| i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|q| !rect.contains(q)))
        {
            ws.card.clear_at = None;
        }
    } else {
        ws.card.clear_at = None;
    }
    if let Some((key, at)) = open_popup {
        ws.card.popup = if ws.card.popup == Some(key) { None } else { Some(key) };
        ws.popup_opened_at = ws.now;
        ws.card_popup_at = at;
    }
    if let Some(key) = ws.card.popup {
        let (current, options): (String, Vec<(String, String, bool)>) = rows
            .iter()
            .find_map(|r| match r {
                Row::Choice(_, k, v, o) if *k == key => {
                    Some(((*v).to_string(), o.iter().map(|(n, v, on)| ((*n).to_string(), (*v).to_string(), *on)).collect()))
                }
                Row::List(_, k, v, o) if *k == key => Some((v.clone(), o.iter().map(|(n, v)| (n.clone(), v.clone(), true)).collect())),
                _ => None,
            })
            .unwrap_or_default();
        let rows: Vec<(&str, Option<Icon>, bool)> = options
            .iter()
            .map(|(name, _, _)| (name.as_str(), None, name == &current || name.split(" (").next() == Some(current.as_str())))
            .collect();
        // A long list (a standard's sizes) shows 14 rows around the current one and scrolls.
        const SHOWN: usize = 14;
        let (hit, rect) = if rows.len() > SHOWN {
            if ws.card.list_scroll < 0.0 {
                let at = rows.iter().position(|r| r.2).unwrap_or(0);
                ws.card.list_scroll = at.saturating_sub(SHOWN / 2).min(rows.len() - SHOWN) as f32;
            }
            let top = ws.card_popup_at - vec2(0.0, 24.0 * SHOWN as f32 / 2.0);
            super::popover::pull_down_scrolled(ui, "step-card-popup", top, 120.0, &rows, SHOWN, &mut ws.card.list_scroll)
        } else {
            let top = ws.card_popup_at - vec2(0.0, 24.0 * options.len() as f32 / 2.0);
            super::popover::pull_down(ui, "step-card-popup", top, 120.0, &rows)
        };
        if let Some(k) = hit {
            ws.card.popup = None;
            if let Some((_, value, true)) = options.get(k) {
                change = Some((key, json!(value)));
            }
        } else if ws.now - ws.popup_opened_at > 0.15
            && ui.input(|i| i.pointer.primary_clicked() && i.pointer.interact_pos().is_some_and(|q| !rect.contains(q)))
        {
            ws.card.popup = None;
        }
    }
    if let Some(i) = profile_click {
        profile_edit(ws, i);
    }
    if let Some(i) = cut_click {
        if ws.cut_edit.as_ref().is_some_and(|(s, _)| *s == i) {
            cut_done(ws, i);
        } else {
            cut_begin(ws, i, false);
        }
    }
    if let Some(i) = edge_click {
        if ws.edge_edit.as_ref().is_some_and(|e| e.step == i) {
            edge_end(ws, true);
        } else {
            edge_begin(ws, i);
        }
    }
    if let Some(i) = cut_clear {
        cut_begin(ws, i, true);
    }
    if let Some((i, k)) = target_off {
        target_drop(ws, i, k);
    }
    if let Some((i, slot, k)) = slot_drop {
        if slot.label == "Axis" && rotate_open(ws, i) {
            rotate_step_axis_off(ws);
        } else if mirror_step_at(ws, i) {
            mirror_step_drop(ws, i, None);
        } else if offset_plane_editing(ws, i).is_some() {
            plane_let_go(ws, i);
        } else if offset_open(ws, i) {
            offset_step_drop(ws, &slot, k);
        } else {
            step_picks::drop_one(ws, i, slot, k);
        }
    }
    if let Some((i, slot, pick)) = turned_drop {
        if mirror_step_at(ws, i) {
            mirror_step_drop(ws, i, Some(pick));
        } else {
            rotate_step_drop(ws, i, slot, pick);
        }
    }
    if let Some((label, k)) = own_drop {
        drop_own(ws, &source, label, k);
    }
    if let (Some(again), Tool::Extrude(t)) = (tool_to, &mut ws.tool) {
        t.picking = Some("to");
        if !again {
            t.to = None;
        }
    }
    if let Some((row, k)) = drop_pick {
        let drop = |list: &mut Vec<shapecraft_doc::Pick>| {
            if k == usize::MAX {
                list.clear();
            } else if k < list.len() {
                list.remove(k);
            }
        };
        if matches!(ws.tool, Tool::OffsetFace(_)) {
            if row == 0 {
                super::offset_face::let_go(ws, k);
            } else {
                pick_opposite(ws, true);
            }
            return;
        }
        let mut tool = std::mem::replace(&mut ws.tool, Tool::Idle);
        let drop_id = |list: &mut Vec<shapecraft_doc::ItemId>, at: usize| {
            if k == usize::MAX {
                list.truncate(at);
            } else if at + k < list.len() {
                list.remove(at + k);
            }
        };
        if let Tool::Boolean(t) = &mut tool {
            match (t.op, row) {
                ("subtract", 0) => drop_id(&mut t.targets, 0),
                ("subtract", _) => drop_id(&mut t.tools, 0),
                ("intersect", 0) if !t.targets.is_empty() => {
                    t.targets.remove(0);
                }
                ("intersect", _) => drop_id(&mut t.targets, 1),
                _ => drop_id(&mut t.targets, 0),
            }
            ws.session.selection = t.targets.iter().chain(&t.tools).map(|b| shapecraft_doc::Pick::Body { body: *b }).collect();
            ws.tool = tool;
            ws.preview = None;
            return;
        }
        if matches!(tool, Tool::CircularPattern(_)) {
            ws.tool = tool;
            circular_drop(ws, row, k);
            return;
        }
        if matches!(tool, Tool::Pattern(_)) {
            ws.tool = tool;
            linear_drop(ws, row, k);
            return;
        }
        match (&mut tool, row) {
            (Tool::Loft(t), 0) => drop(&mut t.profiles),
            (Tool::Loft(t), _) => drop(&mut t.guides),
            (Tool::Sweep(t), 1) => drop(&mut t.path),
            (Tool::Fill(t), 0) => drop(&mut t.profiles),
            (Tool::Fill(t), _) => drop(&mut t.guides),
            _ => {}
        }
        if let Tool::Fill(t) = &mut tool {
            t.refresh(&ws.session);
        }
        ws.session.selection = match &tool {
            Tool::Loft(t) => t.picks(),
            Tool::Sweep(t) => t.picks(),
            Tool::Fill(t) => t.picks(),
            _ => Vec::new(),
        };
        ws.tool = tool;
        ws.preview = None;
    }
    if let Some(kind) = rotate_off {
        rotate_drop(ws, kind);
    }
    if let Some(turned) = rotate_row {
        rotate_row_click(ws, turned);
    }
    if let Some(pick) = mirror_off {
        mirror_drop(ws, pick);
    }
    if let Some(field) = mirror_row {
        mirror_row_click(ws, field);
    }
    if center_click {
        toggle_center_picking(ws);
    }
    if let Some((i, slot)) = slot_click {
        if rotate_open(ws, i) {
            rotate_edit(ws, if slot.label == "Axis" { TurnField::Axis } else { TurnField::Turned });
        } else if let Some(on) = offset_plane_editing(ws, i) {
            plane_edit(ws, !on);
        } else if mirror_step_at(ws, i) {
            mirror_edit(ws, i, if slot.label == "Mirror Plane" { MirrorField::Plane } else { MirrorField::Items });
        } else if offset_open(ws, i) {
            super::offset_face::edit(ws, offset_field(&slot));
        } else if ws.pick_edit.as_ref().is_some_and(|e| e.step == i && e.slot == slot) {
            step_picks::end(ws, true);
        } else if ws.pick_edit.is_none() {
            step_picks::begin(ws, i, slot, serde_json::Map::new());
        }
    }
    if let Some((key, value)) = change {
        apply(ws, source, key, value);
    }
}

/// Has the next click on the model take the running Offset Face's opposite face, or no longer.
fn pick_opposite(ws: &mut Workspace, on: bool) {
    if let Tool::OffsetFace(t) = &mut ws.tool {
        t.picking_opposite = on;
    }
}

/// The × on a running Pattern - Linear card's Bodies (row 0) or Faces (1) chip: that body or face lets go and the
/// other settings stay. The last one stays, as a click on it on the canvas keeps it.
fn linear_drop(ws: &mut Workspace, row: usize, k: usize) {
    let Tool::Pattern(t) = &ws.tool else { return };
    let mut picks: Vec<shapecraft_doc::Pick> = match (&t.faces, row) {
        (Some((body, faces)), 1) => faces.iter().map(|&face| shapecraft_doc::Pick::Face { body: *body, face }).collect(),
        (None, 0) => t.items.iter().map(|&body| shapecraft_doc::Pick::Body { body }).collect(),
        _ => return,
    };
    if picks.len() < 2 || k >= picks.len() {
        return;
    }
    picks.remove(k);
    let mut base = ws.session.fork();
    base.selection = picks;
    let Some(n) = super::tools::PatternTool::from_selection(&base) else { return };
    let n = super::tools::PatternTool { frame: t.frame, dirs: t.dirs, active: t.active, result: t.result, count_field: t.count_field, ..n };
    ws.session.selection = base.selection;
    ws.tool = Tool::Pattern(n);
    ws.preview = None;
}

/// The × on a running Pattern - Circular card's Bodies (row 0), Faces (1) or Axis (2) chip: that body or face, or
/// the axis, lets go and the other settings stay. The last body or face stays, as a click on it on the canvas keeps it.
fn circular_drop(ws: &mut Workspace, row: usize, k: usize) {
    let Tool::CircularPattern(t) = &ws.tool else { return };
    let mut t = t.clone();
    if row >= 2 {
        (t.about, t.turn) = (None, None);
        ws.tool = Tool::CircularPattern(t);
        ws.preview = None;
        return;
    }
    let mut picks: Vec<shapecraft_doc::Pick> = match (&t.faces, row) {
        (Some((body, faces)), 1) => faces.iter().map(|&face| shapecraft_doc::Pick::Face { body: *body, face }).collect(),
        (None, 0) => t.items.iter().map(|&body| shapecraft_doc::Pick::Body { body }).collect(),
        _ => return,
    };
    if picks.len() < 2 || k >= picks.len() {
        return;
    }
    picks.remove(k);
    // An opened step's tool works on the model as it was before the step.
    let mut base = ws.session.fork();
    if let Some((i, _)) = t.step {
        let Some(doc) = ws.model_before_ready(i) else {
            hold_edit(ws, i, HeldEdit::LetGo { row, k });
            return;
        };
        base.doc = doc;
    }
    base.selection = picks.clone();
    let Some(n) = super::tools::CircularPatternTool::from_selection(&base) else { return };
    let mut n = super::tools::CircularPatternTool {
        count: t.count,
        angle: t.angle,
        uniform: t.uniform,
        spacing: t.spacing,
        result: t.result,
        count_field: t.count_field,
        step: t.step,
        ..n
    };
    if let Some(a) = t.about {
        n.set_about(&base, a);
    }
    if t.step.is_none() {
        ws.session.selection = picks;
    }
    ws.tool = Tool::CircularPattern(n);
    ws.preview = None;
}

/// A halo that swells and fades around a steady core at `at`, 0.4 s a beat: the row being picked.
fn beating_dot(ui: &Ui, p: &egui::Painter, at: egui::Pos2) {
    let s = (0.5 - 0.5 * (std::f64::consts::TAU * ui.input(|i| i.time) / 0.4).cos()) as f32;
    p.circle_filled(at, 5.5 + 2.0 * s, Tokens::accent().gamma_multiply(0.15 + 0.3 * s));
    p.circle_filled(at, 2.8, Tokens::accent());
    ui.ctx().request_repaint();
}

/// A ⋯ in its circle: it opens a menu.
fn more_dots(p: &egui::Painter, at: egui::Pos2) {
    p.circle_stroke(at, 6.0, Stroke::new(1.2, link_blue()));
    for dx in [-2.6, 0.0, 2.6] {
        p.circle_filled(at + vec2(dx, 0.0), 0.9, link_blue());
    }
}

/// The dot of a pick row on a running card that clicks are not picking for.
fn steady_dot(p: &egui::Painter, at: egui::Pos2) {
    p.circle_filled(at, 6.5, Tokens::accent().gamma_multiply(0.3));
    p.circle_filled(at, 2.8, Tokens::accent());
}

/// Whether row `n`'s label strip or its dot at `dot` was clicked.
fn row_clicked(ui: &Ui, n: usize, strip: Rect, dot: egui::Pos2) -> bool {
    let label = ui.interact(strip, ui.scope_id().with(("row-pick", n)), Sense::click());
    let dot = ui.interact(Rect::from_center_size(dot, vec2(16.0, 16.0)), ui.scope_id().with(("row-dot", n)), Sense::click());
    label.clicked() || dot.clicked()
}

/// The × on a running Rotate Around Axis card's chips: a To Rotate chip (`Some`) lets go of its pick, the Axis chip
/// (`None`) of the axis. A turn already applied stays as its own step, and what turns is read again where it went.
fn rotate_drop(ws: &mut Workspace, pick: Option<Pick>) {
    if let Some(p) = pick {
        ws.let_go_turned(p);
        return;
    }
    let live = ws.is_live();
    let Tool::RotateAxis(t) = &mut ws.tool else { return };
    if live && !t.take_selection(&ws.session) {
        t.let_go_bodies();
    }
    t.let_go_axis();
    ws.session.selection = t.selection();
    ws.live_step = None;
    ws.predicted = false;
    ws.preview = None;
}

/// The × on a running Mirror card's chips lets go of that pick, or of the plane (`None`), as its badge does.
fn mirror_drop(ws: &mut Workspace, pick: Option<Pick>) {
    let Tool::BodyMirror(t) = &ws.tool else { return };
    let mut t = t.clone();
    t.let_go(pick);
    ws.set_mirror(t);
}

/// A click on a running Mirror card's row has canvas clicks pick for that one only, or for either again when they
/// already do.
fn mirror_row_click(ws: &mut Workspace, field: MirrorField) {
    if let Tool::BodyMirror(t) = &mut ws.tool {
        t.field = (t.field != Some(field)).then_some(field);
    }
}

/// Whether step `i` mirrors bodies and faces.
pub(super) fn mirror_step_at(ws: &Workspace, i: usize) -> bool {
    ws.session.all_steps().get(i).is_some_and(step_picks::mirrors_bodies)
}

/// Whether nothing may change the project now: the History is being rebuilt or a file imported.
fn is_busy(ws: &Workspace) -> bool {
    ws.working.is_some() || ws.importing.is_some()
}

/// Edit... on a field of an opened Mirror step: the model rolls back to before the step and clicks pick for that field.
/// The other field being edited ends as its Done does first; on the one being edited, that is all.
pub(super) fn mirror_edit(ws: &mut Workspace, step: usize, field: MirrorField) {
    if let Tool::BodyMirror(t) = &ws.tool
        && t.edit.is_some()
    {
        let then = (t.field != Some(field)).then_some(field);
        mirror_done(ws, then);
    } else {
        mirror_open(ws, step, MirrorOpen { field, tool: None, off: None });
    }
}

/// Ends the editing of a Mirror step's field, its card staying open: with `apply` the step takes what is picked (it goes
/// on when that can't be mirrored), else it stays as it was.
pub(super) fn mirror_edit_end(ws: &mut Workspace, apply: bool) {
    if apply {
        mirror_done(ws, None);
    } else if !is_busy(ws) {
        mirror_roll_forward(ws);
    }
}

/// Every frame: goes on with what waited for the History, and takes the rollback back once the card is closed, another
/// step's is opened or another tool is up.
fn mirror_tend(ws: &mut Workspace) {
    mirror_go_on(ws);
    if is_busy(ws) || ws.card.mirror_at.is_none() {
        return;
    }
    // An earlier sketch was opened: the rollback is taken back once it's left.
    if ws.session.active_sketch.is_some() {
        mirror_put_away(ws);
        return;
    }
    if !mirror_is_open(ws) {
        mirror_roll_forward(ws);
    }
}

/// Whether a field is being edited as it should: its tool up, its step's card open, the model the one from before the
/// step. Only then may a rollback stay.
fn mirror_is_open(ws: &mut Workspace) -> bool {
    mirror_follow(ws).is_some_and(|at| ws.history.open == Some(at.step)) && ws.edits_mirror_step()
}

/// The rollback for the field being edited, wherever its step is by now. None: the step is gone from there, or the
/// breakpoint was moved.
fn mirror_follow(ws: &mut Workspace) -> Option<step_picks::RolledBack> {
    let mut at = ws.card.mirror_at.take()?;
    let followed = at.follow(ws);
    if followed == step_picks::Followed::Released {
        // The breakpoint stays where it was put.
        ws.history.open = None;
        return None;
    }
    ws.card.mirror_at = Some(at.clone());
    (followed == step_picks::Followed::Holds).then_some(at)
}

/// The tool goes; what it takes to open the field again as it is.
fn mirror_put_away(ws: &mut Workspace) -> Option<MirrorOpen> {
    let Tool::BodyMirror(t) = &ws.tool else { return None };
    t.edit.as_ref()?;
    let open = t.field.map(|field| MirrorOpen { field, tool: Some(t.clone()), off: None });
    ws.tool = Tool::Idle;
    ws.preview = None;
    open
}

/// The model as it was before a field's editing. A breakpoint moved meanwhile stays where it was put.
fn mirror_roll_forward(ws: &mut Workspace) {
    let open = mirror_put_away(ws);
    mirror_follow(ws);
    let Some(at) = ws.card.mirror_at.take() else { return };
    at.restore(ws);
    // The picks going is no change of selection to undo.
    ws.sel_seen = (ws.session.selection.clone(), ws.session.active_sketch, ws.session.revision);
    if ws.working.is_some() || at.holds(ws) {
        ws.card.mirror_next = Some(MirrorNext::Restore(at, open));
    }
}

fn mirror_open(ws: &mut Workspace, step: usize, open: MirrorOpen) {
    // What a rollback not taken back still waits for goes first ([`mirror_go_on`]): the steps aren't where they were.
    if is_busy(ws) || ws.card.mirror_next.is_some() {
        return;
    }
    if let Some(rolling) = step_picks::RollingBack::start(ws, step) {
        ws.card.mirror_next = Some(MirrorNext::Open(rolling, open));
        mirror_go_on(ws);
    }
}

/// A field's Done, `then` editing the other one. What can't be mirrored stays in the field, and says why.
fn mirror_done(ws: &mut Workspace, then: Option<MirrorField>) {
    if is_busy(ws) {
        return;
    }
    let Tool::BodyMirror(t) = &ws.tool else { return };
    let (Some(was), Some(field)) = (&t.edit, t.field) else { return };
    let Some((id, params)) = t.request() else {
        say_once(ws, "Pick at least one".into());
        return;
    };
    let (changes, tool) = (t.changes(was), t.clone());
    if !changes.is_empty()
        && let Err(e) = ws.session.preview(id, &params)
    {
        let why = e.to_string();
        if let Tool::BodyMirror(t) = &mut ws.tool {
            t.refused = Some(why.clone());
        }
        say_once(ws, why);
        return;
    }
    let holds = mirror_follow(ws);
    mirror_roll_forward(ws);
    let Some(at) = holds else { return };
    if changes.is_empty() {
        if let Some(field) = then {
            mirror_open(ws, at.orig, MirrorOpen { field, tool: None, off: None });
        }
        return;
    }
    ws.card.mirror_next = Some(MirrorNext::Write { at, changes, refused: MirrorOpen { field, tool: Some(tool), off: None }, then });
    mirror_go_on(ws);
}

/// A message, in place of the same one still up.
pub(super) fn say_once(ws: &mut Workspace, text: String) {
    ws.toasts.retain(|t| t.text != text);
    ws.toast(text);
}

/// Goes on with a Mirror step's editing as far as the History is rebuilt.
fn mirror_go_on(ws: &mut Workspace) {
    while !is_busy(ws)
        && let Some(next) = ws.card.mirror_next.take()
    {
        match next {
            MirrorNext::Open(rolling, open) => {
                if let Some(at) = rolling.landed(ws) {
                    mirror_put(ws, at, open);
                }
            }
            MirrorNext::Write { at, refused, .. } if at.holds(ws) => mirror_not_restored(ws, at, Some(refused)),
            MirrorNext::Restore(at, open) if at.holds(ws) => mirror_not_restored(ws, at, open),
            MirrorNext::Restore(..) => {}
            MirrorNext::Write { at, changes, refused, then } => mirror_write(ws, at.orig, changes, Some(refused), then),
            MirrorNext::Written(w) => mirror_written(ws, w),
        }
    }
}

/// Taking a rollback back was canceled or failed: the field opens again. Where it can't (its card closed, its step gone
/// from there, another tool up) the breakpoint stays instead, for the user to move. Either way [`mirror_tend`] finds
/// nothing to take back, so it isn't tried again by itself.
fn mirror_not_restored(ws: &mut Workspace, at: step_picks::RolledBack, open: Option<MirrorOpen>) {
    at.not_restored(ws);
    if let Some(open) = open {
        mirror_put(ws, at, open);
        if mirror_is_open(ws) {
            return;
        }
        if mirror_put_away(ws).is_some() {
            ws.session.selection.clear();
        }
        ws.card.mirror_at = None;
    }
    if let Some(h) = ws.session.doc.future.iter().skip(1).find(|h| !h.quiet) {
        let text = format!("The breakpoint was left before {}; drag it down to see the later steps", h.label);
        say_once(ws, text);
    }
}

/// Puts the tool up for a field of the step the model was rolled back for.
fn mirror_put(ws: &mut Workspace, at: step_picks::RolledBack, open: MirrorOpen) {
    let step = at.step;
    ws.card.mirror_at = Some(at);
    let all = ws.session.all_steps();
    // Something else began while it rolled back: the next frame takes it back.
    let Some(e) = all.get(step).and_then(|h| h.entries.first()).filter(|_| matches!(ws.tool, Tool::Idle)) else { return };
    let mut t = open.tool.unwrap_or_else(|| BodyMirrorTool::from_step(&ws.session, &e.params, &e.selection));
    if let Some(pick) = open.off {
        t.let_go(pick);
    }
    t.field = Some(open.field);
    t.revision = ws.session.content_revision;
    ws.session.selection = t.selected();
    ws.preview = None;
    ws.predicted = false;
    ws.options_menu = None;
    ws.tool = Tool::BodyMirror(t);
}

/// Changes a Mirror step. A change it can't take, or a later step can't do with, leaves everything as it was and opens
/// `refused`; else `then` opens.
fn mirror_write(ws: &mut Workspace, step: usize, changes: Map<String, Value>, refused: Option<MirrorOpen>, then: Option<MirrorField>) {
    if is_busy(ws) || ws.card.mirror_next.is_some() {
        return;
    }
    let failing = ws.session.all_steps().iter().map(|h| h.error.is_some()).collect();
    let revision = ws.session.revision;
    let _ = ws.run("edit_step", json!({ "step": step, "params": changes }));
    ws.card.mirror_next = Some(MirrorNext::Written(MirrorWritten { step, changes, revision, failing, refused, then }));
    mirror_go_on(ws);
}

fn mirror_written(ws: &mut Workspace, w: MirrorWritten) {
    let all = ws.session.all_steps();
    let params = all.get(w.step).and_then(|h| h.entries.first()).map(|e| &e.params);
    let is_in = |(k, v): (&String, &Value)| params.is_some_and(|p| p.get(k).unwrap_or(&Value::Null) == v);
    let mut taken = ws.session.revision != w.revision || w.changes.iter().all(is_in);
    // A later step that worked until now and doesn't with the change.
    let broken = all.iter().zip(&w.failing).skip(w.step + 1).find(|(h, failed)| h.error.is_some() && !**failed);
    if let Some((h, _)) = broken.filter(|_| taken) {
        ws.session.take_back_last_step();
        say_once(ws, format!("{} would fail: {}", h.label, h.error.as_deref().unwrap_or_default()));
        taken = false;
    }
    let next = if taken { w.then.map(|field| MirrorOpen { field, tool: None, off: None }) } else { w.refused };
    if let Some(open) = next {
        mirror_open(ws, w.step, open);
    }
}

/// The × on a chip of a Mirror step's card: the step goes on without that pick. The plane's (`None`), the last one's and
/// one the step can't do without open the field with it gone.
fn mirror_step_drop(ws: &mut Workspace, step: usize, pick: Option<Pick>) {
    if ws.edits_mirror_step() {
        mirror_drop(ws, pick);
        return;
    }
    let field = if pick.is_some() { MirrorField::Items } else { MirrorField::Plane };
    let open = MirrorOpen { field, tool: None, off: Some(pick) };
    let all = ws.session.all_steps();
    let Some(e) = all.get(step).and_then(|h| h.entries.first()) else { return };
    let mut left = step_picks::turned(&e.params, &e.selection);
    left.retain(|p| Some(*p) != pick);
    if pick.is_none() || left.is_empty() {
        mirror_open(ws, step, open);
    } else {
        mirror_write(ws, step, BodyMirrorTool::pick_params(&left), Some(open), None);
    }
}

/// Keep Original on a Mirror step's card: at once, or with its Done while a field is edited.
fn mirror_step_keep(ws: &mut Workspace, step: usize, keep: bool) {
    if let Tool::BodyMirror(t) = &ws.tool
        && t.edit.is_some()
    {
        let t = BodyMirrorTool { keep, ..t.clone() };
        ws.set_mirror(t);
    } else {
        mirror_write(ws, step, Map::from_iter([("copy".into(), json!(keep))]), None, None);
    }
}

/// Whether step `i` is a Rotate Around Axis one with its tool up on the canvas.
fn rotate_open(ws: &Workspace, i: usize) -> bool {
    matches!(&ws.tool, Tool::RotateAxis(t) if t.step.is_some_and(|(s, _)| s == i))
}

/// Whether step `i` is an Offset Face one with its tool up on the canvas.
fn offset_open(ws: &Workspace, i: usize) -> bool {
    matches!(&ws.tool, Tool::OffsetFace(t) if t.step.is_some_and(|(s, _)| s == i))
}

/// The × on a chip of an opened Offset Face step's card: that face lets go, or another opposite face is picked.
fn offset_step_drop(ws: &mut Workspace, slot: &Slot, k: usize) {
    if offset_field(slot) == OffsetField::Faces {
        super::offset_face::drop_face(ws, k);
    } else if !matches!(&ws.tool, Tool::OffsetFace(t) if t.editing == Some(OffsetField::Opposite)) {
        super::offset_face::edit(ws, OffsetField::Opposite);
    }
}

/// The field of an Offset Face step its card's `slot` picks.
fn offset_field(slot: &Slot) -> OffsetField {
    if slot.held == step_picks::Held::Opposite { OffsetField::Opposite } else { OffsetField::Faces }
}

/// Edit... on a field of an opened Rotate Around Axis step: canvas clicks pick for it, the tool staying up; on the one
/// being edited (its Done), that ends.
pub(super) fn rotate_edit(ws: &mut Workspace, field: TurnField) {
    let Tool::RotateAxis(t) = &ws.tool else { return };
    if t.step.is_none() {
        return;
    }
    let was = t.editing;
    if was.is_some() {
        rotate_edit_end(ws);
    }
    if was != Some(field)
        && let Tool::RotateAxis(t) = &mut ws.tool
    {
        t.editing = Some(field);
        ws.session.selection.clear();
    }
}

/// The editing of an opened Rotate Around Axis step's field ends, the step staying open. With nothing picked for it, the
/// step's own picks come back; so they do when it can't turn those picked.
pub(super) fn rotate_edit_end(ws: &mut Workspace) {
    ws.card.rotate_wait = None;
    let Tool::RotateAxis(t) = &mut ws.tool else { return };
    t.editing = None;
    if (!t.has_picks() || t.axis.is_none() || ws.card.rotate_asked.is_some())
        && let Some((i, _)) = t.step
    {
        rotate_refresh(ws, i);
    }
}

/// The × on a To Rotate chip of a Rotate Around Axis step's card: the step goes on without that pick. The last one gone,
/// what turns is picked again.
pub(super) fn rotate_step_drop(ws: &mut Workspace, i: usize, slot: Slot, pick: Pick) {
    if rotate_open(ws, i) {
        let (Some(before), Tool::RotateAxis(t)) = (ws.card.tool_before.as_ref(), &mut ws.tool) else { return };
        t.picks.retain(|(p, _)| *p != pick);
        t.gone.retain(|p| *p != pick);
        t.measure(before);
        if !t.has_picks() {
            t.editing = Some(TurnField::Turned);
            ws.session.selection.clear();
        }
        ws.card.rotate_wait = None;
        ws.preview = None;
        return;
    }
    let list = match ws.pick_edit.as_ref().filter(|ed| ed.step == i && ed.slot == slot) {
        Some(ed) => ed.picks.clone(),
        None => ws.session.all_steps().get(i).map(|h| step_picks::picks(h, &slot)).unwrap_or_default(),
    };
    if let Some(k) = list.iter().position(|p| *p == pick) {
        step_picks::drop_one(ws, i, slot, k);
    }
}

/// The × on the Axis chip of an opened Rotate Around Axis step: its axis lets go and another is picked. The step stays as
/// it is until then.
fn rotate_step_axis_off(ws: &mut Workspace) {
    let Tool::RotateAxis(t) = &mut ws.tool else { return };
    t.let_go_axis();
    t.editing = Some(TurnField::Axis);
    ws.session.selection.clear();
    ws.card.rotate_wait = None;
    ws.preview = None;
}

/// A click on a running Rotate Around Axis card's To Rotate row (`turned`) has canvas clicks pick what turns only,
/// or stops that when they already do; one on its Axis row stops it.
fn rotate_row_click(ws: &mut Workspace, turned: bool) {
    if let Tool::RotateAxis(t) = &mut ws.tool {
        t.picking_turned = turned && !t.picking_turned;
    }
}

fn apply(ws: &mut Workspace, source: Source, key: &'static str, value: Value) {
    // An Extrude step's Extent or Start changed while its target is being picked: the pick ends unapplied, the
    // change goes on.
    if let Source::Step(i) = source
        && matches!(key, "extent" | "start")
        && ws.session.all_steps().get(i).is_some_and(|h| h.kind == "extrude")
        && let Some(orig) = ws.pick_edit.as_ref().filter(|ed| ed.step == i).map(|ed| ed.orig)
    {
        step_picks::end(ws, false);
        apply(ws, Source::Step(orig), key, value);
        return;
    }
    if let Source::Step(i) = source
        && key == "copy"
        && mirror_step_at(ws, i)
    {
        mirror_step_keep(ws, i, value.as_bool() == Some(true));
        return;
    }
    match source {
        Source::Primitive(t) => {
            let mut t = *t;
            let v = value.as_f64().filter(|v| v.is_finite());
            match (key, v) {
                ("length", Some(v)) => t.length = v.abs().max(0.01),
                ("width", Some(v)) => t.width = v.abs().max(0.01),
                ("height", Some(v)) if v.abs() > 1e-9 => t.height = v,
                ("diameter", Some(v)) => t.diameter = v.abs().max(0.01),
                ("top", Some(v)) => t.top = v.max(0.0),
                ("result", _) => {
                    t.result = PRIMITIVE_RESULTS.iter().find(|r| Some(r.1) == value.as_str()).map_or("new", |r| r.1);
                }
                _ => return,
            }
            ws.preview = None;
            if let Some((id, params)) = t.request()
                && ws.run_live(id, params.clone(), false)
            {
                t.applied = Some(params);
                ws.tool = Tool::Primitive(t);
            }
        }
        Source::Options => {
            let on = value.as_bool() == Some(true);
            if let Tool::Pattern(t) = &mut ws.tool {
                match (dir_key(key), value.as_str(), value.as_f64()) {
                    // As the Distance Type pill does: the distance shown stays, what it spans changes.
                    (("distance_type", Some(k)), Some(v), _) => {
                        t.dirs[k].total = v == "total";
                        ws.pattern_total = v == "total";
                    }
                    (("distance", Some(k)), _, Some(v)) if v.is_finite() => t.dirs[k].distance = v,
                    (("count", Some(k)), _, Some(v)) => {
                        if let Err(why) = super::tools::pattern_dir_count(v).and_then(|n| t.set_count(k, n)) {
                            ws.toast(why);
                        }
                    }
                    (("result", None), Some(v), _) => {
                        if let Some(r) = RESULTS.iter().find(|r| **r == v) {
                            t.result = r;
                        }
                    }
                    _ => {}
                }
                ws.preview = None;
            } else if matches!(ws.tool, Tool::CircularPattern(_)) {
                let pick = |ws: &mut Workspace, badge, i| ws.badge_pick(badge, i);
                match (key, value.as_str(), value.as_f64()) {
                    ("spacing", Some(v), _) => pick(ws, super::badges::Badge::Definition, usize::from(v == "spacing")),
                    ("orientation", Some(v), _) => pick(ws, super::badges::Badge::Orientation, usize::from(v == "rotated")),
                    ("result", Some(v), _) => {
                        if let (Some(r), Tool::CircularPattern(t)) = (RESULTS.iter().find(|r| **r == v), &mut ws.tool) {
                            t.result = r;
                        }
                    }
                    ("angle", _, Some(v)) if v.is_finite() => {
                        if let Tool::CircularPattern(t) = &mut ws.tool {
                            t.angle = v;
                        }
                    }
                    ("count", _, Some(v)) => {
                        if let (Ok(n), Tool::CircularPattern(t)) = (super::tools::pattern_count(v), &mut ws.tool) {
                            t.count = n;
                        }
                    }
                    _ => {}
                }
                ws.preview = None;
            } else if let Tool::Boolean(t) = &mut ws.tool {
                t.keep = match key {
                    "keep_all" if on => 3,
                    "keep_all" => 0,
                    "keep1" => (t.keep & !1) | u8::from(on),
                    "keep2" => (t.keep & !2) | if on { 2 } else { 0 },
                    _ => t.keep,
                };
                ws.preview = None;
            } else if let Tool::RotateAxis(t) = &mut ws.tool {
                match (key, value.as_f64()) {
                    // As an angle typed on the canvas: the turn applies at once, live, and stays up for more.
                    ("angle", Some(v)) if v.is_finite() => {
                        t.angle = v;
                        ws.numeric = None;
                        ws.commit_tool();
                    }
                    // As the Copy pill.
                    ("copy", _) => {
                        t.copy = on;
                        ws.copy_note(on);
                        if ws.is_live() {
                            ws.commit_tool();
                        }
                    }
                    _ => {}
                }
            } else if let Tool::OffsetFace(t) = &ws.tool {
                match (key, value.as_str(), value.as_f64()) {
                    // As a distance typed on the canvas: a refused one leaves the old one.
                    ("distance", _, Some(v)) if v.is_finite() => {
                        let (was, live, revision) = (t.distance, ws.is_live(), ws.session.revision);
                        let mut t = t.clone();
                        t.set_shown(t.kind(), v);
                        let asked = live || t.distance.abs() > 1e-9;
                        ws.tool = Tool::OffsetFace(t);
                        ws.numeric = None;
                        ws.commit_tool();
                        if asked
                            && ws.working.is_none()
                            && ws.session.revision == revision
                            && let Tool::OffsetFace(t) = &mut ws.tool
                        {
                            t.distance = was;
                        }
                    }
                    // As the type pill.
                    ("distance_type", Some(v), _) => {
                        if let Some(kind) = OffsetKind::from_param(v) {
                            super::offset_face::set_kind(ws, kind);
                        }
                    }
                    _ => {}
                }
            } else if key == "option"
                && options_card(ws).is_some_and(|(_, rows)| rows.iter().any(|r| matches!(r, Row::Switch(_, "option", now) if *now != on)))
            {
                ws.ui_action(super::toolbar::UiAction::ToolOption);
            }
        }
        Source::Feature(_) => {
            let result = RESULTS.iter().find(|r| Some(**r) == value.as_str()).copied().unwrap_or("new");
            match &mut ws.tool {
                Tool::Loft(t) if key == "result" => t.result = result,
                Tool::Sweep(t) if key == "result" => t.result = result,
                Tool::Fill(t) if key == "result" => t.result = result,
                // Periodic and Ruled leave no room for each other, nor for tangents.
                Tool::Loft(t) => {
                    let on = value.as_bool() == Some(true);
                    if on && key == "ruled" {
                        t.set.clear();
                    } else if on && key == "periodic" {
                        t.set.retain(|k, _| !matches!(k.as_str(), "ruled" | "start_continuity" | "end_continuity"));
                    } else if key.ends_with("_continuity") && value.as_str() != Some("none") {
                        t.set.retain(|k, _| !matches!(k.as_str(), "ruled" | "periodic"));
                    }
                    t.set.insert(key.into(), value);
                }
                Tool::Sweep(t) => {
                    t.set.insert(key.into(), value);
                }
                _ => {}
            }
            ws.preview = None;
        }
        Source::Shell(t) => {
            let mut t = *t;
            match key {
                "corners" => {
                    t.round = value.as_str() == Some("round");
                    ws.variants.insert("Shell Corner Type".into(), usize::from(t.round));
                }
                "thickness" => t.thickness = value.as_f64().unwrap_or(t.thickness).max(0.0),
                _ => return,
            }
            ws.preview = None;
            let (id, params) = t.request(t.thickness);
            ws.tool = Tool::Shell(t.clone());
            if t.thickness > 1e-9 {
                let _ = ws.run_live(id, params, false);
            }
        }
        Source::Split { keep, .. } => {
            if key == "keep" && value.as_bool() != Some(keep) {
                ws.ui_action(super::toolbar::UiAction::ToolOption);
            }
        }
        Source::Fillet(t) => {
            let mut t = *t;
            match key {
                "mode" => {
                    t.chordal = value.as_str() == Some("chordal");
                    ws.variants.insert("Fillet Size Type".into(), usize::from(t.chordal));
                }
                "corner" => {
                    t.setback = value.as_str() == Some("setback");
                    ws.variants.insert("Fillet Corner".into(), usize::from(t.setback));
                }
                "continuity" => {
                    t.g2 = value.as_str() == Some("g2");
                    ws.variants.insert("Fillet Continuity".into(), usize::from(t.g2));
                }
                "radius" => t.radius = value.as_f64().unwrap_or(t.radius).max(0.0),
                "type" => {
                    let two = value.as_str() == Some("two");
                    t.two = if two { t.two.clone().or_else(|| t.two_distance(t.radius)) } else { None };
                }
                "distance2" => {
                    if let (Some(d), Some(v)) = (t.two.as_mut(), value.as_f64()) {
                        d.d2 = v.max(0.0);
                    }
                }
                "curvature" => t.curvature = value.as_f64().unwrap_or(t.curvature).clamp(-1.0, 1.0),
                "tangent_edges" => t.tangent = value.as_bool().unwrap_or(t.tangent),
                _ => return,
            }
            ws.preview = None;
            ws.tool = Tool::Fillet(t.clone());
            if t.radius > 1e-9 {
                ws.apply_fillet(&t);
            }
        }
        Source::Thread(t) => {
            let mut t = *t;
            match key {
                "extent" => t.custom = value.as_str() == Some("custom"),
                "length" => t.length = value.as_f64().unwrap_or(t.length).clamp(0.01, (t.face.hi - t.face.lo).max(0.01)),
                "flip" => t.flip = value.as_bool().unwrap_or(!t.flip),
                "standard" => {
                    if let Some(st) = value.as_str().and_then(Standard::from_key) {
                        t.set_standard(st);
                        ws.variants.insert("Thread Standard".into(), Standard::ALL.iter().position(|s| *s == st).unwrap_or(0));
                    }
                }
                "size" => t.set_size(value.as_str().unwrap_or_default()),
                "pitch" => t.pitch = value.as_str().and_then(|v| v.parse().ok()).unwrap_or(t.pitch),
                "hand" => t.left = value.as_str() == Some("left"),
                "manufacturing" => {
                    t.machining = value.as_str() == Some("machining");
                    t.class = None;
                    // The 90° profiles are for printing: machining starts on the standard they're sized like.
                    if t.machining && t.standard.custom() {
                        t.set_standard(if t.standard == Standard::Custom90In { Standard::Ansi } else { Standard::Iso });
                    }
                }
                "class" => t.class = value.as_str().map(str::to_string),
                "fit" | "clearance" => {
                    let c = value.as_f64().or_else(|| value.as_str().and_then(|v| v.parse().ok())).unwrap_or(t.clearance);
                    t.clearance = (c.max(0.0) * 1000.0).round() / 1000.0;
                    ws.variants.insert("Thread Clearance".into(), (t.clearance * 1000.0).round() as usize);
                }
                _ => return,
            }
            ws.apply_thread(t);
        }
        Source::Tool(t) => {
            let mut t = *t;
            let draft = t.draft;
            match key {
                "sides" => {
                    t.symmetric = value.as_str() == Some("symmetric");
                    t.two = (value.as_str() == Some("two")).then(|| t.two.unwrap_or_else(|| t.distance.abs().max(1.0)));
                }
                "distance2" => t.two = value.as_f64().map(|d| d.abs().clamp(0.01, 1e6)).or(t.two),
                "extent" => {
                    t.through_all = value.as_str() == Some("through_all");
                    // To Object waits for the face or plane to be clicked.
                    t.picking = (value.as_str() == Some("to_object")).then_some("to");
                    t.to = None;
                }
                "start" => {
                    t.start_offset = (value.as_str() == Some("offset")).then_some(t.start_offset.unwrap_or(0.0));
                    t.start_plane = None;
                    if value.as_str() == Some("plane") {
                        t.picking = Some("start");
                    }
                }
                "start_offset" => t.start_offset = value.as_f64(),
                "result" => t.result = RESULTS.iter().find(|r| Some(**r) == value.as_str()).copied().unwrap_or("auto"),
                "distance" => t.distance = value.as_f64().unwrap_or(t.distance),
                "draft" => t.draft = value.as_f64().unwrap_or(t.draft).clamp(-DRAFT_MAX, DRAFT_MAX),
                _ => {}
            }
            if t.through_all && t.distance.abs() < 1e-9 {
                t.distance = -1.0;
            }
            t.through_len = if t.through_all { t.reach_through(&ws.session) } else { None };
            ws.tool = Tool::Extrude(t.clone());
            if t.distance.abs() > 1e-9
                && t.picking.is_none()
                && !ws.apply_extrude(&t)
                && key == "draft"
                && let Tool::Extrude(t) = &mut ws.tool
            {
                // The part stayed at the last draft that worked, and so does the handle.
                t.draft = draft;
            }
        }
        // To Object and From Plane wait for what to be picked, then set both.
        Source::Step(i) if matches!(value.as_str(), Some("to_object" | "plane")) => {
            let want = if value.as_str() == Some("plane") { "start_plane" } else { "to" };
            let mut extra = serde_json::Map::new();
            if want == "to" {
                extra.insert("extent".into(), value);
            } else {
                // From Plane takes the place of an Offset start.
                extra.insert("start_offset".into(), Value::Null);
            }
            if let Some(slot) = step_picks::slots("extrude").iter().find(|s| s.key == want) {
                step_picks::begin(ws, i, *slot, extra);
            }
        }
        Source::Step(i) if ws.session.all_steps().get(i).is_some_and(|s| s.kind == "thread") => {
            let Some(t) = step_thread(ws, i) else { return };
            let mut params = serde_json::Map::new();
            match key {
                "standard" => {
                    if let Some(st) = value.as_str().and_then(Standard::from_key) {
                        let major = t.standard.size(&t.size).map_or(10.0, |s| s.major);
                        let size = st.nearest(major);
                        params.insert("standard".into(), json!(st.key()));
                        params.insert("pitch".into(), json!(size.default_pitch()));
                        params.insert("size".into(), json!(size.name));
                    }
                }
                "size" => {
                    if let Some(size) = value.as_str().and_then(|n| t.standard.size(n)) {
                        params.insert("pitch".into(), json!(size.default_pitch()));
                        params.insert("size".into(), json!(size.name));
                    }
                }
                "pitch" => {
                    params.insert("pitch".into(), json!(value.as_str().and_then(|v| v.parse::<f64>().ok()).unwrap_or(t.pitch)));
                }
                "fit" | "clearance" => {
                    let c = value.as_f64().or_else(|| value.as_str().and_then(|v| v.parse().ok())).unwrap_or(t.clearance);
                    params.insert("clearance".into(), json!((c.max(0.0) * 1000.0).round() / 1000.0));
                }
                "extent" if value.as_str() == Some("custom") && t.length <= 0.0 => {
                    params.insert("extent".into(), value);
                }
                _ => {
                    params.insert(key.into(), value);
                }
            }
            let _ = ws.run("edit_step", json!({ "step": i, "params": params }));
        }
        // A linear pattern step keeps each direction's distance as its card shows it: Distance Type changes what that
        // distance spans, and a new Quantity on Total sits in the same span.
        Source::Step(i) if let Some(p) = step_linear(ws, i) => {
            let Some(stored) = ws.session.all_steps().get(i).and_then(|h| h.entries.first()).map(|e| e.params.clone()) else { return };
            let params = match (dir_key(key), p.off_axis) {
                (("result", None), _) => match RESULTS.iter().find(|r| Some(**r) == value.as_str()) {
                    Some(r) => serde_json::Map::from_iter([(key.to_string(), json!(r))]),
                    None => return,
                },
                // A direction off the world axes stays the step's only one, kept as the gap between neighbours.
                ((field, Some(0)), Some(_)) => {
                    let d = p.dirs[0];
                    let mut params = serde_json::Map::new();
                    match field {
                        "distance_type" => {
                            let total = value.as_str() == Some("total");
                            params.insert("spacing".into(), json!(LinearDir { total, ..d }.gap()));
                            params.insert(field.into(), json!(if total { "total" } else { "spacing" }));
                        }
                        "distance" => match value.as_f64().filter(|v| v.is_finite() && v.abs() > 1e-9) {
                            Some(distance) => {
                                params.insert("spacing".into(), json!(LinearDir { distance, ..d }.gap()));
                            }
                            None => return,
                        },
                        "count" => match value.as_f64().map(super::tools::pattern_count) {
                            Some(Ok(count)) => {
                                // Total keeps its span, so the gap changes; a Spacing gap stays as the step has it.
                                if d.total {
                                    params.insert("spacing".into(), json!(LinearDir { count, ..d }.gap()));
                                }
                                params.insert(field.into(), json!(count));
                            }
                            Some(Err(why)) => {
                                ws.toast(why);
                                return;
                            }
                            None => return,
                        },
                        _ => return,
                    }
                    params
                }
                ((field, Some(k)), None) => {
                    let mut directions = p.directions();
                    let Some(Value::Object(e)) = directions.get_mut(k) else { return };
                    match field {
                        "distance_type" if value.as_str() == Some("total") => {
                            e.insert(field.into(), value);
                        }
                        "distance_type" => {
                            e.remove(field);
                        }
                        "distance" => match value.as_f64().filter(|v| v.is_finite()) {
                            Some(v) => {
                                e.insert(field.into(), json!(v));
                            }
                            None => return,
                        },
                        "count" => match value.as_f64().map(super::tools::pattern_dir_count) {
                            Some(Ok(c)) => {
                                e.insert(field.into(), json!(c));
                            }
                            Some(Err(why)) => {
                                ws.toast(why);
                                return;
                            }
                            None => return,
                        },
                        _ => return,
                    }
                    p.directions_edit(&stored, directions)
                }
                _ => return,
            };
            if ws.run("edit_step", json!({ "step": i, "params": params })).is_some() {
                // The step's tool on the canvas takes the new settings, so Return there keeps them.
                linear_refresh(ws, i);
            }
        }
        // A circular pattern step keeps the whole spread: Angle Type changes how it shows, and a Spacing angle is
        // stored as the spread it makes.
        Source::Step(i) if ws.session.all_steps().get(i).is_some_and(|s| s.kind == "pattern_circular") => {
            let Some(p) = step_circular(ws, i) else { return };
            let mut params = serde_json::Map::new();
            let value = match key {
                "spacing" => json!(value.as_str() == Some("spacing")),
                "angle" => match value.as_f64().filter(|v| v.is_finite()) {
                    Some(v) if p.spacing => json!(super::tools::spacing_total(v, p.count)),
                    Some(v) => json!(v.clamp(-360.0, 360.0)),
                    None => return,
                },
                // With Spacing on, the copies stay as far apart as they were, as on the canvas: the spread changes.
                "count" => match value.as_f64().map(super::tools::pattern_count) {
                    Some(Ok(n)) => {
                        if p.spacing {
                            let step = super::tools::spacing_step(p.total, p.count);
                            params.insert("angle".into(), json!(super::tools::spacing_total(step, n)));
                        }
                        json!(n)
                    }
                    Some(Err(why)) => {
                        ws.toast(why);
                        return;
                    }
                    None => return,
                },
                _ => value,
            };
            params.insert(key.into(), value);
            if ws.run("edit_step", json!({ "step": i, "params": params })).is_some() {
                // The step's tool on the canvas takes the new settings, so Return there keeps them.
                circular_refresh(ws, i);
            }
        }
        // An Offset Face step's Distance Type, as the pill on its line; its tool is up unless its picks are edited.
        Source::Step(i) if key == "distance_type" && ws.session.all_steps().get(i).is_some_and(|s| s.kind == "offset_face") => {
            step_picks::end(ws, true);
            step_tool(ws);
            if let Some(kind) = value.as_str().and_then(OffsetKind::from_param) {
                super::offset_face::set_kind(ws, kind);
            }
        }
        // A chamfer step's Type: Two-Distance starts its second distance at the first; Equal Distance drops it.
        Source::Step(i) if key == "type" => {
            ws.card.held_edit = None;
            let all = ws.session.all_steps();
            let Some(e) = all.get(i).and_then(|h| h.entries.first()) else { return };
            let d1 = e.params.get("distance").and_then(Value::as_f64).unwrap_or(1.0);
            let face = e.params.get("face").cloned();
            let mut params = serde_json::Map::new();
            if value.as_str() == Some("two") {
                params.insert("distance2".into(), json!(d1));
                // The face the first distance runs along: the edge's first face on the model before the step.
                if face.is_none()
                    && let (Some(body), Some(edge)) = (
                        e.params.get("body").and_then(Value::as_u64),
                        e.params.get("edges").and_then(Value::as_array).and_then(|l| l.first()).and_then(Value::as_u64),
                    )
                {
                    let doc = ws.model_before_ready(i);
                    // Still being made: without the face the two distances could end up on the wrong sides.
                    if doc.is_none() && !ws.model_before_failed(i) {
                        hold_edit(ws, i, HeldEdit::TwoDistance);
                        return;
                    }
                    if let Some(b) = doc.as_ref().and_then(|d| d.body(shapecraft_doc::ItemId(body)))
                        && let Some(k) = b.mesh.edge_ids.iter().position(|x| *x as u64 == edge)
                        && let Some(f) = b.mesh.edge_faces.get(k).map(|f| f[0]).filter(|f| *f != u32::MAX)
                    {
                        params.insert("face".into(), json!(f));
                    }
                }
            } else {
                params.insert("distance2".into(), Value::Null);
                params.insert("face".into(), Value::Null);
            }
            let _ = ws.run("edit_step", json!({ "step": i, "params": params }));
        }
        Source::Step(i) => {
            let mut params = serde_json::Map::new();
            // Start ▸ From Profile takes the offset out; Offset starts it at 0.
            let value = match key {
                "start" if value.as_str() == Some("offset") => json!(0.0),
                "start" => Value::Null,
                "curvature" => json!(value.as_f64().unwrap_or(0.0).clamp(-1.0, 1.0)),
                _ => value,
            };
            if key == "start" {
                params.insert("start_plane".into(), Value::Null);
            }
            // Two-Sided starts its other side as long as the first; the other Sides drop it.
            if key == "sides" {
                let all = ws.session.all_steps();
                let first = all.get(i).and_then(|h| h.entries.first()).and_then(|e| e.params.get("distance")).and_then(Value::as_f64);
                let d2 = (value.as_str() == Some("two")).then(|| json!(first.unwrap_or(1.0).abs().max(1.0)));
                params.insert("distance2".into(), d2.unwrap_or(Value::Null));
            }
            // Periodic and Ruled lofts have no tangent ends, nor each other.
            let not_with: &[&str] = match key {
                "ruled" if value.as_bool() == Some(true) => &["periodic", "start_continuity", "end_continuity", "guides"],
                "periodic" if value.as_bool() == Some(true) => &["ruled", "start_continuity", "end_continuity", "guides"],
                "start_continuity" | "end_continuity" if value.as_str() != Some("none") => &["ruled", "periodic"],
                _ => &[],
            };
            for k in not_with {
                params.insert((*k).into(), Value::Null);
            }
            params.insert(if key == "start" { "start_offset" } else { key }.into(), value);
            let _ = ws.run("edit_step", json!({ "step": i, "params": params }));
        }
    }
}

/// Profile ▸ Edit... on a step: start picking its sketch's regions (the ones it uses picked), or with Done, rebuild
/// the step from the regions picked.
/// A failing step's "Fix…": a step built from sketch regions picks them again in the view (the ones still there
/// stay picked; Done in its card applies), anything else says what to do.
pub(super) fn fix(ws: &mut Workspace, step: usize) {
    // Already open: Cancel still goes back to how it was when it opened.
    if ws.history.open != Some(step) || ws.history.open_depth.is_none_or(|(s, _)| s != step) {
        ws.history.open = Some(step);
        ws.history.open_depth = Some((step, ws.session.undo_depth()));
    }
    ws.card.hidden = false;
    ws.card.editing = None;
    ws.profile_edit = None;
    let all = ws.session.all_steps();
    let sketch = all.get(step).and_then(|h| h.entries.first()).and_then(|e| e.params.get("sketch")).and_then(Value::as_u64);
    match sketch.map(shapecraft_doc::ItemId) {
        Some(id) if ws.session.doc.sketch(id).is_some() => {
            profile_edit(ws, step);
            ws.toast("Pick the profile again, then Done");
        }
        Some(_) => ws.toast("The sketch this step was built on is gone: recreate it or edit the step"),
        None => ws.toast("Edit this step's settings, or recreate what it was built on"),
    }
}

/// The bodies a step's cut works on: the ones it names, else the ones the step changed (read off the models kept
/// after each step, so nothing is rebuilt to ask).
fn cut_list(ws: &Workspace, step: usize) -> Option<Vec<shapecraft_doc::ItemId>> {
    let named = ws.session.doc.history.get(step)?.entries.first()?.params.get("from").and_then(Value::as_array);
    if let Some(named) = named {
        return Some(named.iter().filter_map(|v| v.as_u64().map(shapecraft_doc::ItemId)).collect());
    }
    let revision = ws.session.revision;
    if let Some((r, s, list)) = ws.cut_found.borrow().as_ref()
        && *r == revision
        && *s == step
    {
        return Some(list.clone());
    }
    let list = ws.session.touches_kept()?.get(step)?.clone();
    *ws.cut_found.borrow_mut() = Some((revision, step, list.clone()));
    Some(list)
}

/// Subtract From ▸ Edit... (or its ×, which starts from nothing): the view picks the bodies, a click on one
/// toggles it, and Done applies them to the step.
fn cut_begin(ws: &mut Workspace, step: usize, empty: bool) {
    let list = if empty { Vec::new() } else { cut_list(ws, step).unwrap_or_default() };
    ws.session.selection = list.iter().map(|&body| shapecraft_doc::Pick::Body { body }).collect();
    ws.cut_edit = Some((step, list));
    ws.toast("Click the bodies in the view, then Done");
}

/// The × on one body's chip: the step goes on without that body. The last one can't go (a step needs one): the
/// picking starts over instead.
fn target_drop(ws: &mut Workspace, step: usize, k: usize) {
    let Some(mut list) = cut_list(ws, step).filter(|l| k < l.len()) else { return };
    list.remove(k);
    if list.is_empty() {
        cut_begin(ws, step, true);
        return;
    }
    let ids: Vec<u64> = list.iter().map(|b| b.0).collect();
    let _ = ws.run("edit_step", json!({ "step": step, "params": { "from": ids } }));
}

fn cut_done(ws: &mut Workspace, step: usize) {
    let Some((s, list)) = ws.cut_edit.take() else { return };
    if s != step {
        return;
    }
    if list.is_empty() {
        ws.cut_edit = Some((s, list));
        ws.toast("Pick at least one body");
        return;
    }
    ws.session.selection.clear();
    let ids: Vec<u64> = list.iter().map(|b| b.0).collect();
    let _ = ws.run("edit_step", json!({ "step": step, "params": { "from": ids } }));
}

/// A fillet's or chamfer's Edge ▸ Edit... (#89): the model rolls back to just before the step, showing the body as
/// the step found it, with the step's edges picked. A click on an edge of that body adds it or lets it go, and Done
/// rebuilds the step with them; Escape (or closing the card) puts everything back as it was.
#[derive(Clone, Debug)]
pub(crate) struct EdgeEdit {
    /// The step's place in the list while rolled back (the open card's).
    pub(crate) step: usize,
    /// Its place before, and the undo depth the rollback left (so it's taken back exactly).
    orig: usize,
    depth: usize,
    /// Where a breakpoint was before (counting steps without it), to put it back if the rollback can't be undone.
    held: Option<usize>,
    pub(crate) body: shapecraft_doc::ItemId,
    pub(crate) edges: Vec<u32>,
}

pub(super) fn edge_begin(ws: &mut Workspace, step: usize) {
    let all = ws.session.all_steps();
    let Some(e) = all.get(step).and_then(|h| h.entries.first()) else { return };
    let Some(body) = e.params.get("body").and_then(Value::as_u64).map(shapecraft_doc::ItemId) else {
        ws.toast("This step rounds a whole body: pick its edges again by filleting anew");
        return;
    };
    let edges: Vec<u32> = e
        .params
        .get("edges")
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(|v| v.as_u64().map(|n| n as u32)).collect())
        .unwrap_or_default();
    let held = all.iter().position(|h| h.kind == BREAKPOINT);
    let plain = step - usize::from(held.is_some_and(|b| b < step));
    if ws.run("set_breakpoint", json!({ "before": plain })).is_none() {
        return;
    }
    let rolled = plain + 1;
    ws.history.open = Some(rolled);
    if let Some(d) = ws.history.open_depth.as_mut() {
        d.0 = rolled;
    }
    ws.history.editing = None;
    ws.profile_edit = None;
    ws.cut_edit = None;
    ws.session.selection = edges.iter().map(|&edge| shapecraft_doc::Pick::Edge { body, edge }).collect();
    ws.edge_edit = Some(EdgeEdit { step: rolled, orig: step, depth: ws.session.undo_depth(), held, body, edges });
    ws.toast("Click edges to add or remove them, then Done");
}

/// Ends picking a step's edges: with `apply`, the step is rebuilt with the picked ones (none picked keeps picking).
pub(super) fn edge_end(ws: &mut Workspace, apply: bool) {
    let Some(ed) = ws.edge_edit.take() else { return };
    if apply && ed.edges.is_empty() {
        ws.edge_edit = Some(ed);
        ws.toast("Pick at least one edge");
        return;
    }
    // Back to the model as it was: the rollback taken back exactly, or the breakpoint put back where it was.
    if !(ws.session.undo_depth() == ed.depth && ws.session.drop_last_step()) {
        let _ = ws.run("set_breakpoint", ed.held.map_or(json!({}), |b| json!({ "before": b })));
    }
    ws.session.selection.clear();
    ws.history.open = Some(ed.orig);
    if let Some(d) = ws.history.open_depth.as_mut() {
        d.0 = ed.orig;
    }
    if apply {
        let _ = ws.run("edit_step", json!({ "step": ed.orig, "params": { "body": ed.body.0, "edges": ed.edges } }));
    }
}

/// Whether open step `i` is yet to be tried on the canvas, with nothing else going on there.
fn step_tool_due(ws: &Workspace, i: usize) -> bool {
    let busy = !matches!(ws.tool, Tool::Idle)
        || ws.edge_edit.is_some()
        || ws.cut_edit.is_some()
        || ws.pick_edit.is_some()
        || ws.drawings.is_some()
        || ws.visualizing
        || ws.printing
        || ws.session.active_sketch.is_some();
    !busy && ws.card.step_tool_for != Some((i, ws.session.revision))
}

/// Whether a step's canvas tool works on the model before the step.
fn needs_model_before(h: &shapecraft_doc::HistoryStep) -> bool {
    let Some(e) = h.entries.first() else { return false };
    !h.suppressed
        && h.error.is_none()
        && (matches!(h.kind.as_str(), "fillet" | "chamfer" | "shell" | "pattern" | "pattern_circular" | "offset_face" | "offset_plane")
            || h.kind == "rotate" && history::by_axis_tool(&e.params))
}

/// Whether the open step waits for the model before it, or is about to ask for it: that one is made first. (Behind the
/// breakpoint there is none to wait for.)
pub(super) fn awaits_model(ws: &Workspace) -> bool {
    ws.waiting_step().is_some()
        || ws.history.open.is_some_and(|i| {
            step_tool_due(ws, i)
                && ws.session.doc.history.get(i).is_some_and(needs_model_before)
                && ws.model_before_made(i).is_none()
                && ws.session.model_before(i).is_none()
        })
}

/// Keeps an edit of the open step until the model it waits for is there.
fn hold_edit(ws: &mut Workspace, i: usize, edit: HeldEdit) {
    if ws.waiting_step().is_some_and(|(s, _)| s == i) {
        ws.card.held_edit = Some((i, ws.session.content_revision, edit));
    }
}

/// Makes the edit that waited, once the model came or can't be made. It goes when the step closes or the history changes.
fn make_held_edit(ws: &mut Workspace) {
    let Some((i, rev, edit)) = ws.card.held_edit else { return };
    if ws.history.open != Some(i) || rev != ws.session.content_revision {
        ws.card.held_edit = None;
    } else if ws.waiting_step().is_none() && ws.working.is_none() {
        ws.card.held_edit = None;
        match edit {
            HeldEdit::TwoDistance => apply(ws, Source::Step(i), "type", json!("two")),
            HeldEdit::LetGo { row, k } => circular_drop(ws, row, k),
        }
    }
}

/// Says once per opening why an open step has no handles: the model before it can't be made. (Not behind the breakpoint,
/// where there is none to make.)
fn say_no_model(ws: &mut Workspace) {
    let Some(i) = ws.history.open.filter(|&i| !ws.card.no_model_said && matches!(ws.tool, Tool::Idle) && ws.model_before_failed(i)) else {
        return;
    };
    let Some(label) = ws.session.doc.history.get(i).map(|h| h.label.clone()) else { return };
    ws.card.no_model_said = true;
    ws.toast(format!("{label}: its earlier model couldn't be rebuilt, so it opens without handles"));
}

/// An Extrude step opened from History comes up on the canvas as the tool, its arrow on the profile (as observed): a
/// pull or a typed value changes the step, Done keeps that, Cancel takes it back. Steps made from a face, or reaching
/// Through All or To an Object, keep to the card.
pub(super) fn step_tool(ws: &mut Workspace) {
    // A step whose model couldn't be asked for while another job ran asks again (an edit of an open step waits too).
    if let Some((i, _)) = ws.waiting_step()
        && ws.job_running().is_none()
    {
        ws.model_before_ready(i);
    }
    make_held_edit(ws);
    if let Some((i, _)) = ws.tool.opened_step()
        && ws.history.open != Some(i)
    {
        ws.tool = Tool::Idle;
        return;
    }
    // An opened Extrude's handles stay where its step is: after the card's edit, one that landed late or didn't work,
    // or an undo. A handle being dragged keeps its own value until it's let go.
    if ws.working.is_none()
        && let Tool::Extrude(ExtrudeTool { step: Some((i, _)), .. }) = ws.tool
        && let Some(e) = step_extrude(ws, i)
        && let Tool::Extrude(t) = &mut ws.tool
    {
        if t.drafting.is_none() {
            t.draft = e.draft;
        }
        if t.dragging.is_none() {
            t.distance = e.distance;
        }
        // Two-Sided's second arrow comes and goes with the card's Sides.
        if t.two_dragging.is_none() {
            t.two = e.two;
        }
    }
    // The same for an opened Fillet's or Chamfer's arrow, a Fillet's profile slider and Two-Distance's second arrow
    // (which comes and goes with the card's Type).
    if ws.working.is_none()
        && let Tool::Fillet(FilletTool { step: Some((i, _)), .. }) = ws.tool
    {
        let f = step_fillet(ws, i);
        let all = ws.session.all_steps();
        // The step's kind, not the tool's flag: an arrow pulled out past the edge clears that flag.
        let chamfer = all.get(i).is_some_and(|h| h.kind == "chamfer");
        let chamfer_param = |k: &str| all.get(i).and_then(|h| h.entries.first()).and_then(|e| e.params.get(k)).and_then(Value::as_f64);
        let (size, d2) =
            if chamfer { (chamfer_param("distance"), chamfer_param("distance2")) } else { (f.as_ref().map(|f| f.radius), None) };
        if let Tool::Fillet(t) = &mut ws.tool {
            if t.dragging.is_none() {
                t.chamfer = chamfer;
            }
            if chamfer && !t.two.as_ref().is_some_and(|w| w.dragging.is_some()) {
                if let (Some(w), Some(d2)) = (t.two.as_mut(), d2) {
                    w.d2 = d2;
                } else {
                    t.two = d2.and_then(|d2| t.two_distance(d2));
                }
            }
            if t.dragging.is_none()
                && let Some(size) = size
            {
                t.radius = size;
            }
            if t.slider.is_none()
                && !chamfer
                && let Some(f) = f
            {
                t.curvature = f.curvature;
            }
        }
    }
    // And an opened Shell's thickness arrow.
    if ws.working.is_none()
        && let Tool::Shell(super::tools::ShellTool { step: Some((i, _)), dragging: None, .. }) = ws.tool
        && let Some(field) = history::feature("shell").and_then(|f| f.fields.first())
        && let Some(th) = ws.session.all_steps().get(i).map(|h| history::value(h, field, &ws.session.doc.variables))
        && let Tool::Shell(t) = &mut ws.tool
    {
        t.thickness = th;
    }
    // An opened Offset Face is put up again from its step once the model or the step's distance isn't the one its arrow
    // was made for: after the card's edit, an undo, a change of the step's faces or of a step before it.
    // The field being edited stays edited; with no face picked yet the tool waits for one, unless the step changed.
    let (mut offset_editing, mut offset_waits) = (None, false);
    if ws.working.is_none()
        && let Tool::OffsetFace(t) = &ws.tool
        && let Some((i, _)) = t.step
        && t.dragging.is_none()
        && (ws.card.step_tool_for != Some((i, ws.session.revision))
            || !t.faces.is_empty()
                && (!super::offset_face::has_step_faces(ws, t)
                    || super::offset_face::step_offset(ws, t).is_none_or(|d| (d - t.distance).abs() > 1e-9)))
    {
        offset_editing = t.editing;
        offset_waits = t.editing == Some(OffsetField::Faces) && t.faces.is_empty();
        ws.tool = Tool::Idle;
        ws.card.step_tool_for = None;
    }
    // The same for an opened Offset Plane.
    if ws.working.is_none()
        && let Tool::OffsetPlane(t) = &ws.tool
        && let Some((i, _)) = t.step
        && t.dragging.is_none()
        && (ws.card.step_tool_for != Some((i, ws.session.revision))
            || ws
                .session
                .all_steps()
                .get(i)
                .and_then(|h| super::offset_face::step_distance(ws, h))
                .is_none_or(|d| (d - t.distance).abs() > 1e-9))
    {
        let again = plane_step_tool(ws, i);
        ws.card.step_tool_for = again.as_ref().map(|_| (i, ws.session.revision));
        ws.tool = again.map_or(Tool::Idle, Tool::OffsetPlane);
    }
    // An opened Extrude whose first profile is another one now, or that has none, is put up again from the step.
    if ws.working.is_none()
        && let Tool::Extrude(ExtrudeTool { step: Some((i, _)), target: Target::Region { region, .. }, .. }) = ws.tool
        && (ws.session.all_steps().get(i).is_some_and(|h| h.error.is_some())
            || step_profiles(ws, i).is_some_and(|(_, regions)| regions.first() != Some(&region)))
    {
        ws.tool = Tool::Idle;
        ws.card.step_tool_for = None;
    }
    let Some(i) = ws.history.open else {
        ws.card.step_tool_for = None;
        return;
    };
    if !step_tool_due(ws, i) {
        return;
    }
    ws.card.step_tool_for = Some((i, ws.session.revision));
    let all = ws.session.all_steps();
    let Some(h) = all.get(i) else { return };
    // (One with nothing picked is up so that something can be.)
    if h.suppressed || h.error.is_some() && !plane_unpicked(h) {
        return;
    }
    let Some(e) = h.entries.first() else { return };
    // (A kind whose tool asks for the model before the step is listed in `needs_model_before` too.)
    if matches!(h.kind.as_str(), "fillet" | "chamfer") {
        fillet_step_tool(ws, i, h.kind == "chamfer", &e.params);
        return;
    }
    if h.kind == "pattern_circular" {
        circular_step_tool(ws, i, &e.params);
        return;
    }
    if h.kind == "pattern" {
        linear_step_tool(ws, i);
        return;
    }
    if h.kind == "rotate" && history::by_axis_tool(&e.params) {
        rotate_step_tool(ws, i, &e.params);
        return;
    }
    if h.kind == "offset_face" {
        let same = ws.card.offset_base.replace(e.params.clone()).as_ref() == Some(&e.params);
        let made = super::offset_face::step_tool(ws, i);
        ws.card.offset_types = made.as_ref().map(|t| (i, offset_types(t)));
        if let Some(mut t) = made {
            // (Only a total has an Opposite Face.)
            t.editing = offset_editing.filter(|f| *f == OffsetField::Faces || t.kind() == OffsetKind::Total);
            if offset_waits && same {
                t.faces.clear();
                t.more.clear();
            }
            ws.predicted = false;
            ws.tool = Tool::OffsetFace(t);
            super::offset_face::paint_models(ws);
        }
        return;
    }
    if h.kind == "offset_plane" {
        if let Some(t) = plane_step_tool(ws, i) {
            ws.predicted = false;
            ws.tool = Tool::OffsetPlane(t);
        }
        return;
    }
    if h.kind == "shell" {
        let params = e.params.clone();
        let (Some(body), Some(th), Some(doc)) = (
            params.get("body").and_then(Value::as_u64).map(shapecraft_doc::ItemId),
            params.get("thickness").and_then(Value::as_f64),
            ws.model_before_ready(i),
        ) else {
            return;
        };
        let faces: Vec<u32> = params
            .get("faces")
            .and_then(Value::as_array)
            .map(|l| l.iter().filter_map(|v| v.as_u64().map(|n| n as u32)).collect())
            .unwrap_or_default();
        let mut base = ws.session.fork();
        base.doc = doc;
        base.selection = faces.iter().map(|&face| shapecraft_doc::Pick::Face { body, face }).collect();
        if let Some(mut t) = super::tools::ShellTool::from_selection(&base) {
            t.thickness = th;
            t.round = params.get("corners").and_then(Value::as_str) == Some("round");
            t.step = Some((i, ws.session.undo_depth()));
            ws.predicted = false;
            ws.tool = Tool::Shell(t);
        }
        return;
    }
    if h.kind != "extrude" {
        return;
    }
    let get = |k: &str| e.params.get(k);
    if get("extent").and_then(Value::as_str).is_some_and(|x| x != "distance") || get("start_plane").is_some() {
        return;
    }
    let Some(sketch) = get("sketch").and_then(Value::as_u64).map(shapecraft_doc::ItemId) else { return };
    let region = match get("regions").and_then(Value::as_array) {
        Some(l) => l.first().and_then(Value::as_u64),
        None => get("region").and_then(Value::as_u64),
    };
    let (Some(region), Some(distance)) = (region, get("distance").and_then(Value::as_f64)) else { return };
    let picks = std::mem::replace(&mut ws.session.selection, vec![shapecraft_doc::Pick::Region { sketch, region: region as u32 }]);
    let made = super::tools::ExtrudeTool::from_selection(&ws.session, None);
    ws.session.selection = picks;
    let Some(mut t) = made else { return };
    t.distance = distance;
    t.draft = step_extrude(ws, i).map_or(0.0, |e| e.draft);
    t.symmetric = get("sides").and_then(Value::as_str) == Some("symmetric");
    t.two = (get("sides").and_then(Value::as_str) == Some("two")).then(|| get("distance2").and_then(Value::as_f64)).flatten();
    t.start_offset = get("start_offset").and_then(Value::as_f64);
    t.step = Some((i, ws.session.undo_depth()));
    ws.predicted = false;
    ws.tool = Tool::Extrude(t);
}

/// A Fillet or Chamfer step opened from History: its arrow on the edge as the model was before it (as observed), the
/// edges drawn picked.
fn fillet_step_tool(ws: &mut Workspace, i: usize, chamfer: bool, params: &Value) {
    let Some(body) = params.get("body").and_then(Value::as_u64).map(shapecraft_doc::ItemId) else { return };
    let edges: Vec<u32> = params
        .get("edges")
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(|v| v.as_u64().map(|n| n as u32)).collect())
        .unwrap_or_default();
    let size = params.get(if chamfer { "distance" } else { "radius" }).and_then(Value::as_f64);
    let (Some(size), Some(doc)) = (size, ws.model_before_ready(i)) else { return };
    if edges.is_empty() {
        return;
    }
    let mut base = ws.session.fork();
    base.doc = doc;
    base.selection = edges.iter().map(|&edge| shapecraft_doc::Pick::Edge { body, edge }).collect();
    let Some(mut t) = super::tools::FilletTool::from_selection(&base, None) else { return };
    t.radius = size;
    t.chamfer = chamfer;
    t.two = params.get("distance2").and_then(Value::as_f64).filter(|_| chamfer).and_then(|d2| t.two_distance(d2));
    t.g2 = params.get("continuity").and_then(Value::as_str) == Some("g2");
    t.chordal = params.get("mode").and_then(Value::as_str) == Some("chordal");
    t.setback = params.get("corner").and_then(Value::as_str) == Some("setback");
    t.curvature = params.get("curvature").and_then(Value::as_f64).unwrap_or(0.0);
    t.tangent = params.get("tangent_edges").and_then(Value::as_bool) != Some(false);
    t.replace_rounds = params.get("replace_rounds").and_then(Value::as_bool) == Some(true);
    t.step = Some((i, ws.session.undo_depth()));
    ws.predicted = false;
    ws.tool = Tool::Fillet(t);
}

/// A Pattern - Circular step opened from History: its tool on the model as it was before the step, with the step's
/// bodies or faces, axis and settings.
fn circular_step_tool(ws: &mut Workspace, i: usize, params: &Value) {
    let (Some(p), Some(doc)) = (step_circular(ws, i), ws.model_before_ready(i)) else { return };
    let all = ws.session.all_steps();
    let Some(h) = all.get(i) else { return };
    let mut base = ws.session.fork();
    base.doc = doc;
    // The step's bodies or faces, as its card counts them (from the selection it ran on when it names neither).
    base.selection = step_picks::slots(&h.kind)
        .iter()
        .filter(|s| matches!(s.held, step_picks::Held::Bodies | step_picks::Held::Faces))
        .flat_map(|s| step_picks::picks(h, s))
        .collect();
    let point = |k: &str| -> Option<glam::DVec3> {
        let l: Vec<f64> = params.get(k)?.as_array()?.iter().filter_map(Value::as_f64).collect();
        let [x, y, z] = l.as_slice() else { return None };
        Some(glam::DVec3::new(*x, *y, *z))
    };
    let about = match params.get("about").filter(|v| !v.is_null()) {
        Some(a) => step_picks::entry(a).first().copied().map(super::tools::CircularAxis::Topo),
        None => point("origin").zip(point("axis")).map(|(o, d)| super::tools::CircularAxis::Free(o, d)),
    };
    let Some(mut t) = super::tools::CircularPatternTool::from_selection(&base) else { return };
    if !about.is_some_and(|a| t.set_about(&base, a)) {
        return;
    }
    (t.count, t.spacing, t.uniform, t.result) = (p.count, p.spacing, p.uniform, p.result);
    t.angle = if p.spacing { super::tools::spacing_step(p.total, p.count) } else { p.total };
    t.step = Some((i, ws.session.undo_depth()));
    ws.predicted = false;
    ws.tool = Tool::CircularPattern(t);
    circular_base(ws, i);
}

/// The opened linear pattern step's tool: on the model before the step, its bodies or faces picked, its three
/// directions as the card shows them, the gizmo where the step keeps it. An older step along a direction off the
/// world axes has the gizmo turned to it, as Direction #1.
fn linear_step_tool(ws: &mut Workspace, i: usize) {
    let (Some(p), Some(doc)) = (step_linear(ws, i), ws.model_before_ready(i)) else { return };
    let all = ws.session.all_steps();
    let Some(h) = all.get(i) else { return };
    let mut base = ws.session.fork();
    base.doc = doc;
    base.selection = step_picks::slots(&h.kind).iter().flat_map(|s| step_picks::picks(h, s)).collect();
    let Some(mut t) = super::tools::PatternTool::from_selection(&base).filter(|t| !t.on_curves()) else { return };
    if let Some(direction) = p.off_axis {
        let (a, b) = direction.any_orthonormal_pair();
        t.frame.axes = [direction, a, b];
    }
    (t.dirs, t.active, t.result) = (p.dirs, 0, p.result);
    t.pivot = p.pivot.unwrap_or(t.pivot);
    t.step = Some((i, ws.session.undo_depth()));
    ws.predicted = false;
    ws.tool = Tool::Pattern(t);
    linear_base(ws, i);
}

/// The parameters a linear pattern step is made of that its tool sets (a missing one is the command's default).
const LINEAR_KEYS: &[&str] = &["items", "directions", "pivot", "result"];
/// The same for a step that keeps the older single direction.
const SINGLE_KEYS: &[&str] = &["items", "direction", "spacing", "count", "result", "distance_type"];
/// What each of a step's `directions` holds.
const DIR_FIELDS: [&str; 3] = ["distance", "count", "distance_type"];

/// A field of direction `k` in a step's `directions`.
fn dir_field<'a>(directions: Option<&'a Value>, k: usize, field: &str) -> Option<&'a Value> {
    directions?.get(k)?.get(field)
}

/// Whether two linear pattern steps' `key` are the same: defaults count as left out, numbers as numbers, and
/// `directions` go entry by entry (one that repeats nothing is the same as none).
fn same_linear(key: &str, a: Option<&Value>, b: Option<&Value>) -> bool {
    if key == "directions" {
        return (0..3).all(|k| DIR_FIELDS.iter().all(|f| same_linear(f, dir_field(a, k, f), dir_field(b, k, f))));
    }
    let norm = |v: Option<&Value>| -> Option<Value> {
        let v = v.filter(|v| !v.is_null())?;
        let default = match key {
            "result" => json!("new"),
            "distance_type" => json!("spacing"),
            "distance" => json!(0),
            "count" => json!(1),
            _ => Value::Null,
        };
        (!same_value(v, &default)).then(|| v.clone())
    };
    match (norm(a), norm(b)) {
        (Some(a), Some(b)) => same_value(&a, &b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// Notes the step's parameters and what the opened tool asks for now, as the point later changes are measured from.
fn linear_base(ws: &mut Workspace, i: usize) {
    let all = ws.session.all_steps();
    let Some(now) = all.get(i).and_then(|h| h.entries.first()).map(|e| e.params.clone()) else { return };
    let wanted = match &ws.tool {
        Tool::Pattern(t) => t.request(t.active_dir().distance).1,
        _ => Value::Null,
    };
    ws.card.linear_base = Some((i, now, wanted));
}

/// The opened linear pattern step's tool is built again from the step (after the card, an undo or a refusal changed
/// it); Cancel still goes back to where the step opened.
fn linear_refresh(ws: &mut Workspace, i: usize) {
    let Some((_, depth)) = ws.tool.opened_step().filter(|(s, _)| *s == i && matches!(ws.tool, Tool::Pattern(_))) else {
        return;
    };
    linear_step_tool(ws, i);
    if let Tool::Pattern(t) = &mut ws.tool {
        t.step = Some((i, depth));
    }
    // Still waiting for its model: built again when that comes.
    if ws.waiting_step().is_some() {
        ws.card.linear_base = None;
        return;
    }
    // Built or not, this version of the step is the new starting point.
    linear_base(ws, i);
}

/// An opened linear pattern step changes as soon as its canvas tool does, as [`sync_circular_step`] does for a
/// circular one: only the settings the tool changed go into the step, then the tool is built again from it. The
/// step then holds its three directions; a setting the tool left alone keeps what the step had, an expression too.
pub(super) fn sync_linear_step(ws: &mut Workspace) {
    let Tool::Pattern(t) = &ws.tool else { return };
    let Some((i, _)) = t.step else { return };
    if ws.working.is_some() || t.dragging.is_some() || ws.numeric.is_some() {
        return;
    }
    let all = ws.session.all_steps();
    let Some(now) = all.get(i).and_then(|h| h.entries.first()).map(|e| e.params.clone()) else { return };
    let Some((_, _, base)) = ws.card.linear_base.clone().filter(|(s, seen, _)| *s == i && *seen == now) else {
        linear_refresh(ws, i);
        return;
    };
    let (_, wanted) = t.request(t.active_dir().distance);
    let grid = wanted.get("directions").is_some();
    let mut params = serde_json::Map::new();
    for k in if grid { LINEAR_KEYS } else { SINGLE_KEYS } {
        if !same_linear(k, wanted.get(*k), base.get(*k)) {
            params.insert((*k).into(), wanted.get(*k).cloned().unwrap_or(Value::Null));
        }
    }
    if params.is_empty() {
        return;
    }
    let result = params.contains_key("result");
    if grid {
        let Some(p) = step_linear(ws, i) else { return };
        let mut directions = p.directions();
        let (asked, was) = (wanted.get("directions"), base.get("directions"));
        for (k, e) in directions.iter_mut().enumerate() {
            let Value::Object(e) = e else { continue };
            for f in DIR_FIELDS {
                match dir_field(asked, k, f) {
                    v if same_linear(f, v, dir_field(was, k, f)) => {}
                    Some(v) => {
                        e.insert(f.into(), v.clone());
                    }
                    None => {
                        e.remove(f);
                    }
                }
            }
        }
        params.remove("directions");
        let mut edit = p.directions_edit(&now, directions);
        edit.extend(params);
        params = edit;
    } else if params.contains_key("spacing") {
        // The tool holds a step along a direction as its distance that way: a new distance goes with its direction.
        params.insert("direction".into(), wanted.get("direction").cloned().unwrap_or(Value::Null));
    }
    // New Body is said outright, or an older step's `"merge": true` would keep it Union.
    if result {
        params.insert("result".into(), wanted.get("result").cloned().unwrap_or(json!("new")));
        params.insert("merge".into(), Value::Null);
    }
    let _ = ws.run("edit_step", json!({ "step": i, "params": params }));
    linear_refresh(ws, i);
}

/// The parameters a circular pattern step is made of (a missing one is the command's default).
const CIRCULAR_KEYS: &[&str] = &["items", "body", "faces", "about", "origin", "axis", "count", "angle", "orientation", "spacing", "result"];

/// Whether two circular pattern steps' `key` are the same: defaults count as left out, numbers as numbers.
fn same_circular(key: &str, a: Option<&Value>, b: Option<&Value>) -> bool {
    let norm = |v: Option<&Value>| -> Option<Value> {
        let v = v.filter(|v| !v.is_null())?;
        let default = match key {
            "spacing" => json!(false),
            "orientation" => json!("rotated"),
            "result" => json!("new"),
            "angle" => json!(360.0),
            _ => Value::Null,
        };
        (!same_value(v, &default)).then(|| v.clone())
    };
    match (norm(a), norm(b)) {
        (Some(a), Some(b)) => same_value(&a, &b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

fn same_value(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() <= 1e-9 * x.abs().max(1.0),
            _ => false,
        },
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(a, b)| same_value(a, b)),
        (Value::Object(x), Value::Object(y)) => x.len() == y.len() && x.iter().all(|(k, a)| y.get(k).is_some_and(|b| same_value(a, b))),
        _ => a == b,
    }
}

/// Notes the step's parameters and what the opened tool asks for now, as the point later changes are measured from.
fn circular_base(ws: &mut Workspace, i: usize) {
    let all = ws.session.all_steps();
    let Some(now) = all.get(i).and_then(|h| h.entries.first()).map(|e| e.params.clone()) else { return };
    let wanted = match &ws.tool {
        Tool::CircularPattern(t) => t.request(t.angle).map_or(Value::Null, |r| r.1),
        _ => Value::Null,
    };
    ws.card.circular_base = Some((i, now, wanted));
}

/// An opened circular pattern step's Center row: Edit... starts picking a point for it on the canvas, Done ends that.
pub(super) fn toggle_center_picking(ws: &mut Workspace) {
    if let Tool::CircularPattern(t) = &mut ws.tool
        && t.step.is_some()
        && t.turn.is_some()
    {
        t.picking_center = !t.picking_center;
    }
}

/// The opened circular pattern step's tool is built again from the step (after the card, an undo or a refusal
/// changed it), bodies, faces and axis included; Cancel still goes back to where the step opened.
fn circular_refresh(ws: &mut Workspace, i: usize) {
    let Some((_, depth)) = ws.tool.opened_step().filter(|(s, _)| *s == i && matches!(ws.tool, Tool::CircularPattern(_))) else {
        return;
    };
    let all = ws.session.all_steps();
    let Some(params) = all.get(i).and_then(|h| h.entries.first()).map(|e| e.params.clone()) else { return };
    let picking = matches!(&ws.tool, Tool::CircularPattern(t) if t.picking_center);
    circular_step_tool(ws, i, &params);
    if let Tool::CircularPattern(t) = &mut ws.tool {
        t.step = Some((i, depth));
        t.picking_center = picking;
    }
    // Still waiting for its model: built again when that comes.
    if ws.waiting_step().is_some() {
        ws.card.circular_base = None;
        return;
    }
    // Built or not, this version of the step is the new starting point.
    circular_base(ws, i);
}

/// An opened circular pattern step changes as soon as its canvas tool does (a handle let go, a badge, a pill, the
/// arrow keys, a typed value): only the settings the tool changed go into the step, and the rebuilt model is what
/// shows. Afterwards, or when the step can't take them, the tool is built again from the step. A change made
/// elsewhere (the card, an undo) goes the other way. Opening a step never changes it.
pub(super) fn sync_circular_step(ws: &mut Workspace) {
    let Tool::CircularPattern(t) = &ws.tool else { return };
    let Some((i, _)) = t.step else { return };
    if ws.working.is_some() || t.dragging.is_some() || t.relocating || ws.numeric.is_some() {
        return;
    }
    let all = ws.session.all_steps();
    let Some(now) = all.get(i).and_then(|h| h.entries.first()).map(|e| e.params.clone()) else { return };
    let Some((_, _, base)) = ws.card.circular_base.clone().filter(|(s, seen, _)| *s == i && *seen == now) else {
        circular_refresh(ws, i);
        return;
    };
    let Some((_, wanted)) = t.request(t.angle) else { return };
    let mut params = serde_json::Map::new();
    for k in CIRCULAR_KEYS {
        if !same_circular(k, wanted.get(*k), base.get(*k)) {
            params.insert((*k).into(), wanted.get(*k).cloned().unwrap_or(Value::Null));
        }
    }
    if params.is_empty() {
        return;
    }
    let _ = ws.run("edit_step", json!({ "step": i, "params": params }));
    circular_refresh(ws, i);
}

/// The tool for an Offset Plane step opened from History, from the plane the step made: its arrow there, and its line
/// back to where the plane is measured from, whatever that is. Put up again, it goes on being edited. With nothing to
/// measure from it has no arrow.
fn plane_step_tool(ws: &mut Workspace, i: usize) -> Option<super::tools::OffsetPlaneTool> {
    // A project just opened keeps no models: they're made up to the step's own, which for the last one is the project.
    let after = ws.model_after_ready(i);
    if ws.waiting_step().is_some() {
        return None;
    }
    let mut before = ws.session.fork();
    if i == 0 {
        let d = &mut before.doc;
        d.bodies.clear();
        d.sketches.clear();
        d.planes.clear();
        d.axes.clear();
    } else {
        before.doc = ws.model_before_ready(i)?;
    }
    let made = after.and_then(|after| super::history::new_plane((i > 0).then_some(&before.doc), after));
    shown_as_now(&mut before.doc, &ws.session.doc);
    let all = ws.session.all_steps();
    let h = all.get(i)?;
    if made.is_none() && !plane_unpicked(h) {
        return None;
    }
    let distance = super::offset_face::step_distance(ws, h)?;
    let (origin, dir) = made.as_ref().map(|p| (p.plane.origin, p.plane.normal())).unwrap_or_default();
    let editing = offset_plane_editing(ws, i) == Some(true);
    ws.card.plane_before = Some(before);
    Some(super::tools::OffsetPlaneTool {
        from: h.entries.first()?.params.get("from").cloned().unwrap_or_default(),
        anchor: origin - dir * distance,
        dir,
        distance,
        size: None,
        dragging: None,
        step: Some(super::offset_face::opened_at(ws, i)),
        made,
        editing,
    })
}

/// Whether the Plane of Offset Plane step `i` is being edited; None unless its tool is up on the canvas.
fn offset_plane_editing(ws: &Workspace, i: usize) -> Option<bool> {
    if let Tool::OffsetPlane(t) = &ws.tool { t.step.filter(|(s, _)| *s == i).map(|_| t.editing) } else { None }
}

/// Edit... on an opened Offset Plane step's Plane (`on`), or its Done: canvas clicks pick what the plane is measured from,
/// the tool staying up.
pub(super) fn plane_edit(ws: &mut Workspace, on: bool) {
    let Tool::OffsetPlane(t) = &mut ws.tool else { return };
    t.editing = on && t.step.is_some();
    ws.preview = None;
    if on {
        ws.session.selection.clear();
    }
}

/// The × on the Plane chip of opened Offset Plane step `i`: nothing is picked, and clicks pick again. The step fails until
/// then. Its plane's size goes into it, so the card keeps the number; the next pick's size takes its place. A number still
/// being typed counts.
pub(super) fn plane_let_go(ws: &mut Workspace, i: usize) {
    if !ws.typed_ok() {
        return;
    }
    // (Out of the command's range it would be stored unchecked, and no pick could mend the step.)
    let typed = take_typed_offset(ws, i).filter(|d| d.abs() <= 1e6);
    let Tool::OffsetPlane(t) = &ws.tool else { return };
    let shown = t.made.as_ref().map(|p| p.size);
    plane_edit(ws, true);
    let all = ws.session.all_steps();
    let own = all.get(i).and_then(|h| h.entries.first()).is_some_and(|e| e.params.get("size").is_some());
    let mut params = json!({ "from": {} });
    if let Some(size) = shown.filter(|_| !own) {
        params["size"] = json!(size);
    }
    if let Some(distance) = typed {
        params["distance"] = json!(distance);
    }
    let _ = ws.run("edit_step", json!({ "step": i, "params": params }));
}

/// The number still being typed for opened Offset Plane step `i`, out of its field; None when it's the offset already.
fn take_typed_offset(ws: &mut Workspace, i: usize) -> Option<f64> {
    let typed = ws.numeric.take().and_then(|t| ws.eval_typed(&t))?;
    let now = super::offset_face::step_distance(ws, ws.session.all_steps().get(i)?)?;
    ((now - typed).abs() > 1e-9).then_some(typed)
}

/// The opened Offset Plane step is measured from `from` instead, its offset staying. Its plane's size starts over: `size`,
/// or without one what suits the new start. A number still being typed goes along: a second change would be dropped while
/// a long History is rebuilt.
pub(super) fn plane_repick(ws: &mut Workspace, from: Value, size: Option<f64>) {
    if let Some((step, _)) = ws.tool.opened_step() {
        let mut params = json!({ "from": from, "size": size });
        if let Some(distance) = take_typed_offset(ws, step) {
            params["distance"] = json!(distance);
        }
        let _ = ws.run("edit_step", json!({ "step": step, "params": params }));
    }
}

/// A turn made with Rotate Around Axis, opened from History: its tool on the model as it was before the step, with the
/// step's bodies, faces and edges (each with its cube badge), axis, angle and Copy.
fn rotate_step_tool(ws: &mut Workspace, i: usize, params: &Value) {
    let Some(doc) = ws.model_before_ready(i) else { return };
    let all = ws.session.all_steps();
    let Some(h) = all.get(i) else { return };
    let Some(slot) = step_picks::step_slots(h).first() else { return };
    let mut base = ws.session.fork();
    base.doc = doc;
    shown_as_now(&mut base.doc, &ws.session.doc);
    base.selection = step_picks::picks(h, slot);
    let Some(mut t) = super::tools::RotateAxisTool::from_selection(&base).filter(|t| !t.curves) else { return };
    let shown = t.selection();
    let is_part = |p: &Pick| matches!(p, Pick::Face { .. } | Pick::Edge { .. });
    t.gone = base.selection.iter().copied().filter(|p| is_part(p) && !shown.contains(p)).collect();
    let point = |k: &str| -> Option<glam::DVec3> {
        let l: Vec<f64> = params.get(k)?.as_array()?.iter().filter_map(Value::as_f64).collect();
        let [x, y, z] = l.as_slice() else { return None };
        Some(glam::DVec3::new(*x, *y, *z)).filter(|v| v.is_finite())
    };
    let axis = match params.get("about").filter(|v| !v.is_null()) {
        Some(a) => step_picks::entry(a).first().is_some_and(|p| t.set_axis(&base, *p)),
        // A free line (a world axis, or a sketch line as it lay): kept as the line it is, along the world axis it
        // lies along if any.
        None => match (point("origin"), point("axis").and_then(glam::DVec3::try_normalize)) {
            (Some(o), Some(d)) => {
                let k = super::tools::AXES.iter().position(|a| a.cross(d).length() < 1e-9).unwrap_or(2);
                t.take_axis(&base, super::tools::AxisPick::World(k), o, d);
                true
            }
            _ => false,
        },
    };
    if !axis {
        return;
    }
    // The target badge where the dashed radius meets the axis.
    t.axis_at = t.foot().or(t.axis_at);
    // A typed expression opens at its value.
    t.angle = history::feature("rotate")
        .and_then(|f| f.fields.first())
        .map(|f| history::value(h, f, &ws.session.doc.variables))
        .filter(|a| a.is_finite())
        .unwrap_or(0.0);
    t.copy = params.get("copy").and_then(Value::as_bool) == Some(true);
    t.unlinked = params.get("linked").and_then(Value::as_bool) == Some(false);
    t.step = Some((i, ws.session.undo_depth()));
    ws.predicted = false;
    ws.tool = Tool::RotateAxis(t);
    ws.card.tool_before = Some(base);
    rotate_base(ws, i);
}

/// Hides and shows what is in `before` as `now` does: only what is on screen can be picked. What `now` hasn't got stays
/// as it was.
pub(super) fn shown_as_now(before: &mut shapecraft_doc::Document, now: &shapecraft_doc::Document) {
    before.folders.clone_from(&now.folders);
    for b in &mut before.bodies {
        b.visible = now.body(b.id).map_or(b.visible, |n| n.visible);
    }
    for s in &mut before.sketches {
        s.visible = now.sketch(s.id).map_or(s.visible, |n| n.visible);
    }
    for p in &mut before.planes {
        p.visible = now.plane(p.id).map_or(p.visible, |n| n.visible);
    }
    for a in &mut before.axes {
        a.visible = now.axis(a.id).map_or(a.visible, |n| n.visible);
    }
    for i in &mut before.images {
        i.visible = now.image(i.id).map_or(i.visible, |n| n.visible);
    }
}

/// The parameters a Rotate Around Axis step is made of (a missing one is the command's default).
const ROTATE_KEYS: &[&str] = &["items", "faces", "edges", "about", "origin", "axis", "angle", "copy", "linked"];

/// Whether two Rotate Around Axis steps' `key` are the same: defaults and empty lists count as left out, numbers as
/// numbers.
fn same_rotate(key: &str, a: Option<&Value>, b: Option<&Value>) -> bool {
    let norm = |v: Option<&Value>| -> Option<Value> {
        let v = v.filter(|v| !v.is_null() && !v.as_array().is_some_and(Vec::is_empty))?;
        let default = match key {
            "copy" => json!(false),
            "linked" => json!(true),
            _ => Value::Null,
        };
        (!same_value(v, &default)).then(|| v.clone())
    };
    match (norm(a), norm(b)) {
        (Some(a), Some(b)) => same_value(&a, &b),
        (a, b) => a.is_none() && b.is_none(),
    }
}

/// Notes the step's parameters and what the opened tool asks for now, as the point later changes are measured from.
fn rotate_base(ws: &mut Workspace, i: usize) {
    let all = ws.session.all_steps();
    let Some(now) = all.get(i).and_then(|h| h.entries.first()).map(|e| e.params.clone()) else { return };
    let wanted = match &ws.tool {
        Tool::RotateAxis(t) => t.request(t.angle).map_or(Value::Null, |r| r.1),
        _ => Value::Null,
    };
    ws.card.rotate_asked = None;
    ws.card.rotate_base = Some((i, ws.session.content_revision, now, wanted));
}

/// The opened Rotate Around Axis step's tool is built again from the step (after the card, an undo or a refusal
/// changed it), the field being edited still edited; Cancel still goes back to where the step opened.
fn rotate_refresh(ws: &mut Workspace, i: usize) {
    let Some((_, depth)) = ws.tool.opened_step().filter(|(s, _)| *s == i && matches!(ws.tool, Tool::RotateAxis(_))) else {
        return;
    };
    let all = ws.session.all_steps();
    let Some(params) = all.get(i).and_then(|h| h.entries.first()).map(|e| e.params.clone()) else { return };
    let editing = if let Tool::RotateAxis(t) = &ws.tool { t.editing } else { None };
    rotate_step_tool(ws, i, &params);
    if let Tool::RotateAxis(t) = &mut ws.tool {
        t.step = Some((i, depth));
        t.editing = editing;
    }
    // Still waiting for its model: built again when that comes.
    if ws.waiting_step().is_some() {
        return;
    }
    // Built or not, this version of the step is the new starting point.
    rotate_base(ws, i);
}

/// An opened Rotate Around Axis step changes as soon as its canvas tool does (the handle let go, the Copy or Link pill,
/// a pick, a typed angle once applied), as [`sync_circular_step`] does for a circular pattern: only the settings the tool
/// changed go into the step, then the tool is built again from it. Opening a step never changes it. A pick taken out
/// stays out though the step can't turn the rest: it stays as it was until the picks work.
pub(super) fn sync_rotate_step(ws: &mut Workspace) {
    let Tool::RotateAxis(t) = &ws.tool else { return };
    let Some((i, _)) = t.step else { return };
    if ws.working.is_some() || t.dragging.is_some() || ws.numeric.is_some() {
        return;
    }
    let all = ws.session.all_steps();
    let Some(now) = all.get(i).and_then(|h| h.entries.first()).map(|e| e.params.clone()) else { return };
    let rev = ws.session.content_revision;
    let Some((_, seen_rev, seen, base)) = ws.card.rotate_base.clone().filter(|(s, ..)| *s == i) else {
        rotate_refresh(ws, i);
        return;
    };
    if seen_rev != rev || seen != now {
        // Changed elsewhere (the angle on the card, say): picks the step doesn't have yet stay, unless its own changed.
        let waiting = t.editing == Some(TurnField::Turned) && (ws.card.rotate_asked.is_some() || !t.has_picks());
        let kept =
            (waiting && ["items", "faces", "edges"].iter().all(|k| same_rotate(k, seen.get(*k), now.get(*k)))).then(|| t.picks.clone());
        rotate_refresh(ws, i);
        if let (Some(picks), Tool::RotateAxis(t), Some(before)) = (kept, &mut ws.tool, ws.card.tool_before.as_ref()) {
            t.picks = picks;
            t.measure(before);
        }
        return;
    }
    if ws.card.rotate_wait.is_some_and(|at| ws.now < at) {
        return;
    }
    ws.card.rotate_wait = None;
    let Some((_, wanted)) = t.request(t.angle) else { return };
    let mut params = serde_json::Map::new();
    for k in ROTATE_KEYS {
        if !same_rotate(k, wanted.get(*k), base.get(*k)) {
            params.insert((*k).into(), wanted.get(*k).cloned().unwrap_or(Value::Null));
        }
    }
    if params.is_empty() {
        ws.card.rotate_asked = None;
        return;
    }
    let params = Value::Object(params);
    if ws.card.rotate_asked.as_ref() == Some(&params) {
        // The step couldn't be that.
        let own = step_picks::step_slots(&all[i]).first().map(|slot| step_picks::picks(&all[i], slot)).unwrap_or_default();
        let left = t.with_gone();
        if own.iter().all(|p| left.contains(p)) {
            rotate_refresh(ws, i);
        } else if let Tool::RotateAxis(t) = &mut ws.tool {
            t.editing.get_or_insert(TurnField::Turned);
        }
        return;
    }
    ws.card.rotate_asked = Some(params.clone());
    let _ = ws.run("edit_step", json!({ "step": i, "params": params }));
    // (A slow one lands later.)
    if ws.working.is_none() {
        sync_rotate_step(ws);
    }
}

/// Lets go of one of a fillet's edges or an extrude's profiles (its chip's ×): the step is built again without it, or
/// the running fillet pulled again. The last one stays (a step needs one).
fn drop_own(ws: &mut Workspace, source: &Source, label: &str, k: usize) {
    match (source, label) {
        (Source::Fillet(_), _) => {
            let Tool::Fillet(t) = &ws.tool else { return };
            let mut t = t.clone();
            if t.edges.len() < 2 || k >= t.edges.len() {
                return;
            }
            if ws.is_live() {
                ws.session.drop_last_step();
                ws.live_step = None;
            }
            t.edges.remove(k);
            t.lines = t.edge_lines(&ws.session);
            ws.tool = Tool::Fillet(t.clone());
            ws.apply_fillet(&t);
        }
        (Source::Step(i), "Edge") => {
            let all = ws.session.all_steps();
            let Some(e) = all.get(*i).and_then(|h| h.entries.first()) else { return };
            let (Some(body), Some(list)) = (e.params.get("body").cloned(), e.params.get("edges").and_then(Value::as_array)) else { return };
            let mut edges = list.clone();
            if edges.len() < 2 || k >= edges.len() {
                return;
            }
            edges.remove(k);
            let _ = ws.run("edit_step", json!({ "step": i, "params": { "body": body, "edges": edges } }));
        }
        (Source::Step(i), "Profile") => drop_profile(ws, *i, k),
        _ => {}
    }
}

/// The sketch a step's profile is in and the regions picked from it. None when the profile is a face.
pub(super) fn step_profiles(ws: &Workspace, step: usize) -> Option<(shapecraft_doc::ItemId, Vec<u32>)> {
    let all = ws.session.all_steps();
    let params = &all.get(step)?.entries.first()?.params;
    let sketch = params.get("sketch").and_then(Value::as_u64).map(shapecraft_doc::ItemId)?;
    let region = |v: &Value| v.as_u64().and_then(|r| u32::try_from(r).ok());
    let regions = match params.get("regions").and_then(Value::as_array) {
        Some(list) => list.iter().filter_map(region).collect(),
        None => vec![params.get("region").and_then(region).unwrap_or(0)],
    };
    Some((sketch, regions))
}

/// Why a step left without a profile makes nothing, for the red bar on its card.
fn step_error(ws: &Workspace, step: usize) -> Option<String> {
    let all = ws.session.all_steps();
    let h = all.get(step)?;
    h.error.clone().filter(|_| history::profile_count(h) == Some(0) || plane_unpicked(h))
}

/// A Revolve goes about its axis with one profile; an Extrude takes any number.
fn takes_one_profile(ws: &Workspace, step: usize) -> bool {
    ws.session.all_steps().get(step).is_some_and(|h| h.kind == "revolve")
}

/// Rebuilds the step on these regions of its sketch. An Extrude left with none stays, marked as failing.
pub(super) fn set_profiles(ws: &mut Workspace, step: usize, regions: &[u32]) {
    let params = if takes_one_profile(ws, step) {
        let Some(region) = regions.first() else { return };
        json!({ "region": region, "regions": null })
    } else {
        json!({ "region": regions.first(), "regions": regions })
    };
    let _ = ws.run("edit_step", json!({ "step": step, "params": params }));
    ws.preview = None;
}

/// A click on a region while a step's profiles are picked: it joins them or is let go of (a Revolve's takes the
/// place of the one it had).
pub(super) fn toggle_profile(ws: &mut Workspace, region: u32) {
    let Some((step, _)) = ws.profile_edit else { return };
    let Some((_, mut regions)) = step_profiles(ws, step) else { return };
    if takes_one_profile(ws, step) {
        regions = vec![region];
    } else if let Some(k) = regions.iter().position(|r| *r == region) {
        regions.remove(k);
    } else {
        regions.push(region);
    }
    set_profiles(ws, step, &regions);
}

/// The × on a profile's chip (`usize::MAX`: on the one chip for all of them). While they're picked it lets go of what
/// it counts. Otherwise one of several goes, and the × on all there is starts the picking.
fn drop_profile(ws: &mut Workspace, step: usize, which: usize) {
    let editing = ws.profile_edit.is_some_and(|(s, _)| s == step);
    let one = takes_one_profile(ws, step);
    match step_profiles(ws, step) {
        Some((_, mut regions)) if !one && (editing || (regions.len() > 1 && which != usize::MAX)) => {
            if which == usize::MAX {
                regions.clear();
            } else if which < regions.len() {
                regions.remove(which);
            }
            set_profiles(ws, step, &regions);
        }
        _ if !editing => profile_edit(ws, step),
        _ => {}
    }
}

/// Profile ▸ Edit... and its Done: clicks in the view pick the step's profiles, each applied at once.
fn profile_edit(ws: &mut Workspace, step: usize) {
    if ws.profile_edit.take().is_some() {
        return;
    }
    match step_profiles(ws, step) {
        Some((sketch, _)) => ws.profile_edit = Some((step, sketch)),
        None => ws.toast("This step's profile is a face: pick it again by extruding the face"),
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod cut_tests {
    use super::super::offset_face;
    use super::*;
    use shapecraft_doc::ItemId;
    use std::sync::Arc;

    /// A failed step's "Fix…" ends with Done in its card, so the card shows whatever Preferences say.
    #[test]
    fn fix_shows_the_card_whatever_preferences_say() {
        let (mut ws, step) = opened_with_draft(Arc::new(shapecraft_kernel_occt::OcctKernel::new()));
        ws.settings.card_on_history_edit = false;
        ws.open_history_step(step);
        assert!(!step_card_shown(&ws));
        fix(&mut ws, step);
        assert!(ws.profile_edit.is_some() && step_card_shown(&ws));
    }

    #[test]
    fn a_card_brought_back_has_no_menu_open() {
        let (mut ws, step) = opened_with_draft(Arc::new(shapecraft_kernel_occt::OcctKernel::new()));
        ws.open_history_step(step);
        (ws.card.more, ws.card.popup) = (true, Some("result"));
        ws.card.toggle_hidden();
        assert!(!step_card_shown(&ws));
        ws.card.toggle_hidden();
        assert!(step_card_shown(&ws) && !ws.card.more && ws.card.popup.is_none());
    }

    /// Two 10 mm squares side by side in one sketch.
    fn two_squares() -> (shapecraft_engine::Session, u64) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Profiles");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [10, 10]})).unwrap();
        s.execute("rectangle", &json!({"corner": [20, 0], "opposite": [30, 10]})).unwrap();
        let sketch = s.active_sketch.unwrap().0;
        (s, sketch)
    }

    /// The first of two squares pulled up, its Extrude step open from History with its handles up.
    fn two_profiles() -> (Workspace, usize) {
        let (mut s, sketch) = two_squares();
        s.execute("extrude", &json!({"sketch": sketch, "region": 0, "distance": 10, "result": "new"})).unwrap();
        s.active_sketch = None;
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert!(has_handles(&ws, step));
        (ws, step)
    }

    fn picked(ws: &Workspace, step: usize) -> Vec<u32> {
        step_profiles(ws, step).unwrap().1
    }

    fn failed(ws: &Workspace, step: usize) -> bool {
        ws.session.all_steps()[step].error.is_some()
    }

    fn has_handles(ws: &Workspace, step: usize) -> bool {
        ws.tool.opened_step().is_some_and(|(i, _)| i == step)
    }

    #[test]
    fn a_profiles_cross_while_editing_removes_it_at_once() {
        let (mut ws, step) = two_profiles();
        profile_edit(&mut ws, step);
        toggle_profile(&mut ws, 1);
        assert_eq!(picked(&ws, step), [0, 1]);
        drop_profile(&mut ws, step, 0);
        assert_eq!(picked(&ws, step), [1]);
        drop_profile(&mut ws, step, 0);
        assert!(picked(&ws, step).is_empty() && failed(&ws, step) && ws.session.doc.bodies.is_empty());
        assert!(ws.profile_edit.is_some(), "still picking");
        step_tool(&mut ws);
        assert!(matches!(ws.tool, Tool::Idle), "no handles without a profile");
        toggle_profile(&mut ws, 1);
        step_tool(&mut ws);
        assert!(!failed(&ws, step) && has_handles(&ws, step));
    }

    #[test]
    fn an_emptied_extrudes_card_says_why() {
        let (mut ws, step) = two_profiles();
        assert_eq!(step_error(&ws, step), None);
        set_profiles(&mut ws, step, &[]);
        assert!(step_error(&ws, step).unwrap().contains("Pick at least one sketch profile"));
    }

    #[test]
    fn done_with_no_profile_keeps_the_step_empty() {
        let (mut ws, step) = two_profiles();
        profile_edit(&mut ws, step);
        drop_profile(&mut ws, step, 0);
        profile_edit(&mut ws, step);
        assert!(ws.profile_edit.is_none());
        assert!(picked(&ws, step).is_empty() && failed(&ws, step));
    }

    #[test]
    fn the_only_profiles_cross_outside_edit_starts_editing() {
        let (mut ws, step) = two_profiles();
        drop_profile(&mut ws, step, 0);
        assert_eq!(picked(&ws, step), [0]);
        assert!(ws.profile_edit.is_some());
    }

    #[test]
    fn one_of_two_profiles_goes_by_its_cross_outside_edit() {
        let (mut ws, step) = two_profiles();
        set_profiles(&mut ws, step, &[0, 1]);
        drop_profile(&mut ws, step, 0);
        assert_eq!(picked(&ws, step), [1]);
        assert!(ws.profile_edit.is_none());
    }

    #[test]
    fn a_shared_pills_cross_clears_only_while_editing() {
        let (mut ws, step) = two_profiles();
        set_profiles(&mut ws, step, &[0, 1]);
        drop_profile(&mut ws, step, usize::MAX);
        assert_eq!(picked(&ws, step), [0, 1]);
        assert!(ws.profile_edit.is_some());
        drop_profile(&mut ws, step, usize::MAX);
        assert!(picked(&ws, step).is_empty());
    }

    #[test]
    fn escape_with_no_profile_puts_the_step_back() {
        let (mut ws, step) = two_profiles();
        profile_edit(&mut ws, step);
        drop_profile(&mut ws, step, 0);
        step_tool(&mut ws);
        ws.escape();
        assert_eq!(picked(&ws, step), [0]);
        assert!(!failed(&ws, step) && ws.history.open.is_none() && ws.profile_edit.is_none());
    }

    #[test]
    fn escape_while_editing_cancels_the_step() {
        let (mut ws, step) = two_profiles();
        profile_edit(&mut ws, step);
        toggle_profile(&mut ws, 1);
        step_tool(&mut ws);
        ws.escape();
        assert_eq!(picked(&ws, step), [0]);
        assert!(ws.history.open.is_none() && ws.profile_edit.is_none());
    }

    #[test]
    fn undo_while_editing_brings_back_profile_and_handles() {
        let (mut ws, step) = two_profiles();
        profile_edit(&mut ws, step);
        toggle_profile(&mut ws, 1);
        drop_profile(&mut ws, step, 0);
        step_tool(&mut ws);
        assert!(matches!(&ws.tool, Tool::Extrude(t) if matches!(t.target, Target::Region { region: 1, .. })), "{:?}", ws.tool);
        ws.run("undo", json!({})).unwrap();
        step_tool(&mut ws);
        assert_eq!(picked(&ws, step), [0, 1]);
        assert!(matches!(&ws.tool, Tool::Extrude(t) if matches!(t.target, Target::Region { region: 0, .. })), "{:?}", ws.tool);
    }

    /// One frame of the whole window, so what ends with a card has ended.
    fn frame(ws: &mut Workspace) {
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1400.0, 900.0));
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        let mut out = egui::Context::default().run_ui(input, |ui| ws.ui(ui, None));
        out.textures_delta.clear();
    }

    #[test]
    fn return_while_editing_ends_the_picking_and_changes_nothing() {
        let (mut ws, step) = two_profiles();
        profile_edit(&mut ws, step);
        toggle_profile(&mut ws, 1);
        step_tool(&mut ws);
        let (depth, params) = (ws.session.undo_depth(), ws.session.all_steps()[step].entries[0].params.clone());
        ws.key(egui::Key::Enter, egui::Modifiers::NONE);
        assert_eq!(ws.session.undo_depth(), depth, "no edit of its own");
        assert_eq!(ws.session.all_steps()[step].entries[0].params, params);
        assert!(ws.profile_edit.is_none(), "picking is done");
        assert_eq!(ws.history.open, Some(step), "the card stays, as with the row's Done");
    }

    #[test]
    fn return_while_editing_keeps_a_variable_distance() {
        let (mut s, sketch) = two_squares();
        s.execute("set_variable", &json!({"name": "h", "value": 10})).unwrap();
        s.execute("extrude", &json!({"sketch": sketch, "region": 0, "distance": "h", "result": "new"})).unwrap();
        s.active_sketch = None;
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        profile_edit(&mut ws, step);
        ws.key(egui::Key::Enter, egui::Modifiers::NONE);
        assert_eq!(ws.session.all_steps()[step].entries[0].params["distance"], json!("h"));
        assert!(ws.profile_edit.is_none() && ws.search.is_none());
    }

    #[test]
    fn return_with_no_profile_left_ends_the_picking_without_search() {
        let (mut ws, step) = two_profiles();
        profile_edit(&mut ws, step);
        drop_profile(&mut ws, step, 0);
        step_tool(&mut ws);
        ws.key(egui::Key::Enter, egui::Modifiers::NONE);
        assert!(ws.profile_edit.is_none() && ws.search.is_none());
    }

    #[test]
    fn undoing_the_step_itself_ends_the_picking() {
        let (mut ws, step) = two_profiles();
        profile_edit(&mut ws, step);
        frame(&mut ws);
        assert!(ws.profile_edit.is_some());
        ws.run("undo", json!({})).unwrap();
        assert!(ws.session.all_steps().get(step).is_none());
        frame(&mut ws);
        assert!(ws.profile_edit.is_none());
    }

    #[test]
    fn escape_after_fix_on_the_open_step_puts_it_back() {
        let (mut ws, step) = two_profiles();
        profile_edit(&mut ws, step);
        drop_profile(&mut ws, step, 0);
        step_tool(&mut ws);
        fix(&mut ws, step);
        ws.escape();
        assert_eq!(picked(&ws, step), [0]);
    }

    #[test]
    fn a_revolve_steps_profile_is_replaced_not_removed() {
        let (mut s, sketch) = two_squares();
        s.execute("revolve", &json!({"sketch": sketch, "region": 0, "axis": "v"})).unwrap();
        s.active_sketch = None;
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        profile_edit(&mut ws, step);
        toggle_profile(&mut ws, 1);
        drop_profile(&mut ws, step, 0);
        let p = ws.session.all_steps()[step].entries[0].params.clone();
        assert!(p["region"] == json!(1) && p.get("regions").is_none(), "{p}");
        assert!(!failed(&ws, step) && ws.profile_edit.is_some());
    }

    /// #89: a fillet's Edge ▸ Edit... rolls the model back to before the fillet with its edge picked; another edge
    /// added and Done rebuild the fillet on both, as one step that a single undo takes back. Escape changes nothing.
    #[test]
    fn a_fillets_edges_are_picked_again() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Fillet edges");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 20, "result": "new"})).unwrap();
        let body = s.doc.bodies[0].id;
        s.execute("fillet", &json!({"body": body.0, "edges": [0], "radius": 2})).unwrap();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        let faces = |ws: &Workspace| ws.session.doc.bodies[0].mesh.triangle_faces.iter().max().map_or(0, |m| m + 1);
        let filleted = faces(&ws);
        ws.open_history_step(step);
        let depth = ws.session.undo_depth();

        // Escape: nothing changes.
        edge_begin(&mut ws, step);
        assert!(ws.edge_edit.is_some());
        assert!(faces(&ws) < filleted, "rolled back to the plain box: {} faces", faces(&ws));
        assert_eq!(ws.session.selection, vec![shapecraft_doc::Pick::Edge { body, edge: 0 }]);
        ws.escape();
        assert!(ws.edge_edit.is_none() && faces(&ws) == filleted && ws.session.undo_depth() == depth);
        assert_eq!(ws.history.open, Some(step));

        // Another edge, then Done.
        edge_begin(&mut ws, step);
        ws.edge_edit.as_mut().unwrap().edges.push(5);
        edge_end(&mut ws, true);
        assert!(ws.edge_edit.is_none() && !ws.session.at_breakpoint());
        let edges = ws.session.all_steps()[step].entries[0].params["edges"].clone();
        assert_eq!(edges, json!([0, 5]));
        assert!(faces(&ws) > filleted, "two edges rounded: {} faces", faces(&ws));
        assert_eq!(ws.session.undo_depth(), depth + 1, "one step");
        let _ = ws.run("undo", json!({}));
        assert_eq!(faces(&ws), filleted);
    }

    /// #115: an Extrude step opened from History comes up as the tool on the canvas; a pull edits the step, Cancel
    /// takes the edit back, Done keeps it.
    #[test]
    fn an_opened_extrude_step_is_pulled_on_the_canvas() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Step on canvas");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10, "result": "new"})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        let top = |ws: &Workspace| ws.session.doc.bodies[0].mesh.positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
        for keep in [false, true] {
            ws.open_history_step(step);
            step_tool(&mut ws);
            let Tool::Extrude(t) = &ws.tool else { panic!("no tool: {:?}", ws.tool) };
            assert_eq!(t.step.map(|s| s.0), Some(step));
            assert!((t.distance - 10.0).abs() < 1e-9);
            let t = ExtrudeTool { distance: 15.0, ..t.clone() };
            ws.apply_extrude(&t);
            assert!((top(&ws) - 15.0).abs() < 1e-4, "pulled to 15: {}", top(&ws));
            if keep {
                ws.finish_live();
                assert!((top(&ws) - 15.0).abs() < 1e-4);
            } else {
                ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel);
                assert!((top(&ws) - 10.0).abs() < 1e-4, "Cancel takes it back: {}", top(&ws));
            }
            assert!(matches!(ws.tool, Tool::Idle) && ws.history.open.is_none());
        }
    }

    /// A 20 × 20 profile pulled 10 with a draft of 5, its step opened on the canvas.
    fn opened_with_draft(kernel: Arc<dyn shapecraft_kernel::Kernel>) -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(kernel, "Draft step");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10, "draft": 5, "result": "new"}))
            .unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        (ws, step)
    }

    fn extrude_tool(ws: &Workspace) -> ExtrudeTool {
        let Tool::Extrude(t) = &ws.tool else { panic!("no extrude tool: {:?}", ws.tool) };
        t.clone()
    }

    /// The step's distance and draft.
    fn pull_of(ws: &Workspace, step: usize) -> (f64, f64) {
        let p = &ws.session.all_steps()[step].entries[0].params;
        (p["distance"].as_f64().unwrap(), p["draft"].as_f64().unwrap())
    }

    #[test]
    fn an_opened_step_brings_its_draft() {
        let (ws, _) = opened_with_draft(Arc::new(shapecraft_kernel_occt::OcctKernel::new()));
        assert_eq!(extrude_tool(&ws).draft, 5.0);
    }

    #[test]
    fn return_keeps_a_pull_and_closes_the_card() {
        let (mut ws, step) = opened_with_draft(Arc::new(shapecraft_kernel_occt::OcctKernel::new()));
        let t = ExtrudeTool { distance: 15.0, draft_active: false, ..extrude_tool(&ws) };
        assert!(ws.apply_extrude(&t));
        ws.key(egui::Key::Enter, egui::Modifiers::NONE);
        assert_eq!(pull_of(&ws, step), (15.0, 5.0));
        assert!(matches!(ws.tool, Tool::Idle) && ws.history.open.is_none());
    }

    #[test]
    fn return_on_a_typed_value_applies_it_and_keeps_the_card() {
        let (mut ws, step) = opened_with_draft(Arc::new(shapecraft_kernel_occt::OcctKernel::new()));
        ws.numeric = Some("12".into());
        ws.key(egui::Key::Enter, egui::Modifiers::NONE);
        assert_eq!(pull_of(&ws, step).0, 12.0);
        assert_eq!(ws.history.open, Some(step), "the first Return only takes the value");
        ws.key(egui::Key::Enter, egui::Modifiers::NONE);
        assert!(ws.history.open.is_none(), "the second closes the card");
    }

    /// Return typed into a card field saves the field; the same Return doesn't also close the card.
    #[test]
    fn return_in_a_card_field_saves_it_and_keeps_the_card() {
        let (mut ws, step) = opened_with_draft(Arc::new(shapecraft_kernel_occt::OcctKernel::new()));
        let ctx = egui::Context::default();
        let frame = |ws: &mut Workspace, events: Vec<egui::Event>| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0)));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| ws.ui(ui, None));
            out.textures_delta.clear();
        };
        frame(&mut ws, Vec::new());
        assert!(ws.card.edit("distance"));
        frame(&mut ws, Vec::new());
        frame(&mut ws, vec![egui::Event::Text("12".into())]);
        let enter =
            egui::Event::Key { key: egui::Key::Enter, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(&mut ws, vec![enter]);
        frame(&mut ws, Vec::new());
        assert_eq!(pull_of(&ws, step).0, 12.0);
        assert_eq!(ws.history.open, Some(step), "the card stays");
        assert!(ws.search.is_none());
    }

    /// A value typed in the card and saved with Return, then Escape: the step goes back to how it was opened.
    #[test]
    fn escape_after_return_in_a_card_field_takes_the_value_back() {
        let (mut ws, step) = opened_with_draft(Arc::new(shapecraft_kernel_occt::OcctKernel::new()));
        let ctx = egui::Context::default();
        let frame = |ws: &mut Workspace, events: Vec<egui::Event>| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0)));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| ws.ui(ui, None));
            out.textures_delta.clear();
        };
        let key = |key| egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers: egui::Modifiers::NONE };
        frame(&mut ws, Vec::new());
        assert!(ws.card.edit("distance"));
        frame(&mut ws, Vec::new());
        frame(&mut ws, vec![egui::Event::Text("12".into())]);
        frame(&mut ws, vec![key(egui::Key::Enter)]);
        frame(&mut ws, Vec::new());
        assert_eq!(pull_of(&ws, step).0, 12.0, "Return saved it");
        frame(&mut ws, vec![key(egui::Key::Escape)]);
        frame(&mut ws, Vec::new());
        assert_eq!(pull_of(&ws, step), (10.0, 5.0));
        assert_eq!(ws.history.open, None, "the card closes");
    }

    /// A step that opens as a card only (no tool on the canvas): Escape takes its card edits back too.
    #[test]
    fn escape_takes_back_a_card_only_steps_edits() {
        let (mut ws, step) = opened_with_draft(Arc::new(shapecraft_kernel_occt::OcctKernel::new()));
        ws.tool = Tool::Idle;
        ws.card.step_tool_for = Some((step, u64::MAX));
        apply(&mut ws, Source::Step(step), "distance", json!(12));
        apply(&mut ws, Source::Step(step), "draft", json!(2));
        assert_eq!(pull_of(&ws, step), (12.0, 2.0));
        ws.escape();
        assert_eq!(pull_of(&ws, step), (10.0, 5.0));
        assert_eq!(ws.history.open, None);
    }

    /// The canvas tool lets go and comes back while the card is open (picking the profile again takes over from it):
    /// Escape still goes back to how the step was opened.
    #[test]
    fn escape_takes_back_edits_from_before_the_tool_came_back() {
        let (mut ws, step) = opened_with_draft(Arc::new(shapecraft_kernel_occt::OcctKernel::new()));
        apply(&mut ws, Source::Step(step), "distance", json!(12));
        ws.tool = Tool::Idle;
        step_tool(&mut ws);
        assert!(ws.tool.opened_step().is_some(), "the tool is back");
        ws.escape();
        assert_eq!(pull_of(&ws, step), (10.0, 5.0));
        assert_eq!(ws.history.open, None);
    }

    #[test]
    fn a_draft_typed_as_an_expression_still_opens_the_step() {
        let (mut ws, step) = opened_with_draft(Arc::new(shapecraft_kernel_occt::OcctKernel::new()));
        apply(&mut ws, Source::Step(step), "draft", json!("4 + 3"));
        step_tool(&mut ws);
        assert_eq!(extrude_tool(&ws).draft, 7.0, "the handle follows");
        ws.finish_live();
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert_eq!(extrude_tool(&ws).draft, 7.0);
        let t = ExtrudeTool { distance: 15.0, ..extrude_tool(&ws) };
        assert!(ws.apply_extrude(&t));
        assert_eq!(ws.session.all_steps()[step].entries[0].params["draft"], json!("4 + 3"), "a pull keeps the expression");
    }

    #[test]
    fn the_canvas_changes_only_the_value_it_worked_on() {
        let (mut ws, step) = opened_with_draft(Arc::new(shapecraft_kernel_occt::OcctKernel::new()));
        // (Each time the tool's other value is off, to show it isn't sent.)
        let t = ExtrudeTool { draft: -10.0, draft_active: true, distance: 11.0, ..extrude_tool(&ws) };
        assert!(ws.apply_extrude(&t));
        assert_eq!(pull_of(&ws, step), (10.0, -10.0));
        let t = ExtrudeTool { distance: 15.0, draft: 1.0, draft_active: false, ..extrude_tool(&ws) };
        assert!(ws.apply_extrude(&t));
        assert_eq!(pull_of(&ws, step), (15.0, -10.0));
        let t = ExtrudeTool { draft: 0.0, draft_active: true, ..extrude_tool(&ws) };
        assert!(ws.apply_extrude(&t));
        assert_eq!(pull_of(&ws, step), (15.0, 0.0), "back to straight walls");
        ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel);
        assert_eq!(pull_of(&ws, step), (10.0, 5.0), "Cancel takes it all back");
    }

    #[test]
    fn a_typed_draft_the_step_cant_take_leaves_the_handle() {
        // (The Rust kernel refuses a draft that closes the profile.)
        let (mut ws, step) = opened_with_draft(shapecraft_kernels::make("rust").unwrap());
        ws.tool = Tool::Extrude(ExtrudeTool { draft_active: true, ..extrude_tool(&ws) });
        ws.numeric = Some("60".into());
        ws.commit_tool();
        step_tool(&mut ws);
        assert_eq!(extrude_tool(&ws).draft, 5.0);
        assert_eq!(pull_of(&ws, step), (10.0, 5.0));
    }

    /// A step that takes long to rebuild lands later: the handle shows the new angle meanwhile and after, so Return
    /// doesn't put the old one back.
    #[test]
    fn a_draft_that_lands_later_stays() {
        let (mut ws, step) = opened_with_draft(Arc::new(shapecraft_kernel_occt::OcctKernel::new()));
        ws.heavy_wait = std::time::Duration::ZERO;
        let land = |ws: &mut Workspace| {
            assert!(ws.working.is_some(), "it goes on in the background");
            step_tool(ws);
            let meanwhile = extrude_tool(ws).draft;
            let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while ws.poll_working(&egui::Context::default()) && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            step_tool(ws);
            meanwhile
        };
        ws.tool = Tool::Extrude(ExtrudeTool { draft_active: true, ..extrude_tool(&ws) });
        ws.numeric = Some("20".into());
        ws.commit_tool();
        assert_eq!(land(&mut ws), 20.0, "no jump back while it works");
        assert_eq!((extrude_tool(&ws).draft, pull_of(&ws, step).1), (20.0, 20.0));
        ws.commit_tool();
        land(&mut ws);
        assert_eq!(pull_of(&ws, step).1, 20.0, "Return keeps it");
        apply(&mut ws, Source::Step(step), "draft", json!(12));
        land(&mut ws);
        assert_eq!((extrude_tool(&ws).draft, pull_of(&ws, step).1), (12.0, 12.0), "the card's too");
        apply(&mut ws, Source::Step(step), "distance", json!(14));
        land(&mut ws);
        assert_eq!((extrude_tool(&ws).distance, pull_of(&ws, step).0), (14.0, 14.0), "and the card's distance");
        ws.commit_tool();
        land(&mut ws);
        assert_eq!(pull_of(&ws, step).0, 14.0, "Return keeps it");
    }

    /// The running tool's card: a draft that can't be built leaves the handle, so the next pull works.
    #[test]
    fn a_draft_the_card_is_refused_leaves_the_handle() {
        let mut s = shapecraft_engine::Session::new(shapecraft_kernels::make("rust").unwrap(), "Refused draft");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        let sketch = s.active_sketch.take().unwrap();
        s.selection = vec![shapecraft_doc::Pick::Region { sketch, region: 0 }];
        let t = ExtrudeTool { distance: 10.0, ..ExtrudeTool::from_selection(&s, None).unwrap() };
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        assert!(ws.apply_extrude(&t));
        for (asked, shown) in [(5, 5.0), (60, 5.0)] {
            let t = Box::new(extrude_tool(&ws));
            apply(&mut ws, Source::Tool(t), "draft", json!(asked));
            assert_eq!(extrude_tool(&ws).draft, shown, "asked for {asked}");
        }
        let t = ExtrudeTool { distance: 11.0, ..extrude_tool(&ws) };
        assert!(ws.apply_extrude(&t));
    }

    #[test]
    fn the_cards_draft_moves_the_handle() {
        let (mut ws, step) = opened_with_draft(shapecraft_kernels::make("rust").unwrap());
        apply(&mut ws, Source::Step(step), "draft", json!(8));
        step_tool(&mut ws);
        assert_eq!((extrude_tool(&ws).draft, pull_of(&ws, step).1), (8.0, 8.0));
        apply(&mut ws, Source::Step(step), "draft", json!(60));
        step_tool(&mut ws);
        assert_eq!((extrude_tool(&ws).draft, pull_of(&ws, step).1), (8.0, 8.0), "one that can't be built moves nothing");
    }

    /// The number the step's card shows for `key`.
    fn card_value(ws: &Workspace, step: usize, key: &str) -> Option<f64> {
        step_rows(ws, step)?.1.into_iter().find_map(|r| match r {
            Row::Number(_, k, _, v, _) if k == key => Some(v),
            _ => None,
        })
    }

    /// While an opened Extrude's distance handle is held, the card's Distance shows the pull.
    #[test]
    fn the_cards_distance_follows_a_held_handle() {
        let (mut ws, step) = opened_with_draft(shapecraft_kernels::make("rust").unwrap());
        step_tool(&mut ws);
        let start = extrude_tool(&ws).distance;
        ws.tool = Tool::Extrude(ExtrudeTool { distance: 23.0, dragging: Some((egui::pos2(0.0, 0.0), start)), ..extrude_tool(&ws) });
        assert_eq!(card_value(&ws, step, "distance"), Some(23.0), "the pull shows while held");
        assert_eq!(pull_of(&ws, step).0, start, "nothing committed while held");
    }

    /// While an opened Extrude's draft handle is held, the card's Draft Angle shows it.
    #[test]
    fn the_cards_draft_follows_a_held_handle() {
        let (mut ws, step) = opened_with_draft(shapecraft_kernels::make("rust").unwrap());
        step_tool(&mut ws);
        let start = extrude_tool(&ws).draft;
        ws.tool = Tool::Extrude(ExtrudeTool { draft: 12.0, drafting: Some((egui::pos2(0.0, 0.0), start)), ..extrude_tool(&ws) });
        assert_eq!(card_value(&ws, step, "draft"), Some(12.0), "the draft shows while held");
        assert_eq!(pull_of(&ws, step).1, start, "nothing committed while held");
    }

    #[test]
    fn the_cards_distance_moves_the_handle() {
        let (mut ws, step) = opened_with_draft(shapecraft_kernels::make("rust").unwrap());
        apply(&mut ws, Source::Step(step), "distance", json!(15));
        step_tool(&mut ws);
        assert_eq!((extrude_tool(&ws).distance, pull_of(&ws, step).0), (15.0, 15.0));
        apply(&mut ws, Source::Step(step), "distance", json!(0));
        step_tool(&mut ws);
        assert_eq!((extrude_tool(&ws).distance, pull_of(&ws, step).0), (15.0, 15.0), "one that can't be built moves nothing");
    }

    /// A distance typed into the card and finished with Return stays: Return doesn't also finish the canvas tool with
    /// the value it had.
    #[test]
    fn a_distance_typed_in_the_card_stays_after_return() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let (mut ws, step) = opened_with_draft(Arc::new(shapecraft_kernel_occt::OcctKernel::new()));
            let ctx = egui::Context::default();
            let run = |ws: &mut Workspace, events: Vec<egui::Event>| {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1400.0, 900.0))),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| ws.ui(ui, None));
                out.textures_delta.clear();
            };
            run(&mut ws, Vec::new());
            ws.card.editing = Some(("distance", "15".into(), true));
            run(&mut ws, Vec::new());
            let enter = [true, false]
                .map(|pressed| egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .to_vec();
            run(&mut ws, enter);
            let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while ws.poll_working(&ctx) && std::time::Instant::now() < until {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            run(&mut ws, Vec::new());
            let _ = tx.send((pull_of(&ws, step).0, extrude_tool(&ws).distance));
        });
        let (pulled, handle) = rx.recv_timeout(std::time::Duration::from_secs(60)).expect("frames kept running");
        assert_eq!(pulled, 15.0, "the step keeps the typed distance");
        assert_eq!(handle, 15.0, "and the handle shows it");
    }

    /// A running Extrude's card: a distance typed and finished with Return applies it and finishes the tool, as Done.
    #[test]
    fn return_in_a_running_tools_card_applies_and_finishes() {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Running card");
            s.execute("sketch", &json!({"plane": "xy"})).unwrap();
            s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
            let sketch = s.active_sketch.take().unwrap();
            s.selection = vec![shapecraft_doc::Pick::Region { sketch, region: 0 }];
            let t = ExtrudeTool { distance: 10.0, ..ExtrudeTool::from_selection(&s, None).unwrap() };
            let mut ws = Workspace::new(s, crate::settings::Settings::default());
            ws.tool = Tool::Extrude(t.clone());
            assert!(ws.apply_extrude(&t));
            ws.options_menu = Some(egui::pos2(400.0, 300.0));
            let ctx = egui::Context::default();
            let run = |ws: &mut Workspace, events: Vec<egui::Event>| {
                let input = egui::RawInput {
                    screen_rect: Some(Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1400.0, 900.0))),
                    events,
                    ..Default::default()
                };
                let mut out = ctx.run_ui(input, |ui| ws.ui(ui, None));
                out.textures_delta.clear();
            };
            run(&mut ws, Vec::new());
            ws.card.editing = Some(("distance", "12".into(), true));
            run(&mut ws, Vec::new());
            let enter = [true, false]
                .map(|pressed| egui::Event::Key {
                    key: egui::Key::Enter,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                })
                .to_vec();
            run(&mut ws, enter);
            run(&mut ws, Vec::new());
            let last = ws.session.all_steps().last().map(|h| h.entries[0].params["distance"].as_f64());
            let _ = tx.send((matches!(ws.tool, Tool::Idle), last));
        });
        let (idle, last) = rx.recv_timeout(std::time::Duration::from_secs(60)).expect("the frame thread finished");
        assert_eq!(last, Some(Some(12.0)), "Return applied the typed distance");
        assert!(idle, "and finished the tool");
    }

    #[test]
    fn a_dragged_arrow_keeps_its_distance() {
        let (mut ws, step) = opened_with_draft(shapecraft_kernels::make("rust").unwrap());
        ws.tool = Tool::Extrude(ExtrudeTool { distance: 13.0, dragging: Some((egui::pos2(0.0, 0.0), 10.0)), ..extrude_tool(&ws) });
        step_tool(&mut ws);
        assert_eq!((extrude_tool(&ws).distance, pull_of(&ws, step).0), (13.0, 10.0), "the drag isn't pulled back");
    }

    /// #115 (follow-up): while an Extrude step is open, the view shows each pull as it lands, and after a Cancel the
    /// next step opened (a Fillet) comes up on the canvas too.
    #[test]
    fn a_pulled_step_shows_and_the_next_step_still_opens() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Steps in a row");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10, "result": "new"})).unwrap();
        let body = s.doc.bodies[0].id;
        s.execute("fillet", &json!({"body": body.0, "edges": [0], "radius": 2})).unwrap();
        s.selection.clear();
        let fillet = s.all_steps().len() - 1;
        let extrude = fillet - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        let top = |d: &shapecraft_doc::Document| d.bodies[0].mesh.positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
        ws.open_history_step(extrude);
        step_tool(&mut ws);
        ws.update_preview();
        let Tool::Extrude(t) = &ws.tool else { panic!("no extrude tool: {:?}", ws.tool) };
        let t = ExtrudeTool { distance: 15.0, ..t.clone() };
        ws.apply_extrude(&t);
        ws.update_preview();
        assert!((top(&ws.shown_doc()) - 15.0).abs() < 1e-4, "the view shows the pull: {}", top(&ws.shown_doc()));
        ws.escape();
        assert!((top(&ws.session.doc) - 10.0).abs() < 1e-4, "Cancel takes it back");
        ws.open_history_step(fillet);
        step_tool(&mut ws);
        assert!(matches!(&ws.tool, Tool::Fillet(f) if f.step.map(|s| s.0) == Some(fillet)), "the fillet opens: {:?}", ws.tool);
    }

    /// A 20×20 box extruded 10 with a fillet after it; the Extrude opened from History. Returns its step.
    fn extrude_opened() -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Pull");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10, "result": "new"})).unwrap();
        let body = s.doc.bodies[0].id;
        s.execute("fillet", &json!({"body": body.0, "edges": [0], "radius": 2})).unwrap();
        s.selection.clear();
        let extrude = s.all_steps().len() - 2;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(extrude);
        step_tool(&mut ws);
        (ws, extrude)
    }

    fn top(d: &shapecraft_doc::Document) -> f32 {
        d.bodies[0].mesh.positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max)
    }

    fn body_volume(ws: &Workspace, d: &shapecraft_doc::Document) -> f64 {
        ws.session.kernel.mass_props(&d.bodies[0].shape).unwrap().volume
    }

    /// Frames go by until no step preview is still being worked out.
    fn settle(ws: &mut Workspace) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        loop {
            ws.now += 0.1;
            ws.update_preview();
            if !ws.preview_pending() || std::time::Instant::now() > until {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn finish_working(ws: &mut Workspace) {
        let ctx = egui::Context::default();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while ws.poll_working(&ctx) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    fn hold(t: ExtrudeTool, distance: f64) -> Tool {
        Tool::Extrude(ExtrudeTool { distance, dragging: Some((pos2(0.0, 0.0), 10.0)), ..t })
    }

    #[test]
    fn step_edit_sends_what_release_sends() {
        let (mut ws, extrude) = extrude_opened();
        let t = ExtrudeTool { distance: 15.0, ..extrude_tool(&ws) };
        ws.tool = Tool::Extrude(t.clone());
        assert_eq!(ws.tool.step_edit(), Some((extrude, json!({"distance": 15.0}))));
        ws.tool = Tool::Extrude(ExtrudeTool { draft_active: true, draft: 5.0, ..t });
        assert_eq!(ws.tool.step_edit(), Some((extrude, json!({"draft": 5.0}))));
        ws.tool = Tool::Idle;
        assert_eq!(ws.tool.step_edit(), None);
    }

    /// Pulling an Extrude opened from History shows the pull before release; release is one undo step.
    #[test]
    fn a_held_history_extrude_shows_the_pull_before_release() {
        let (mut ws, _) = extrude_opened();
        let undo = ws.session.undo_depth();
        ws.tool = hold(extrude_tool(&ws), 15.0);
        settle(&mut ws);
        assert!((top(&ws.shown_doc()) - 15.0).abs() < 1e-4, "the pull shows: {}", top(&ws.shown_doc()));
        assert!((top(&ws.session.doc) - 10.0).abs() < 1e-4, "nothing committed while held");
        ws.tool = hold(extrude_tool(&ws), 16.0);
        settle(&mut ws);
        assert!((top(&ws.shown_doc()) - 16.0).abs() < 1e-4, "the next pull shows: {}", top(&ws.shown_doc()));
        assert_eq!(ws.session.undo_depth(), undo);
        let t = ExtrudeTool { dragging: None, ..extrude_tool(&ws) };
        ws.tool = Tool::Extrude(t.clone());
        assert!(ws.apply_extrude(&t));
        finish_working(&mut ws);
        assert_eq!(ws.session.undo_depth(), undo + 1, "the whole pull is one undo step");
        assert!((top(&ws.session.doc) - 16.0).abs() < 1e-4);
        ws.session.execute("undo", &json!({})).unwrap();
        assert!((top(&ws.session.doc) - 10.0).abs() < 1e-4);
    }

    /// The highest point of the green the view would draw.
    fn green_top(ws: &Workspace) -> Option<f64> {
        ws.shown_look().map(|(_, l)| l.made.iter().flatten().fold(f64::MIN, |h, p| h.max(p.z)))
    }

    /// The opened Extrude in History, its look worked out, held at 15.
    fn held_at_15() -> (Workspace, usize) {
        let (mut ws, extrude) = extrude_opened();
        ws.show_history = true;
        ws.refresh_step_look(&egui::Context::default());
        assert!((green_top(&ws).unwrap() - 10.0).abs() < 1e-3, "green before the pull: {:?}", green_top(&ws));
        ws.tool = hold(extrude_tool(&ws), 15.0);
        settle(&mut ws);
        (ws, extrude)
    }

    /// Pulling an Extrude opened from History: its green follows the pull before release.
    #[test]
    fn a_held_history_extrude_tints_the_pull_green() {
        let (ws, extrude) = held_at_15();
        assert_eq!(ws.shown_look().map(|(s, _)| s), Some(extrude));
        assert!((green_top(&ws).unwrap() - 15.0).abs() < 1e-3, "the green follows the pull: {:?}", green_top(&ws));
        assert!((top(&ws.session.doc) - 10.0).abs() < 1e-4, "nothing committed while held");
    }

    /// A pull whose rebuild fails keeps the green from before it.
    #[test]
    fn a_failed_pull_keeps_the_green_from_before() {
        let (mut ws, _) = held_at_15();
        let p = ws.preview.take().unwrap();
        ws.preview =
            Some(crate::workspace::Preview::new(p.key, p.computed_at, Err(shapecraft_engine::EngineError::BadParams("no".into()))));
        assert!((green_top(&ws).unwrap() - 10.0).abs() < 1e-3, "the green from before: {:?}", green_top(&ws));
    }

    /// Another History row hovered mid-pull shows that row, not the pulled step.
    #[test]
    fn hovering_another_step_mid_pull_shows_that_step() {
        let (mut ws, extrude) = held_at_15();
        ws.history.hovered = Some((extrude + 1, ws.now));
        ws.refresh_step_look(&egui::Context::default());
        assert_ne!(ws.shown_look().map(|(s, _)| s), Some(extrude));
    }

    /// A new step preview waits 80 ms after the last one landed.
    #[test]
    fn step_previews_wait_80_ms() {
        let (mut ws, _) = extrude_opened();
        ws.tool = hold(extrude_tool(&ws), 15.0);
        settle(&mut ws);
        let landed = ws.now;
        ws.tool = hold(extrude_tool(&ws), 16.0);
        ws.now = landed + 0.05;
        ws.update_preview();
        assert!((top(&ws.shown_doc()) - 15.0).abs() < 1e-4, "too soon: {}", top(&ws.shown_doc()));
        ws.now = landed + 0.09;
        ws.update_preview();
        while ws.preview_pending() {
            std::thread::sleep(std::time::Duration::from_millis(5));
            ws.update_preview();
        }
        assert!((top(&ws.shown_doc()) - 16.0).abs() < 1e-4, "after 80 ms: {}", top(&ws.shown_doc()));
    }

    /// A pull held back by the 80 ms gap keeps frames coming, so the model catches up while the pointer rests.
    #[test]
    fn a_held_back_step_preview_keeps_frames_coming() {
        let (mut ws, _) = extrude_opened();
        ws.tool = hold(extrude_tool(&ws), 15.0);
        settle(&mut ws);
        let landed = ws.now;
        ws.tool = hold(extrude_tool(&ws), 16.0);
        ws.now = landed + 0.05;
        ws.update_preview();
        assert!(ws.preview_pending(), "a frame is asked for once the gap is over");
        let t = ExtrudeTool { dragging: None, ..extrude_tool(&ws) };
        ws.tool = Tool::Extrude(t);
        ws.update_preview();
        assert!(!ws.preview_pending(), "let go, nothing is due");
    }

    #[test]
    fn a_held_history_fillet_and_shell_show_the_pull() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Pull");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 20, "result": "new"})).unwrap();
        let body = s.doc.bodies[0].id;
        s.execute("fillet", &json!({"body": body.0, "edges": [0], "radius": 2})).unwrap();
        let top_face = (0..s.kernel.face_count(&s.doc.bodies[0].shape).unwrap())
            .find(|&f| s.kernel.face_plane(&s.doc.bodies[0].shape, f).unwrap().is_some_and(|p| p.normal.z > 0.99))
            .unwrap();
        s.execute("shell", &json!({"body": body.0, "faces": [top_face], "thickness": 1})).unwrap();
        s.selection.clear();
        let steps = s.all_steps().len();
        let mut ws = Workspace::new(s, crate::settings::Settings::default());

        ws.open_history_step(steps - 2);
        step_tool(&mut ws);
        let Tool::Fillet(f) = ws.tool.clone() else { panic!("no fillet tool: {:?}", ws.tool) };
        ws.tool = Tool::Fillet(FilletTool { radius: 3.0, dragging: Some((pos2(0.0, 0.0), 2.0)), ..f.clone() });
        settle(&mut ws);
        let (shown, now) = (body_volume(&ws, &ws.shown_doc()), body_volume(&ws, &ws.session.doc));
        assert!(shown < now - 1e-3, "a bigger fillet shows: {shown} vs {now}");
        ws.tool = Tool::Fillet(FilletTool { radius: 50.0, dragging: Some((pos2(0.0, 0.0), 2.0)), ..f });
        settle(&mut ws);
        assert!(ws.has_live_preview(), "past the limit, the biggest that worked shows");
        ws.escape();

        ws.open_history_step(steps - 1);
        step_tool(&mut ws);
        let Tool::Shell(sh) = ws.tool.clone() else { panic!("no shell tool: {:?}", ws.tool) };
        ws.tool = Tool::Shell(crate::workspace::tools::ShellTool { thickness: 2.0, dragging: Some((pos2(0.0, 0.0), 1.0)), ..sh });
        settle(&mut ws);
        let (shown, now) = (body_volume(&ws, &ws.shown_doc()), body_volume(&ws, &ws.session.doc));
        assert!(shown > now + 1e-3, "a thicker shell shows: {shown} vs {now}");
    }

    /// A release that rebuilds in the background keeps the pull on screen until it lands, and grabbing the handle
    /// meanwhile starts no other rebuild.
    #[test]
    fn a_release_rebuilding_keeps_the_pull_shown() {
        let (mut ws, _) = extrude_opened();
        ws.tool = hold(extrude_tool(&ws), 15.0);
        settle(&mut ws);
        ws.heavy_wait = std::time::Duration::ZERO;
        let t = ExtrudeTool { dragging: None, ..extrude_tool(&ws) };
        ws.tool = Tool::Extrude(t.clone());
        assert!(ws.apply_extrude(&t));
        assert!(ws.working.is_some(), "the release rebuilds in the background");
        ws.update_preview();
        assert!((top(&ws.shown_doc()) - 15.0).abs() < 1e-4, "the pull stays shown: {}", top(&ws.shown_doc()));
        ws.tool = hold(extrude_tool(&ws), 17.0);
        ws.now += 1.0;
        ws.update_preview();
        assert!(!ws.preview_pending(), "no rebuild starts meanwhile");
        assert!((top(&ws.shown_doc()) - 15.0).abs() < 1e-4, "{}", top(&ws.shown_doc()));
        finish_working(&mut ws);
        ws.tool = Tool::Extrude(ExtrudeTool { dragging: None, ..extrude_tool(&ws) });
        ws.update_preview();
        assert!(ws.preview.is_none());
        assert!((top(&ws.session.doc) - 15.0).abs() < 1e-4, "{}", top(&ws.session.doc));
    }

    #[test]
    fn cancel_mid_pull_shows_the_step_as_it_was() {
        let (mut ws, _) = extrude_opened();
        ws.tool = hold(extrude_tool(&ws), 15.0);
        ws.update_preview();
        ws.escape();
        settle(&mut ws);
        assert!(ws.preview.is_none() && ws.preview_job.is_none());
        assert!((top(&ws.shown_doc()) - 10.0).abs() < 1e-4, "{}", top(&ws.shown_doc()));
    }

    /// #115: in a project just opened (nothing rebuilt yet this session), Fillet and Shell steps still come up on
    /// the canvas with their arrows.
    #[test]
    fn steps_open_on_the_canvas_in_a_project_just_opened() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Opened");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10, "result": "new"})).unwrap();
        let body = s.doc.bodies[0].id;
        s.execute("fillet", &json!({"body": body.0, "edges": [0], "radius": 2})).unwrap();
        let top = (0..s.kernel.face_count(&s.doc.bodies[0].shape).unwrap())
            .find(|&f| s.kernel.face_plane(&s.doc.bodies[0].shape, f).unwrap().is_some_and(|p| p.normal.z > 0.99))
            .unwrap();
        s.execute("shell", &json!({"body": body.0, "faces": [top], "thickness": 1})).unwrap();
        let steps = s.all_steps().len();
        let opened = shapecraft_engine::Session::with_document(s.kernel.clone(), s.doc.clone(), None);
        let mut ws = Workspace::new(opened, crate::settings::Settings::default());
        ws.open_history_step(steps - 2);
        step_tool(&mut ws);
        assert!(matches!(&ws.tool, Tool::Fillet(_)), "the fillet opens: {:?}", ws.tool);
        ws.escape();
        ws.open_history_step(steps - 1);
        step_tool(&mut ws);
        assert!(matches!(&ws.tool, Tool::Shell(_)), "the shell opens: {:?}", ws.tool);
        let s = opened_offset(true).0.session;
        let step = s.all_steps().iter().position(|h| h.kind == "offset_face").unwrap();
        let opened = shapecraft_engine::Session::with_document(s.kernel.clone(), s.doc.clone(), None);
        let mut ws = Workspace::new(opened, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert_eq!(offset_shown(&ws), 22.0);
    }

    /// A Fillet step opened from History comes up on the canvas too: its edges from the model before it, its radius;
    /// a pull edits the step, Cancel takes it back.
    #[test]
    fn an_opened_fillet_step_is_pulled_on_the_canvas() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Fillet on canvas");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 20, "result": "new"})).unwrap();
        let body = s.doc.bodies[0].id;
        s.execute("fillet", &json!({"body": body.0, "edges": [0], "radius": 2})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        let volume = |ws: &mut Workspace| {
            let v = ws.session.execute("inspect", &json!({})).unwrap().value;
            v["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum::<f64>()
        };
        let v2 = volume(&mut ws);
        ws.open_history_step(step);
        step_tool(&mut ws);
        let Tool::Fillet(t) = &ws.tool else { panic!("no tool: {:?}", ws.tool) };
        assert_eq!(t.step.map(|s| s.0), Some(step));
        assert_eq!(t.edges, vec![0]);
        assert!((t.radius - 2.0).abs() < 1e-9 && !t.chamfer);
        assert!(!t.lines.is_empty(), "the edge is drawn where it was");
        let t = FilletTool { radius: 4.0, ..t.clone() };
        ws.apply_fillet(&t);
        let v4 = volume(&mut ws);
        assert!(v4 < v2 - 1.0, "a bigger round takes more: {v2} → {v4}");
        ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel);
        assert!((volume(&mut ws) - v2).abs() < 1e-6, "Cancel takes it back");
    }

    /// A Shell step opened from History: its thickness arrow on the canvas; a new thickness edits the step.
    #[test]
    fn an_opened_shell_step_is_pulled_on_the_canvas() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Shell on canvas");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 20, "result": "new"})).unwrap();
        let body = s.doc.bodies[0].id;
        let top = s.execute("inspect", &json!({})).unwrap().value["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["normal"][2].as_f64() == Some(1.0))
            .unwrap()["face"]
            .clone();
        s.execute("shell", &json!({"body": body.0, "faces": [top], "thickness": 2})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        let volume = |ws: &mut Workspace| {
            let v = ws.session.execute("inspect", &json!({})).unwrap().value;
            v["bodies"].as_array().unwrap().iter().map(|b| b["volume_mm3"].as_f64().unwrap()).sum::<f64>()
        };
        let v2 = volume(&mut ws);
        ws.open_history_step(step);
        step_tool(&mut ws);
        let Tool::Shell(t) = &ws.tool else { panic!("no tool: {:?}", ws.tool) };
        assert!((t.thickness - 2.0).abs() < 1e-9 && t.step.is_some());
        ws.tool = Tool::Shell(super::super::tools::ShellTool { thickness: 3.0, ..t.clone() });
        ws.commit_tool();
        assert!(volume(&mut ws) > v2 + 1.0, "thicker walls");
        ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel);
        assert!((volume(&mut ws) - v2).abs() < 1e-6, "Cancel takes it back");
    }

    /// A Chamfer step's card: Type switches it to Two-Distance (both sides start equal) and back.
    #[test]
    fn a_chamfer_steps_card_switches_its_type() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Chamfer card");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 20, "result": "new"})).unwrap();
        let body = s.doc.bodies[0].id;
        s.execute("chamfer", &json!({"body": body.0, "edges": [0], "distance": 2})).unwrap();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        let (title, rows, _) = step_rows(&ws, step).unwrap();
        assert!(title.contains("Chamfer"), "{title}");
        assert!(rows.iter().any(|r| matches!(r, Row::Choice("Type", ..))));
        apply(&mut ws, Source::Step(step), "type", json!("two"));
        let p = ws.session.all_steps()[step].entries[0].params.clone();
        assert_eq!(p["distance2"], json!(2.0), "{p}");
        assert!(ws.session.all_steps()[step].error.is_none());
        apply(&mut ws, Source::Step(step), "distance2", json!(4.0));
        assert!(ws.session.all_steps()[step].error.is_none(), "{:?}", ws.session.all_steps()[step].error);
        apply(&mut ws, Source::Step(step), "type", json!("equal"));
        assert!(ws.session.all_steps()[step].entries[0].params.get("distance2").is_none_or(Value::is_null));
    }

    /// A cut step's Subtract From lists the bodies it cut; × starts over from none, Done refuses an empty list and
    /// otherwise names the picked bodies in the step; Escape ends the picking, then closes the card.
    #[test]
    fn subtract_from_picks_the_bodies_a_cut_works_on() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Cut");
        for (a, b) in [(0, 10), (20, 30)] {
            s.execute("sketch", &json!({"plane": "xy"})).unwrap();
            s.execute("rectangle", &json!({"corner": [a, 0], "opposite": [b, 10]})).unwrap();
            s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10, "result": "new"})).unwrap();
        }
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [-5, -5], "opposite": [35, 15]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 5, "result": "subtract"})).unwrap();
        let step = s.doc.history.len() - 1;
        let (first, second) = (s.doc.bodies[0].id, s.doc.bodies[1].id);
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        // The cut found both bodies on its own.
        assert_eq!(cut_list(&ws, step).map(|l| l.len()), Some(2));
        // × starts from nothing: Done refuses until a body is picked.
        cut_begin(&mut ws, step, true);
        cut_done(&mut ws, step);
        assert!(ws.cut_edit.is_some(), "an empty list is refused");
        ws.cut_edit.as_mut().unwrap().1.push(second);
        cut_done(&mut ws, step);
        assert!(ws.cut_edit.is_none());
        assert_eq!(cut_list(&ws, step), Some(vec![second]));
        let volume = |ws: &Workspace, id: ItemId| ws.session.kernel.mass_props(&ws.session.doc.body(id).unwrap().shape).unwrap().volume;
        assert!((volume(&ws, first) - 1000.0).abs() < 1e-6, "the first body is no longer cut");
        assert!((volume(&ws, second) - 500.0).abs() < 1e-6);
        // Escape ends the picking, then closes the step's card.
        cut_begin(&mut ws, step, false);
        ws.escape();
        assert!(ws.cut_edit.is_none() && ws.history.open == Some(step));
        ws.escape();
        assert!(ws.history.open.is_none());
    }

    /// A box, and over it a circle extruded 5 mm as a new body; the circle's Extrude step is opened from History.
    /// Returns the workspace, that step, the box and the box's top face (z = 10).
    fn to_object_scene() -> (Workspace, usize, ItemId, u32) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "To Object");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 10]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10, "result": "new"})).unwrap();
        let boxb = s.doc.bodies[0].id;
        s.execute("sketch", &json!({"origin": [0, 0, 30], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
        s.execute("circle", &json!({"center": [10, 5], "radius": 3})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 5, "result": "new"})).unwrap();
        let step = s.all_steps().len() - 1;
        let shape = s.doc.body(boxb).unwrap().shape.clone();
        let top = (0..6u32)
            .find(|&f| {
                s.kernel
                    .face_plane(&shape, f)
                    .ok()
                    .flatten()
                    .is_some_and(|fp| (fp.origin.z - 10.0).abs() < 1e-6 && fp.normal.z.abs() > 0.99)
            })
            .unwrap();
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        (ws, step, boxb, top)
    }

    /// An Extrude step's Extent ▸ To Object is picked from its card: the To Object row and its Done show while
    /// picking, the chip names the face, and Done rebuilds the step up to it as one undo step.
    #[test]
    fn an_extrude_steps_to_object_is_picked_from_its_card() {
        let (mut ws, step, boxb, top) = to_object_scene();
        let depth = ws.session.undo_depth();
        apply(&mut ws, Source::Step(step), "extent", json!("to_object"));
        let at = ws.pick_edit.as_ref().unwrap().step;
        let (_, rows, _) = step_rows(&ws, at).unwrap();
        assert!(rows.iter().any(|r| matches!(r, Row::Choice("Extent", _, "To Object", _))));
        assert!(rows.iter().any(|r| matches!(r, Row::Picks("To Object", _, 0))));
        assert!(!rows.iter().any(|r| matches!(r, Row::Number("Distance", ..))));
        step_picks::click(&mut ws, Some(shapecraft_doc::Pick::Face { body: boxb, face: top }));
        let (_, rows, _) = step_rows(&ws, at).unwrap();
        assert!(rows.iter().any(|r| matches!(r, Row::Picks("To Object", "face", 1))));
        step_picks::end(&mut ws, true);
        let p = ws.session.all_steps()[step].entries[0].params.clone();
        assert_eq!(p["extent"], json!("to_object"));
        assert_eq!(p["to"], json!({"body": boxb.0, "face": top}));
        // The cylinder now runs from the box's top (z = 10) up to its sketch (z = 30).
        let cyl = ws.session.doc.bodies.iter().find(|b| b.id != boxb).unwrap();
        let bb = ws.session.kernel.bounds(&cyl.shape).unwrap();
        assert!((bb.min.z - 10.0).abs() < 1e-6 && (bb.max.z - 30.0).abs() < 1e-6, "{bb:?}");
        assert_eq!(ws.session.undo_depth(), depth + 1);
        let _ = ws.run("undo", json!({}));
        assert!(ws.session.all_steps()[step].entries[0].params.get("extent").is_none_or(|v| v == "distance"));
    }

    /// A step's To Object pick left with Escape changes nothing; Done with nothing picked keeps picking; another
    /// Extent chosen meanwhile ends the pick and is what the step gets.
    #[test]
    fn a_steps_to_object_pick_can_be_left() {
        let (mut ws, step, boxb, top) = to_object_scene();
        let depth = ws.session.undo_depth();
        let no_target = |ws: &Workspace| ws.session.all_steps()[step].entries[0].params.get("to").is_none_or(Value::is_null);
        apply(&mut ws, Source::Step(step), "extent", json!("to_object"));
        ws.escape();
        assert!(ws.pick_edit.is_none() && no_target(&ws) && ws.session.undo_depth() == depth);
        assert_eq!(ws.session.doc.bodies.len(), 2, "the circle's body is back");

        apply(&mut ws, Source::Step(step), "extent", json!("to_object"));
        step_picks::end(&mut ws, true);
        let at = ws.pick_edit.as_ref().map(|e| e.step).unwrap();
        let (_, rows, _) = step_rows(&ws, at).unwrap();
        assert!(rows.iter().any(|r| matches!(r, Row::Picks("To Object", _, 0))));

        step_picks::click(&mut ws, Some(shapecraft_doc::Pick::Face { body: boxb, face: top }));
        apply(&mut ws, Source::Step(at), "extent", json!("through_all"));
        assert!(ws.pick_edit.is_none() && no_target(&ws));
        assert_eq!(ws.session.all_steps()[step].entries[0].params["extent"], json!("through_all"));
    }

    /// Start ▸ From Plane on an Extrude step is picked from its card the same way.
    #[test]
    fn a_steps_start_plane_is_picked_from_its_card() {
        let (mut ws, step, boxb, top) = to_object_scene();
        apply(&mut ws, Source::Step(step), "start", json!("plane"));
        let at = ws.pick_edit.as_ref().unwrap().step;
        let (_, rows, _) = step_rows(&ws, at).unwrap();
        assert!(rows.iter().any(|r| matches!(r, Row::Choice("Start", _, "From Plane", _))));
        assert!(rows.iter().any(|r| matches!(r, Row::Picks("Start Plane", _, 0))));
        step_picks::click(&mut ws, Some(shapecraft_doc::Pick::Face { body: boxb, face: top }));
        let (_, rows, _) = step_rows(&ws, at).unwrap();
        assert!(rows.iter().any(|r| matches!(r, Row::Picks("Start Plane", "face", 1))));
        step_picks::end(&mut ws, true);
        assert_eq!(ws.session.all_steps()[step].entries[0].params["start_plane"], json!({"body": boxb.0, "face": top}));
    }

    /// A Through All step switched to To Object reads To Object while its target is picked.
    #[test]
    fn a_through_all_step_reads_to_object_while_picking() {
        let (mut ws, step, _, _) = to_object_scene();
        apply(&mut ws, Source::Step(step), "extent", json!("through_all"));
        apply(&mut ws, Source::Step(step), "extent", json!("to_object"));
        let at = ws.pick_edit.as_ref().unwrap().step;
        let (_, rows, _) = step_rows(&ws, at).unwrap();
        assert!(rows.iter().any(|r| matches!(r, Row::Choice("Extent", _, "To Object", _))));
    }

    /// An Offset start switched to From Plane drops Start Offset, while picking and after Done.
    #[test]
    fn a_start_offset_goes_when_from_plane_is_picked() {
        let (mut ws, step, boxb, top) = to_object_scene();
        apply(&mut ws, Source::Step(step), "start", json!("offset"));
        apply(&mut ws, Source::Step(step), "start_offset", json!(2.0));
        let no_offset_row = |rows: &[Row]| !rows.iter().any(|r| matches!(r, Row::Number("Start Offset", ..)));
        apply(&mut ws, Source::Step(step), "start", json!("plane"));
        let at = ws.pick_edit.as_ref().unwrap().step;
        assert!(no_offset_row(&step_rows(&ws, at).unwrap().1));
        step_picks::click(&mut ws, Some(shapecraft_doc::Pick::Face { body: boxb, face: top }));
        step_picks::end(&mut ws, true);
        assert!(no_offset_row(&step_rows(&ws, step).unwrap().1));
        assert!(ws.session.all_steps()[step].entries[0].params.get("start_offset").is_none_or(Value::is_null));
    }

    /// A 20 mm box with a `kind` ("fillet" at radius 2 or "chamfer" at distance 2) on edge 0, its step opened.
    fn opened_edge_step(kind: &str) -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Edge step");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 20, "result": "new"})).unwrap();
        let body = s.doc.bodies[0].id;
        let size = if kind == "chamfer" { "distance" } else { "radius" };
        s.execute(kind, &json!({"body": body.0, "edges": [0], size: 2})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        (ws, step)
    }

    fn fillet_tool(ws: &Workspace) -> FilletTool {
        let Tool::Fillet(t) = &ws.tool else { panic!("no fillet tool: {:?}", ws.tool) };
        t.clone()
    }

    fn step_param(ws: &Workspace, step: usize, key: &str) -> Option<f64> {
        ws.session.all_steps()[step].entries[0].params.get(key).and_then(Value::as_f64)
    }

    #[test]
    fn the_cards_radius_moves_the_fillet_handle() {
        let (mut ws, step) = opened_edge_step("fillet");
        apply(&mut ws, Source::Step(step), "radius", json!(3));
        step_tool(&mut ws);
        assert_eq!((fillet_tool(&ws).radius, step_param(&ws, step, "radius")), (3.0, Some(3.0)));
        apply(&mut ws, Source::Step(step), "radius", json!(50));
        step_tool(&mut ws);
        assert_eq!(step_param(&ws, step, "radius"), Some(3.0), "the step can't take 50");
        assert_eq!(fillet_tool(&ws).radius, 3.0, "one the step can't take moves nothing");
        let _ = ws.run("undo", json!({}));
        step_tool(&mut ws);
        assert_eq!(fillet_tool(&ws).radius, 2.0, "undo takes the handle back");
    }

    #[test]
    fn the_cards_chamfer_distance_moves_the_handle() {
        let (mut ws, step) = opened_edge_step("chamfer");
        apply(&mut ws, Source::Step(step), "distance", json!(3));
        step_tool(&mut ws);
        assert_eq!((fillet_tool(&ws).radius, step_param(&ws, step, "distance")), (3.0, Some(3.0)));
        apply(&mut ws, Source::Step(step), "distance", json!(25));
        step_tool(&mut ws);
        assert_eq!(step_param(&ws, step, "distance"), Some(3.0), "the step can't take 25");
        assert_eq!(fillet_tool(&ws).radius, 3.0, "one the step can't take moves nothing");
    }

    #[test]
    fn return_on_the_canvas_keeps_the_cards_radius() {
        let (mut ws, step) = opened_edge_step("fillet");
        apply(&mut ws, Source::Step(step), "radius", json!(3));
        step_tool(&mut ws);
        ws.commit_tool();
        assert_eq!(step_param(&ws, step, "radius"), Some(3.0));
    }

    #[test]
    fn the_cards_curvature_moves_the_profile_slider() {
        let (mut ws, step) = opened_edge_step("fillet");
        apply(&mut ws, Source::Step(step), "curvature", json!(0.5));
        step_tool(&mut ws);
        assert_eq!(fillet_tool(&ws).curvature, 0.5);
    }

    #[test]
    fn a_held_fillet_handle_isnt_pulled_back_and_shows_in_the_card() {
        let (mut ws, step) = opened_edge_step("fillet");
        let held = egui::pos2(0.0, 0.0);
        ws.tool = Tool::Fillet(FilletTool {
            radius: 4.0,
            dragging: Some((held, 2.0)),
            curvature: 0.3,
            slider: Some((held, 0.0)),
            ..fillet_tool(&ws)
        });
        step_tool(&mut ws);
        assert_eq!((fillet_tool(&ws).radius, fillet_tool(&ws).curvature), (4.0, 0.3), "the drags aren't pulled back");
        assert_eq!((card_value(&ws, step, "radius"), card_value(&ws, step, "curvature")), (Some(4.0), Some(0.3)));
        assert_eq!(step_param(&ws, step, "radius"), Some(2.0), "nothing committed while held");
    }

    #[test]
    fn a_held_chamfer_handle_shows_in_the_card() {
        let (mut ws, step) = opened_edge_step("chamfer");
        ws.tool = Tool::Fillet(FilletTool { radius: 4.0, dragging: Some((egui::pos2(0.0, 0.0), 2.0)), ..fillet_tool(&ws) });
        step_tool(&mut ws);
        assert_eq!((fillet_tool(&ws).radius, card_value(&ws, step, "distance")), (4.0, Some(4.0)));
    }

    #[test]
    fn the_cards_second_distance_moves_the_second_arrow() {
        let (mut ws, step) = opened_edge_step("chamfer");
        apply(&mut ws, Source::Step(step), "type", json!("two"));
        step_tool(&mut ws);
        assert_eq!(fillet_tool(&ws).two.map(|w| w.d2), Some(2.0), "Two-Distance in the card brings the second arrow");
        apply(&mut ws, Source::Step(step), "distance2", json!(3));
        step_tool(&mut ws);
        assert_eq!(fillet_tool(&ws).two.map(|w| w.d2), Some(3.0));
        ws.commit_tool();
        assert_eq!(step_param(&ws, step, "distance2"), Some(3.0), "Return on the canvas keeps it");
        apply(&mut ws, Source::Step(step), "distance2", json!(25));
        step_tool(&mut ws);
        assert_eq!(step_param(&ws, step, "distance2"), Some(3.0), "the step can't take 25");
        assert_eq!(fillet_tool(&ws).two.map(|w| w.d2), Some(3.0), "one the step can't take moves nothing");
        apply(&mut ws, Source::Step(step), "type", json!("equal"));
        step_tool(&mut ws);
        assert!(fillet_tool(&ws).two.is_none(), "Equal Distance takes the second arrow away");
    }

    #[test]
    fn a_held_second_arrow_isnt_pulled_back_and_shows_in_the_card() {
        let (mut ws, step) = opened_edge_step("chamfer");
        apply(&mut ws, Source::Step(step), "type", json!("two"));
        step_tool(&mut ws);
        let mut t = fillet_tool(&ws);
        let two = t.two.as_mut().expect("Two-Distance's second arrow");
        two.d2 = 4.0;
        two.dragging = Some((egui::pos2(0.0, 0.0), 2.0));
        ws.tool = Tool::Fillet(t);
        step_tool(&mut ws);
        assert_eq!(fillet_tool(&ws).two.map(|w| w.d2), Some(4.0));
        assert_eq!(card_value(&ws, step, "distance2"), Some(4.0));
    }

    /// A 20 mm box shelled 2 thick with its top open, its step opened.
    fn opened_shell() -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Shell step");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 20, "result": "new"})).unwrap();
        let body = s.doc.bodies[0].id;
        let top = s.execute("inspect", &json!({})).unwrap().value["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find(|f| f["normal"][2].as_f64() == Some(1.0))
            .unwrap()["face"]
            .clone();
        s.execute("shell", &json!({"body": body.0, "faces": [top], "thickness": 2})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        (ws, step)
    }

    fn shell_tool(ws: &Workspace) -> super::super::tools::ShellTool {
        let Tool::Shell(t) = &ws.tool else { panic!("no shell tool: {:?}", ws.tool) };
        t.clone()
    }

    #[test]
    fn the_cards_thickness_moves_the_shell_handle() {
        let (mut ws, step) = opened_shell();
        apply(&mut ws, Source::Step(step), "thickness", json!(3));
        step_tool(&mut ws);
        assert_eq!((shell_tool(&ws).thickness, step_param(&ws, step, "thickness")), (3.0, Some(3.0)));
        ws.commit_tool();
        assert_eq!(step_param(&ws, step, "thickness"), Some(3.0), "Return on the canvas keeps it");
        apply(&mut ws, Source::Step(step), "thickness", json!(12));
        step_tool(&mut ws);
        assert_eq!(step_param(&ws, step, "thickness"), Some(3.0), "the step can't take 12");
        assert_eq!(shell_tool(&ws).thickness, 3.0, "one the step can't take moves nothing");
    }

    #[test]
    fn a_held_shell_handle_isnt_pulled_back_and_shows_in_the_card() {
        let (mut ws, step) = opened_shell();
        ws.tool =
            Tool::Shell(super::super::tools::ShellTool { thickness: 4.0, dragging: Some((egui::pos2(0.0, 0.0), 2.0)), ..shell_tool(&ws) });
        step_tool(&mut ws);
        assert_eq!((shell_tool(&ws).thickness, card_value(&ws, step, "thickness")), (4.0, Some(4.0)));
    }

    /// A 20 × 20 profile pulled 10 one way and 4 the other (Two-Sided), its step opened.
    fn opened_two_sided() -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(shapecraft_kernels::make("rust").unwrap(), "Two-Sided step");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        let sketch = s.active_sketch.unwrap().0;
        s.execute("extrude", &json!({"sketch": sketch, "region": 0, "distance": 10, "sides": "two", "distance2": 4, "result": "new"}))
            .unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        (ws, step)
    }

    #[test]
    fn the_cards_distance_2_moves_the_second_arrow() {
        let (mut ws, step) = opened_two_sided();
        assert_eq!(extrude_tool(&ws).two, Some(4.0));
        apply(&mut ws, Source::Step(step), "distance2", json!(6));
        step_tool(&mut ws);
        assert_eq!((extrude_tool(&ws).two, step_param(&ws, step, "distance2")), (Some(6.0), Some(6.0)));
        ws.commit_tool();
        assert_eq!(step_param(&ws, step, "distance2"), Some(6.0), "Return on the canvas keeps it");
        apply(&mut ws, Source::Step(step), "sides", json!("one"));
        step_tool(&mut ws);
        assert_eq!(extrude_tool(&ws).two, None, "One Side takes the second arrow away");
        apply(&mut ws, Source::Step(step), "sides", json!("two"));
        step_tool(&mut ws);
        assert!(extrude_tool(&ws).two.is_some(), "Two-Sided brings it back");
    }

    #[test]
    fn a_held_second_extrude_arrow_shows_in_the_card() {
        let (mut ws, step) = opened_two_sided();
        ws.tool = Tool::Extrude(ExtrudeTool { two: Some(7.0), two_dragging: Some((egui::pos2(0.0, 0.0), 4.0)), ..extrude_tool(&ws) });
        step_tool(&mut ws);
        assert_eq!((extrude_tool(&ws).two, card_value(&ws, step, "distance2")), (Some(7.0), Some(7.0)));
    }

    /// Two-Sided's second arrow let go at 7 sets the step's Distance 2 to 7, and stays there.
    #[test]
    fn a_dragged_second_extrude_arrow_sets_distance_2() {
        let (mut ws, step) = opened_two_sided();
        let t = ExtrudeTool { two: Some(7.0), ..extrude_tool(&ws) };
        assert!(ws.apply_extrude(&t));
        step_tool(&mut ws);
        assert_eq!((step_param(&ws, step, "distance2"), extrude_tool(&ws).two), (Some(7.0), Some(7.0)));
    }

    /// A chamfer's arrow pulled out past its edge and let go stays a chamfer's: back on the step's distance, and
    /// Return writes no fillet radius into the step.
    #[test]
    fn a_chamfer_arrow_pulled_past_its_edge_stays_a_chamfer() {
        let (mut ws, step) = opened_edge_step("chamfer");
        ws.tool = Tool::Fillet(FilletTool { chamfer: false, radius: 0.0, ..fillet_tool(&ws) });
        step_tool(&mut ws);
        assert_eq!((fillet_tool(&ws).chamfer, fillet_tool(&ws).radius), (true, 2.0));
        ws.commit_tool();
        assert_eq!((step_param(&ws, step, "distance"), step_param(&ws, step, "radius")), (Some(2.0), None));
    }
    /// A box with the Pattern - Circular tool started on it: the body picked, or one of its faces.
    fn circular_scene(face: bool) -> Workspace {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Circular card");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [10, 10]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 5})).unwrap();
        s.active_sketch = None;
        let body = s.doc.bodies[0].id;
        s.selection = vec![if face { shapecraft_doc::Pick::Face { body, face: 0 } } else { shapecraft_doc::Pick::Body { body } }];
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.start_tool(crate::workspace::toolbar::ToolKind::CircularPattern);
        assert!(matches!(ws.tool, Tool::CircularPattern(_)), "{:?}", ws.tool);
        ws.options_menu = Some(egui::pos2(0.0, 0.0));
        ws
    }

    fn card_labels(ws: &Workspace) -> Vec<&'static str> {
        let (_, rows) = options_card(ws).expect("a card");
        rows.iter()
            .map(|r| match r {
                Row::Picks(l, ..)
                | Row::Chips(l, _)
                | Row::Switch(l, ..)
                | Row::Segments(l, ..)
                | Row::Choice(l, ..)
                | Row::Number(l, ..)
                | Row::List(l, ..)
                | Row::Section(l) => *l,
            })
            .collect()
    }

    #[test]
    fn the_circular_pattern_card_lists_every_setting() {
        let ws = circular_scene(false);
        assert_eq!(card_labels(&ws), ["Bodies", "Faces", "Center", "Angle Type", "Angle", "Orientation", "Quantity", "Result"]);
    }

    #[test]
    fn a_faces_pattern_card_has_no_result_row() {
        let ws = circular_scene(true);
        assert_eq!(card_labels(&ws), ["Bodies", "Faces", "Center", "Angle Type", "Angle", "Orientation", "Quantity"]);
    }

    /// Three blocks 10 high on XY, drawn once so model points have a place on screen, with Rotate Around Axis turning
    /// the first one's top face, the second one's upright front edge and the third block whole, around the first
    /// one's upright front edge; its card open.
    fn rotate_scene() -> Workspace {
        use glam::DVec3;
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Rotate card");
        for x in [10.0, 30.0, 50.0] {
            s.execute("sketch", &json!({"plane": "xy"})).unwrap();
            s.execute("rectangle", &json!({"corner": [x, 0.0], "opposite": [x + 10.0, 10.0]})).unwrap();
            s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10, "result": "new"})).unwrap();
            s.active_sketch = None;
        }
        s.selection.clear();
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        let screen = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(1400.0, 900.0));
        let input = egui::RawInput { screen_rect: Some(screen), ..Default::default() };
        let mut out = egui::Context::default().run_ui(input, |ui| ws.ui(ui, None));
        out.textures_delta.clear();
        let at = |ws: &Workspace, p: DVec3| ws.pick_at(ws.to_screen(p).unwrap()).unwrap().0;
        let face = at(&ws, DVec3::new(15.0, 5.0, 10.0));
        let edge = at(&ws, DVec3::new(40.0, 0.0, 5.0));
        let axis = at(&ws, DVec3::new(20.0, 0.0, 5.0));
        assert!(matches!(face, shapecraft_doc::Pick::Face { .. }) && matches!(edge, shapecraft_doc::Pick::Edge { .. }));
        let body = ws.session.doc.bodies[2].id;
        ws.session.selection = vec![face, edge, shapecraft_doc::Pick::Body { body }];
        ws.start_tool(crate::workspace::toolbar::ToolKind::RotateAxis);
        let Tool::RotateAxis(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        assert!(t.set_axis(&ws.session, axis), "{axis:?}");
        ws.options_menu = Some(egui::pos2(0.0, 0.0));
        ws
    }

    fn rotating(ws: &mut Workspace) -> &mut super::super::tools::RotateAxisTool {
        match &mut ws.tool {
            Tool::RotateAxis(t) => t,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_rotate_card_lists_what_turns_the_axis_the_angle_and_copy() {
        let mut ws = rotate_scene();
        rotating(&mut ws).angle = 20.0;
        let (title, rows) = options_card(&ws).expect("a card");
        assert_eq!(title, "Rotate Around Axis");
        assert_eq!(rows.len(), 4);
        assert_eq!(chip_kinds(&rows[0]), [0, 1, 2], "a face, an edge and a body");
        assert!(matches!(rows[1], Row::Picks("Axis", "edge", 1)));
        assert!(matches!(rows[2], Row::Number("Angle", "angle", FieldKind::Angle, v, None) if v == 20.0));
        assert!(matches!(rows[3], Row::Switch("Copy", "copy", false)));
    }

    /// Which kind of pick each To Rotate chip is for, in order (0 a face, 1 an edge, 2 a body).
    fn chip_kinds(row: &Row) -> Vec<usize> {
        let Row::Chips("To Rotate", picks) = row else { panic!("not To Rotate") };
        picks.iter().map(step_picks::turned_kind).collect()
    }

    #[test]
    fn to_rotate_grows_a_line_for_every_three_chips() {
        let body = ItemId(1);
        let row = |n: u32| Row::Chips("To Rotate", (0..n).map(|face| shapecraft_doc::Pick::Face { body, face }).collect());
        assert_eq!([0, 1, 3, 4, 7, 40].map(|n| row(n).height()), [62.0, 62.0, 62.0, 82.0, 102.0, 322.0]);
    }

    #[test]
    fn a_chip_closed_on_the_rotate_card_lets_go_of_that_pick_only() {
        use shapecraft_doc::Pick;
        let mut ws = rotate_scene();
        let picks = rotating(&mut ws).selection();
        let Pick::Face { body, face } = picks[0] else { panic!("{picks:?}") };
        let other = Pick::Face { body, face: if face == 0 { 1 } else { 0 } };
        let session = ws.session.fork();
        rotating(&mut ws).toggle(&session, other, glam::DVec3::new(15.0, 0.0, 5.0));
        rotate_drop(&mut ws, Some(picks[0]));
        assert_eq!(rotating(&mut ws).selection(), [picks[1], picks[2], other]);
        assert_eq!(ws.session.selection, [picks[1], picks[2], other]);
        assert_eq!(ws.rotate_badges_screen().len(), 3);
        // The Axis chip's × lets go of the axis; what turns stays.
        rotate_drop(&mut ws, None);
        let t = rotating(&mut ws);
        assert!(t.about.is_none() && t.counts() == [1, 1, 1], "{t:?}");
    }

    #[test]
    fn the_rotate_cards_angle_and_copy_are_the_tools() {
        let mut ws = rotate_scene();
        // The third block turns whole: the first one's top face can't turn on its own.
        let picks = rotating(&mut ws).selection();
        rotate_drop(&mut ws, Some(picks[0]));
        rotate_drop(&mut ws, Some(picks[1]));
        let steps = ws.session.all_steps().len();
        apply(&mut ws, Source::Options, "angle", json!(35.0));
        assert_eq!(rotating(&mut ws).angle, 35.0);
        let all = ws.session.all_steps();
        assert_eq!(all.len(), steps + 1);
        let last = &all[steps].entries[0];
        assert_eq!((last.command.as_str(), last.params["angle"].as_f64()), ("rotate", Some(35.0)));
        apply(&mut ws, Source::Options, "copy", json!(true));
        assert!(rotating(&mut ws).copy);
        assert!(ws.session.all_steps()[steps].entries[0].params["copy"].as_bool() == Some(true), "the live turn copies");
        for copy in [false, true] {
            rotating(&mut ws).copy = copy;
            let (_, rows) = options_card(&ws).unwrap();
            assert!(matches!(rows[3], Row::Switch("Copy", "copy", on) if on == copy));
        }
    }

    /// A click on the To Rotate row has canvas clicks pick what turns only, and another one ends that; a click on
    /// the Axis row ends it too.
    #[test]
    fn the_rotate_cards_rows_choose_what_clicks_pick() {
        let mut ws = rotate_scene();
        rotate_row_click(&mut ws, true);
        assert!(rotating(&mut ws).picking_turned);
        rotate_row_click(&mut ws, true);
        assert!(!rotating(&mut ws).picking_turned);
        rotate_row_click(&mut ws, true);
        rotate_row_click(&mut ws, false);
        assert!(!rotating(&mut ws).picking_turned);
    }

    /// Two blocks 10 high on XY with Mirror started on the first one whole and two faces of the second; its card open.
    fn mirror_scene() -> Workspace {
        use shapecraft_doc::Pick;
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Mirror card");
        for x in [10.0, 30.0] {
            s.execute("sketch", &json!({"plane": "xy"})).unwrap();
            s.execute("rectangle", &json!({"corner": [x, 0.0], "opposite": [x + 10.0, 10.0]})).unwrap();
            s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10, "result": "new"})).unwrap();
            s.active_sketch = None;
        }
        let (whole, body) = (s.doc.bodies[0].id, s.doc.bodies[1].id);
        s.selection = vec![Pick::Body { body: whole }, Pick::Face { body, face: 0 }, Pick::Face { body, face: 1 }];
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.start_tool(crate::workspace::toolbar::ToolKind::Mirror);
        ws.options_menu = Some(egui::pos2(0.0, 0.0));
        ws
    }

    fn mirroring(ws: &mut Workspace) -> &mut BodyMirrorTool {
        match &mut ws.tool {
            Tool::BodyMirror(t) => t,
            other => panic!("{other:?}"),
        }
    }

    fn across(plane: MirrorPlane) -> Option<(MirrorPlane, glam::DVec3)> {
        Some((plane, glam::DVec3::ZERO))
    }

    /// Mirror with only the first block picked, across YZ.
    fn block_mirrored() -> Workspace {
        let mut ws = mirror_scene();
        let t = mirroring(&mut ws);
        t.picks.truncate(1);
        t.plane = across(MirrorPlane::World(0));
        ws.session.selection.truncate(1);
        ws
    }

    /// One frame, `after` seconds after the last, with these events; what it drew.
    fn drawn(ctx: &egui::Context, ws: &mut Workspace, after: f64, events: Vec<egui::Event>) -> Vec<egui::Shape> {
        let screen_rect = Some(Rect::from_min_size(egui::Pos2::ZERO, vec2(1400.0, 900.0)));
        let input = egui::RawInput { screen_rect, time: Some(ws.now + after), events, ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| ws.ui(ui, None));
        out.textures_delta.clear();
        out.shapes.into_iter().map(|s| s.shape).collect()
    }

    /// The texts in these shapes, each with its middle.
    fn texts(shapes: &[egui::Shape]) -> Vec<(&str, egui::Pos2)> {
        shapes
            .iter()
            .filter_map(|s| if let egui::Shape::Text(t) = s { Some((t.galley.text(), t.visual_bounding_rect().center())) } else { None })
            .collect()
    }

    fn click_spot(ws: &mut Workspace, at: egui::Pos2) {
        let ctx = egui::Context::default();
        drawn(&ctx, ws, 0.0, vec![]);
        let button =
            |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for event in [egui::Event::PointerMoved(at), button(true), button(false)] {
            drawn(&ctx, ws, 0.01, vec![event]);
        }
    }

    /// Clicks the `nth` of these texts on screen.
    fn click_text(ws: &mut Workspace, text: &str, nth: usize) {
        let ctx = egui::Context::default();
        drawn(&ctx, ws, 0.0, vec![]);
        let shapes = drawn(&ctx, ws, 0.0, vec![]);
        click_spot(ws, texts(&shapes).into_iter().filter(|(t, _)| *t == text).nth(nth).expect(text).1);
    }

    #[test]
    fn the_mirror_card_lists_each_pick_the_plane_and_keep_original() {
        let mut ws = mirror_scene();
        mirroring(&mut ws).plane = across(MirrorPlane::World(0));
        let (title, rows) = options_card(&ws).expect("a card");
        assert_eq!((title, rows.len()), ("Mirror", 3));
        let Row::Chips("To Mirror", picks) = &rows[0] else { panic!("not To Mirror") };
        assert_eq!(picks.iter().map(step_picks::turned_kind).collect::<Vec<_>>(), [0, 0, 2], "two faces and a body");
        assert!(matches!(rows[1], Row::Picks("Mirror Plane", "plane", 1)));
        assert!(matches!(rows[2], Row::Switch("Keep Original", "option", true)));
    }

    #[test]
    fn the_mirror_cards_plane_chip_says_what_was_picked() {
        let mut ws = mirror_scene();
        let id = ItemId(1);
        let line = MirrorPlane::Line { sketch: id, entity: 0, origin: glam::DVec3::ZERO, normal: glam::DVec3::X };
        let face = MirrorPlane::Face { body: id, face: 0 };
        for (plane, noun) in [(MirrorPlane::World(2), "plane"), (MirrorPlane::Plane(id), "plane"), (face, "face"), (line, "line")] {
            mirroring(&mut ws).plane = across(plane);
            let (_, rows) = options_card(&ws).unwrap();
            assert!(matches!(rows[1], Row::Picks("Mirror Plane", n, 1) if n == noun), "{plane:?}");
        }
    }

    #[test]
    fn the_mirror_card_opens_with_nothing_picked() {
        let mut ws = mirror_scene();
        ws.tool = Tool::Idle;
        ws.session.selection.clear();
        ws.start_tool(crate::workspace::toolbar::ToolKind::Mirror);
        assert!(has_options_card(&ws));
        let ctx = egui::Context::default();
        for card in [None, Some(egui::pos2(0.0, 0.0))] {
            ws.options_menu = card;
            drawn(&ctx, &mut ws, 0.0, vec![]);
            assert_eq!(ws.seen_column.iter().filter(|l| *l == "Mirror").count(), 1, "its button, with the options icon");
        }
        let shapes = drawn(&ctx, &mut ws, 0.0, vec![]);
        for hint in ["Select bodies or faces...", "Select a face or a plane..."] {
            assert!(texts(&shapes).iter().any(|(t, _)| *t == hint), "{hint}");
        }
        assert_eq!(nothing_picked("To Mirror"), "Select bodies or faces...");
        assert_eq!(nothing_picked("Mirror Plane"), "Select a face or a plane...");
    }

    #[test]
    fn a_chip_closed_on_the_mirror_card_lets_go_of_that_pick() {
        let mut ws = mirror_scene();
        mirroring(&mut ws).plane = across(MirrorPlane::World(0));
        let picks = mirroring(&mut ws).selection();
        // The chips' order: the two faces, the body, then the plane.
        click_text(&mut ws, "×", 1);
        assert_eq!(mirroring(&mut ws).selection(), [picks[0], picks[1]]);
        assert_eq!(ws.session.selection, [picks[0], picks[1]]);
        assert!(mirroring(&mut ws).plane.is_some());
        click_text(&mut ws, "×", 2);
        assert!(mirroring(&mut ws).plane.is_none());
        assert_eq!(mirroring(&mut ws).selection(), [picks[0], picks[1]]);
    }

    #[test]
    fn a_row_of_the_mirror_card_chooses_what_clicks_pick() {
        let mut ws = mirror_scene();
        for (row, want) in [
            ("To Mirror", Some(MirrorField::Items)),
            ("To Mirror", None),
            ("Mirror Plane", Some(MirrorField::Plane)),
            ("To Mirror", Some(MirrorField::Items)),
            ("Mirror Plane", Some(MirrorField::Plane)),
            ("Mirror Plane", None),
        ] {
            click_text(&mut ws, row, 0);
            assert_eq!(mirroring(&mut ws).field, want, "{row}");
        }
    }

    /// The dot of the row that isn't chosen is steady; any other beats.
    #[test]
    fn the_mirror_cards_dots_beat_for_what_clicks_pick() {
        let mut ws = mirror_scene();
        let ctx = egui::Context::default();
        drawn(&ctx, &mut ws, 1.0, vec![]);
        for (field, steady) in
            [(None, None), (Some(MirrorField::Items), Some("Mirror Plane")), (Some(MirrorField::Plane), Some("To Mirror"))]
        {
            mirroring(&mut ws).field = field;
            let shapes = drawn(&ctx, &mut ws, 0.07, vec![]);
            let still: Vec<f32> = shapes
                .iter()
                .filter_map(|s| if let egui::Shape::Circle(c) = s { Some(c) } else { None })
                .filter(|c| c.radius == 6.5)
                .map(|c| c.center.y)
                .collect();
            let rows: Vec<f32> = steady.iter().map(|row| texts(&shapes).iter().find(|(t, _)| t == row).unwrap().1.y + 30.0).collect();
            assert_eq!(still.len(), rows.len(), "{field:?}");
            assert!(still.iter().zip(&rows).all(|(a, b)| (a - b).abs() < 3.0), "{field:?}: {still:?}, not {rows:?}");
        }
    }

    #[test]
    fn a_chosen_row_of_the_mirror_card_lasts_until_the_tool_ends() {
        let mut ws = block_mirrored();
        // The squares clear of the toolbar.
        ws.camera.target = glam::DVec3::ZERO;
        click_text(&mut ws, "Mirror Plane", 0);
        for i in [1, 2] {
            let square = ws.mirror_tile_spot(i).unwrap();
            click_spot(&mut ws, square);
            let t = mirroring(&mut ws);
            assert_eq!((t.field, t.plane.map(|p| p.0)), (Some(MirrorField::Plane), Some(MirrorPlane::World(i))));
        }
        drawn(&egui::Context::default(), &mut ws, 0.1, vec![]);
        ws.press_done();
        assert!(matches!(ws.tool, Tool::Idle), "{:?}", ws.tool);
        ws.start_tool(crate::workspace::toolbar::ToolKind::Mirror);
        assert_eq!(mirroring(&mut ws).field, None);
    }

    #[test]
    fn keep_original_changes_the_preview() {
        let mut ws = block_mirrored();
        drawn(&egui::Context::default(), &mut ws, 0.0, vec![]);
        let body = ws.session.doc.bodies[0].id;
        let left = |d: &shapecraft_doc::Document| d.body(body).unwrap().mesh.positions.iter().all(|p| p[0] < -9.9);
        assert_eq!(ws.shown_doc().bodies.len(), 3);
        apply(&mut ws, Source::Options, "option", json!(false));
        assert_eq!(mirroring(&mut ws).request().unwrap().1["copy"], json!(false));
        let (_, rows) = options_card(&ws).unwrap();
        assert!(matches!(rows[2], Row::Switch("Keep Original", "option", false)));
        drawn(&egui::Context::default(), &mut ws, 0.0, vec![]);
        assert!(left(&ws.shown_doc()), "it shows moved");
        assert!(!left(&ws.session.doc));
    }

    #[test]
    fn the_mirror_cards_red_bar_goes_with_the_refusal() {
        let mut ws = mirror_scene();
        mirroring(&mut ws).plane = across(MirrorPlane::World(0));
        let ctx = egui::Context::default();
        let bar = |ws: &mut Workspace| {
            for after in [0.0, 0.31] {
                drawn(&ctx, ws, after, vec![]);
            }
            let shapes = drawn(&ctx, ws, 0.0, vec![]);
            shapes.iter().any(|s| matches!(s, egui::Shape::Rect(r) if r.fill == theme::c(0x6b2c30)))
        };
        assert!(bar(&mut ws), "two walls on their own");
        assert!(bar(&mut ws), "it stays");
        for face in mirroring(&mut ws).selection().split_off(1) {
            assert!(bar(&mut ws));
            mirror_drop(&mut ws, Some(face));
        }
        assert!(!bar(&mut ws), "the block can be mirrored");
        assert!(ws.has_live_preview());
    }

    /// The face of `body` that lies wholly between these x.
    fn face_between(s: &shapecraft_engine::Session, body: ItemId, lo: f64, hi: f64) -> Vec<u32> {
        let shape = &s.doc.body(body).unwrap().shape;
        let inside = |f: &u32| {
            let bb = s.kernel.bounds(&s.kernel.face(shape, *f).unwrap()).unwrap();
            bb.min.x > lo && bb.max.x < hi
        };
        (0..s.kernel.face_count(shape).unwrap()).filter(inside).collect()
    }

    /// A plate over x -20 to 20 with this cut into it or joined onto it at x 12, and a block over x 40 to 50.
    fn plate_and_block(feature: Value) -> (shapecraft_engine::Session, ItemId, ItemId, Vec<u32>) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Mirror step");
        s.execute("primitive", &json!({"kind": "box", "at": [0, 10, 0], "length": 40, "width": 20, "height": 10})).unwrap();
        let plate = s.doc.bodies[0].id;
        let mut feature = feature;
        feature["from"] = json!([plate.0]);
        s.execute("primitive", &feature).unwrap();
        s.execute("primitive", &json!({"kind": "box", "at": [45, 10, 0], "length": 10, "width": 10, "height": 10, "result": "new"}))
            .unwrap();
        assert_eq!(s.doc.bodies.len(), 2);
        let faces = face_between(&s, plate, 8.0, 16.0);
        let block = s.doc.bodies.iter().find(|b| b.id != plate).unwrap().id;
        s.selection.clear();
        (s, plate, block, faces)
    }

    /// What `mirror` was asked last, as a step with its card open.
    fn opened_mirror(mut s: shapecraft_engine::Session, params: Value) -> (Workspace, usize) {
        s.execute("mirror", &params).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.camera.target = glam::DVec3::ZERO;
        ws.open_history_step(step);
        frames(&mut ws);
        (ws, step)
    }

    fn hole() -> Value {
        json!({"kind": "cylinder", "at": [12, 10, 0], "diameter": 6, "height": 10, "result": "subtract"})
    }

    /// The block and the plate's hole mirrored across YZ, the step's card open.
    fn mirror_step(copy: bool) -> (Workspace, usize, Pick, Pick) {
        let (s, plate, block, wall) = plate_and_block(hole());
        assert_eq!(wall.len(), 1, "the hole's wall");
        let params = json!({"items": [block.0], "faces": [{"body": plate.0, "faces": wall}], "plane": {"world": "yz"}, "copy": copy});
        let (ws, step) = opened_mirror(s, params);
        (ws, step, Pick::Body { body: block }, Pick::Face { body: plate, face: wall[0] })
    }

    /// The block mirrored across a plane given as a point and a normal.
    fn old_mirror_step() -> (Workspace, usize) {
        let (s, _, block, _) = plate_and_block(hole());
        opened_mirror(s, json!({"items": [block.0], "origin": [5, 0, 0], "normal": [1, 0, 0]}))
    }

    fn frames(ws: &mut Workspace) {
        let ctx = egui::Context::default();
        for after in [0.0, 0.31, 0.0] {
            drawn(&ctx, ws, after, vec![]);
        }
    }

    /// Edit... or Done on To Mirror's row, or on Mirror Plane's.
    fn click_row_link(ws: &mut Workspace, field: MirrorField) {
        let ctx = egui::Context::default();
        drawn(&ctx, ws, 0.0, vec![]);
        let shapes = drawn(&ctx, ws, 0.0, vec![]);
        let label = if field == MirrorField::Items { "To Mirror" } else { "Mirror Plane" };
        let all = texts(&shapes);
        let row = all.iter().find(|(t, _)| *t == label).expect(label).1;
        let same_row = |at: &egui::Pos2| (at.y - row.y).abs() < 4.0 && at.x > row.x;
        let link = all.iter().find(|(t, at)| ["Edit...", "Select...", "Done"].contains(t) && same_row(at)).expect("its link").1;
        click_spot(ws, link);
    }

    /// Canvas with nothing on it in the scenes of [`plate_and_block`].
    const EMPTY: egui::Pos2 = pos2(560.0, 160.0);

    fn is_editing(ws: &Workspace) -> bool {
        matches!(ws.tool, Tool::BodyMirror(_))
    }

    /// Everything an edit that changes nothing leaves as it was: the steps, the bodies, what Undo can take back, the
    /// step whose card is open.
    fn as_it_is(ws: &Workspace) -> (String, Vec<ItemId>, usize, Option<usize>) {
        let steps: Vec<_> = ws.session.all_steps().into_iter().map(|h| (h.label, h.kind, h.error, h.entries)).collect();
        (format!("{steps:?}"), ws.session.doc.bodies.iter().map(|b| b.id).collect(), ws.session.undo_depth(), ws.history.open)
    }

    #[test]
    fn a_mirror_steps_card_has_the_running_cards_rows() {
        let (ws, step, block, wall) = mirror_step(true);
        let (title, rows, _) = step_rows(&ws, step).unwrap();
        assert_eq!((title.as_str(), rows.len()), ("Mirror 01", 3));
        assert!(matches!(&rows[0], Row::Chips("To Mirror", picks) if *picks == [wall, block]));
        assert!(matches!(rows[1], Row::Picks("Mirror Plane", "plane", 1)));
        assert!(matches!(rows[2], Row::Switch("Keep Original", "copy", true)));
        assert!(matches!(ws.tool, Tool::Idle));
    }

    #[test]
    fn an_opened_mirror_step_has_cancel_and_done() {
        let (mut ws, step, block, _) = mirror_step(true);
        assert_eq!(ws.seen_bottom, ["Cancel", "Done"]);
        mirror_step_drop(&mut ws, step, Some(block));
        click_text(&mut ws, "Done", 0);
        assert_eq!(ws.history.open, None);
        assert_eq!(step_params(&ws, step)["items"], json!([]), "Done keeps the changes");
    }

    #[test]
    fn an_old_mirror_step_opens_and_stays_as_it_is() {
        let (mut ws, step) = old_mirror_step();
        let (_, rows, _) = step_rows(&ws, step).unwrap();
        assert!(matches!(rows[1], Row::Picks("Mirror Plane", "plane", 1)));
        let before = as_it_is(&ws);
        for field in [MirrorField::Items, MirrorField::Plane] {
            click_row_link(&mut ws, field);
            assert!(is_editing(&ws), "{field:?}");
            click_row_link(&mut ws, field);
            assert!(matches!(ws.tool, Tool::Idle), "{field:?}");
            assert_eq!(as_it_is(&ws), before, "{field:?}");
        }
    }

    /// A step that mirrored what was selected, with nothing named in it.
    #[test]
    fn a_mirror_step_of_the_selection_opens_with_its_bodies() {
        let (mut s, _, block, _) = plate_and_block(hole());
        s.selection = vec![Pick::Body { body: block }];
        let (mut ws, step) = opened_mirror(s, json!({"origin": [0, 0, 0], "normal": [1, 0, 0]}));
        assert!(matches!(&step_rows(&ws, step).unwrap().1[0], Row::Chips("To Mirror", p) if *p == [Pick::Body { body: block }]));
        click_row_link(&mut ws, MirrorField::Items);
        assert_eq!(mirroring(&mut ws).selection(), [Pick::Body { body: block }]);
        let plate = ws.session.doc.bodies.iter().find(|b| b.id != block).unwrap().id;
        ws.session.selection = vec![Pick::Body { body: plate }];
        ws.mirror_selected_bodies();
        click_row_link(&mut ws, MirrorField::Items);
        let p = step_params(&ws, step);
        assert_eq!((&p["items"], &p["origin"]), (&json!([block.0, plate.0]), &json!([0, 0, 0])));
        assert_eq!(ws.session.doc.bodies.len(), 4);
    }

    #[test]
    fn editing_to_mirror_rolls_the_model_back() {
        let (mut ws, step, block, wall) = mirror_step(true);
        let hovered = |ws: &mut Workspace| {
            ws.history.hovered = ws.history.open.map(|i| (i, ws.now));
            ws.shown_step()
        };
        assert_eq!(hovered(&mut ws), Some(step), "its look shows");
        click_row_link(&mut ws, MirrorField::Items);
        frames(&mut ws);
        assert_eq!((ws.session.doc.bodies.len(), ws.shown_doc().bodies.len()), (2, 3));
        assert_eq!(mirroring(&mut ws).field, Some(MirrorField::Items));
        let badges: Vec<_> = ws.mirror_badges().into_iter().map(|b| b.0).collect();
        assert_eq!(badges, [Some(block), Some(wall)]);
        assert_eq!(hovered(&mut ws), None, "nor from its row under the pointer");
        assert!(ws.mirror_tile_spot(0).is_none(), "no squares");
        assert_eq!(mirroring(&mut ws).plane.map(|p| p.0), Some(MirrorPlane::World(0)));
    }

    #[test]
    fn editing_the_plane_shows_its_badge_and_the_squares() {
        for copy in [true, false] {
            let (mut ws, _, block, _) = mirror_step(copy);
            click_row_link(&mut ws, MirrorField::Plane);
            frames(&mut ws);
            assert!(ws.has_live_preview());
            assert_eq!(ws.mirror_badges().into_iter().map(|b| b.0).collect::<Vec<_>>(), [None]);
            assert_eq!(ws.mirror_shows_picked(), Some(vec![]));
            assert!(ws.session.selection.is_empty(), "nothing lit in Items");
            assert!(ws.mirror_tile_spot(2).is_some());
            let grey = shapecraft_render::SceneColors::default().body;
            let ghosts: Vec<_> = ws.boolean_ghosts().into_iter().map(|g| g.1).collect();
            assert_eq!(ghosts, if copy { vec![] } else { vec![grey] }, "what moves away is see-through grey");
            // A body clicked in Items is no plane.
            ws.session.selection = vec![block];
            ws.mirror_selected_bodies();
            assert!(ws.session.selection.is_empty());
        }
    }

    /// Takes the block out of the field being edited.
    fn without_the_block(ws: &mut Workspace, block: Pick) {
        mirror_drop(ws, Some(block));
        frames(ws);
        assert!(is_editing(ws));
    }

    #[test]
    fn the_fields_done_writes_the_step() {
        let ways: [(&str, fn(&mut Workspace)); 4] = [
            ("row", |ws| click_row_link(ws, MirrorField::Items)),
            ("bottom", |ws| ws.press_done()),
            ("Enter", |ws| ws.key(egui::Key::Enter, egui::Modifiers::NONE)),
            ("empty click", |ws| click_spot(ws, EMPTY)),
        ];
        for (way, done) in ways {
            let (mut ws, step, block, _) = mirror_step(true);
            let (depth, was) = (ws.session.undo_depth(), step_params(&ws, step));
            click_row_link(&mut ws, MirrorField::Items);
            without_the_block(&mut ws, block);
            done(&mut ws);
            let now = step_params(&ws, step);
            assert_eq!((&now["items"], &now["faces"]), (&json!([]), &was["faces"]), "{way}");
            assert_eq!(ws.session.doc.bodies.len(), 2, "{way}: no copy of the block");
            assert_eq!(ws.history.open, Some(step), "{way}");
            assert!(matches!(ws.tool, Tool::Idle) && !ws.session.at_breakpoint(), "{way}");
            assert_eq!(ws.session.undo_depth(), depth + 1, "{way}: one undo step");
            frames(&mut ws);
            assert_eq!((ws.history.open, ws.session.undo_depth()), (Some(step), depth + 1), "{way}");
            ws.run("undo", json!({})).unwrap();
            assert_eq!((step_params(&ws, step), ws.session.doc.bodies.len()), (was, 3), "{way}");
        }
    }

    #[test]
    fn a_project_saved_after_a_fields_done_reopens_the_same() {
        let (mut ws, step, block, _) = mirror_step(true);
        click_row_link(&mut ws, MirrorField::Items);
        without_the_block(&mut ws, block);
        click_row_link(&mut ws, MirrorField::Items);
        let path = std::env::temp_dir().join(format!("shapecraft-mirror-step-{}.shapecraft", std::process::id()));
        let kernel = Arc::new(shapecraft_kernel_occt::OcctKernel::new());
        shapecraft_doc::project::save(&ws.session.doc, kernel.as_ref(), &path).unwrap();
        let doc = shapecraft_doc::project::load(kernel.as_ref(), &path);
        std::fs::remove_dir_all(&path).unwrap();
        let again = shapecraft_engine::Session::with_document(kernel, doc.unwrap(), None);
        assert_eq!(again.all_steps()[step].entries[0].params, step_params(&ws, step));
        assert_eq!((again.all_steps().len(), again.doc.bodies.len()), (ws.session.all_steps().len(), 2));
        assert!(!again.at_breakpoint());
    }

    #[test]
    fn escape_cancel_and_undo_end_the_field_and_keep_the_card() {
        use crate::workspace::toolbar::{Action, UiAction};
        let ways: [(&str, fn(&mut Workspace)); 4] = [
            ("Escape", |ws| ws.key(egui::Key::Escape, egui::Modifiers::NONE)),
            ("Cancel", |ws| ws.ui_action(UiAction::ToolCancel)),
            ("undo", |ws| ws.act(Action::Command("undo"), "Undo")),
            ("redo", |ws| ws.act(Action::Command("redo"), "Redo")),
        ];
        for (way, leave) in ways {
            let (mut ws, _, block, _) = mirror_step(true);
            let before = as_it_is(&ws);
            click_row_link(&mut ws, MirrorField::Items);
            without_the_block(&mut ws, block);
            leave(&mut ws);
            assert!(matches!(ws.tool, Tool::Idle), "{way}");
            assert_eq!(as_it_is(&ws), before, "{way}");
            frames(&mut ws);
            assert_eq!(as_it_is(&ws), before, "{way}");
        }
    }

    #[test]
    fn cancel_takes_back_every_edit() {
        let (mut ws, step, block, _) = mirror_step(true);
        let before = as_it_is(&ws);
        click_row_link(&mut ws, MirrorField::Items);
        without_the_block(&mut ws, block);
        click_row_link(&mut ws, MirrorField::Items);
        click_row_link(&mut ws, MirrorField::Items);
        ws.session.selection = vec![block];
        ws.mirror_selected_bodies();
        click_row_link(&mut ws, MirrorField::Items);
        assert_eq!(step_params(&ws, step)["items"].as_array().unwrap().len(), 1);
        apply(&mut ws, Source::Step(step), "copy", json!(false));
        assert_eq!(step_params(&ws, step)["copy"], json!(false));
        click_text(&mut ws, "Cancel", 0);
        assert_eq!(ws.history.open, None);
        ws.history.open = before.3;
        assert_eq!(as_it_is(&ws), before);
    }

    #[test]
    fn editing_one_field_ends_the_other_as_done() {
        let (mut ws, step, block, _) = mirror_step(true);
        click_row_link(&mut ws, MirrorField::Items);
        without_the_block(&mut ws, block);
        click_row_link(&mut ws, MirrorField::Plane);
        assert_eq!(mirroring(&mut ws).field, Some(MirrorField::Plane));
        assert_eq!(mirroring(&mut ws).picks.len(), 1);
        ws.escape();
        assert_eq!(step_params(&ws, step)["items"], json!([]));
        assert_eq!(ws.history.open, Some(step));
    }

    #[test]
    fn a_sketch_line_picked_for_a_step_is_kept_as_its_plane() {
        let (mut s, _, block, _) = plate_and_block(hole());
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("line", &json!({"a": [2, -30], "b": [2, 30]})).unwrap();
        let sketch = s.active_sketch.unwrap();
        s.execute("exit_sketching", &json!({})).unwrap();
        let (mut ws, step) = opened_mirror(s, json!({"items": [block.0], "plane": {"world": "yz"}}));
        click_row_link(&mut ws, MirrorField::Plane);
        let mut t = mirroring(&mut ws).clone();
        t.click(&ws.session, crate::workspace::tools::MirrorHit::Pick(Pick::SketchEntity { sketch, entity: 0 }), glam::DVec3::ZERO);
        assert_eq!(t.plane_noun(), Some("line"));
        ws.set_mirror(t);
        click_row_link(&mut ws, MirrorField::Plane);
        let p = step_params(&ws, step);
        assert!(p.get("plane").is_none(), "{p}");
        assert_eq!(p["origin"], json!([2.0, -30.0, 0.0]));
        assert_eq!(p["normal"].as_array().unwrap()[0].as_f64().map(f64::abs), Some(1.0));
        assert!(matches!(step_rows(&ws, step).unwrap().1[1], Row::Picks("Mirror Plane", "plane", 1)));
    }

    #[test]
    fn a_new_plane_takes_the_place_of_a_bare_one() {
        let (mut ws, step) = old_mirror_step();
        click_row_link(&mut ws, MirrorField::Plane);
        let square = ws.mirror_tile_spot(2).unwrap();
        click_spot(&mut ws, square);
        assert_eq!(mirroring(&mut ws).plane.map(|p| p.0), Some(MirrorPlane::World(2)));
        click_row_link(&mut ws, MirrorField::Plane);
        let p = step_params(&ws, step);
        assert_eq!(p["plane"], json!({"world": "xy"}));
        assert!(p.get("origin").is_none() && p.get("normal").is_none(), "{p}");
    }

    #[test]
    fn picks_that_cannot_be_mirrored_stay_in_the_field() {
        let ways: [fn(&mut Workspace); 3] =
            [|ws| click_row_link(ws, MirrorField::Items), |ws| click_row_link(ws, MirrorField::Plane), |ws| ws.press_done()];
        for done in ways {
            let (mut ws, step, _, wall) = mirror_step(true);
            let before = (step_params(&ws, step), ws.session.undo_depth());
            click_row_link(&mut ws, MirrorField::Items);
            let side =
                Pick::Face { body: wall.body().unwrap(), face: u32::from(wall == Pick::Face { body: wall.body().unwrap(), face: 0 }) };
            let mut t = mirroring(&mut ws).clone();
            t.picks.push((side, glam::DVec3::ZERO));
            let picks = t.selection();
            ws.set_mirror(t);
            frames(&mut ws);
            ws.toasts.clear();
            done(&mut ws);
            frames(&mut ws);
            assert_eq!(mirroring(&mut ws).selection(), picks);
            assert_eq!(mirroring(&mut ws).field, Some(MirrorField::Items));
            assert!(ws.toasts.iter().any(|t| t.text.contains("on their own")), "it says why");
            ws.escape();
            assert_eq!((step_params(&ws, step), ws.session.undo_depth()), before);
        }
    }

    #[test]
    fn a_field_with_a_half_missing_stays_open() {
        let ways: [fn(&mut Workspace); 3] =
            [|ws| click_row_link(ws, MirrorField::Plane), |ws| ws.key(egui::Key::Enter, egui::Modifiers::NONE), |ws| click_spot(ws, EMPTY)];
        for done in ways {
            let (mut ws, _, _, _) = mirror_step(true);
            let before = as_it_is(&ws);
            click_row_link(&mut ws, MirrorField::Plane);
            mirror_drop(&mut ws, None);
            frames(&mut ws);
            done(&mut ws);
            assert!(is_editing(&ws) && mirroring(&mut ws).picks.len() == 2);
            assert!(ws.toasts.iter().any(|t| t.text == "Pick at least one"));
            ws.escape();
            assert_eq!(as_it_is(&ws), before);
        }
    }

    /// The step's own copy of the block has a rounded edge.
    fn with_a_fillet_on_the_copy() -> (Workspace, usize, Pick) {
        let (mut ws, step, block, wall) = mirror_step(true);
        let known = [block.body(), wall.body()];
        let copy = ws.session.doc.bodies.iter().find(|b| !known.contains(&Some(b.id))).unwrap().id;
        ws.session.execute("fillet", &json!({"body": copy.0, "edges": [0], "radius": 1})).unwrap();
        ws.session.selection.clear();
        ws.open_history_step(step);
        frames(&mut ws);
        (ws, step, block)
    }

    #[test]
    fn picks_a_later_step_refuses_stay_in_the_field() {
        let (mut ws, step, block) = with_a_fillet_on_the_copy();
        let before = as_it_is(&ws);
        click_row_link(&mut ws, MirrorField::Items);
        without_the_block(&mut ws, block);
        click_row_link(&mut ws, MirrorField::Items);
        assert_eq!(mirroring(&mut ws).picks.len(), 1, "the picks stay");
        assert!(ws.session.at_breakpoint());
        assert!(ws.toasts.iter().any(|t| t.text.contains("Fillet 01")), "it names the step");
        ws.escape();
        assert_eq!(as_it_is(&ws), before);
        assert!(ws.session.all_steps()[step].error.is_none());
    }

    #[test]
    fn a_chip_closed_on_a_mirror_step_applies_at_once() {
        let (mut ws, step, _, wall) = mirror_step(true);
        let depth = ws.session.undo_depth();
        // The chips' order: the wall, then the block.
        click_text(&mut ws, "×", 1);
        assert!(!is_editing(&ws));
        assert_eq!(step_params(&ws, step)["items"], json!([]));
        assert!(matches!(&step_rows(&ws, step).unwrap().1[0], Row::Chips(_, p) if *p == [wall]));
        assert_eq!((ws.session.doc.bodies.len(), ws.session.undo_depth()), (2, depth + 1));
        assert_eq!(ws.history.open, Some(step));
    }

    #[test]
    fn a_chip_that_cannot_go_opens_the_field_without_it() {
        let boss = json!({"kind": "box", "at": [12, 10, 10], "length": 4, "width": 4, "height": 4, "result": "union"});
        let (s, plate, _, faces) = plate_and_block(boss);
        assert_eq!(faces.len(), 5, "four walls and the top");
        let (mut ws, step) = opened_mirror(s, json!({"faces": [{"body": plate.0, "faces": faces}], "plane": {"world": "yz"}}));
        let before = as_it_is(&ws);
        click_text(&mut ws, "×", 0);
        let out = Pick::Face { body: plate, face: faces[0] };
        let left = mirroring(&mut ws).selection();
        assert!(left.len() == 4 && !left.contains(&out), "{left:?}");
        assert_eq!(mirroring(&mut ws).field, Some(MirrorField::Items));
        ws.escape();
        assert_eq!(as_it_is(&ws), before);
        assert_eq!(ws.history.open, Some(step));
    }

    #[test]
    fn the_last_chip_or_the_planes_starts_picking() {
        let (mut ws, _) = old_mirror_step();
        let before = as_it_is(&ws);
        for (chip, field) in [(0, MirrorField::Items), (1, MirrorField::Plane)] {
            click_text(&mut ws, "×", chip);
            let t = mirroring(&mut ws);
            assert_eq!((t.field, t.picks.len(), t.plane.is_some()), (Some(field), chip, chip == 0));
            ws.escape();
            assert_eq!(as_it_is(&ws), before);
        }
    }

    #[test]
    fn keep_original_on_a_step_applies_at_once() {
        let (mut ws, step, _, _) = mirror_step(true);
        apply(&mut ws, Source::Step(step), "copy", json!(false));
        assert_eq!(step_params(&ws, step)["copy"], json!(false));
        assert_eq!(ws.session.doc.bodies.len(), 2);
        assert!(!is_editing(&ws));
    }

    /// While a field is edited, the switch and the other row's chips wait for its Done.
    #[test]
    fn the_whole_card_changes_what_is_edited() {
        let (mut ws, step, block, _) = mirror_step(true);
        let before = step_params(&ws, step);
        click_row_link(&mut ws, MirrorField::Plane);
        let open = ws.history.open.unwrap();
        apply(&mut ws, Source::Step(open), "copy", json!(false));
        click_text(&mut ws, "×", 1);
        assert_eq!(mirroring(&mut ws).field, Some(MirrorField::Plane));
        assert!(!mirroring(&mut ws).keep && !mirroring(&mut ws).selection().contains(&block));
        assert_eq!(step_params(&ws, open), before);
        let depth = ws.session.undo_depth();
        click_row_link(&mut ws, MirrorField::Plane);
        let p = step_params(&ws, step);
        assert_eq!((&p["copy"], &p["items"], &p["plane"]), (&json!(false), &json!([]), &before["plane"]));
        assert_eq!(ws.session.undo_depth(), depth, "the rollback's place in the undo history is the edit's");
    }

    #[test]
    fn closing_the_card_while_editing_restores_the_model() {
        for other in [None, Some(0), Some(4)] {
            let (mut ws, step, block) = with_a_fillet_on_the_copy();
            // Something after it too, held back by a breakpoint that was there before.
            ws.session.execute("primitive", &json!({"kind": "box", "at": [0, 60, 0], "length": 5, "width": 5, "height": 5})).unwrap();
            ws.session.execute("set_breakpoint", &json!({"before": step + 2})).unwrap();
            ws.open_history_step(step);
            let before = as_it_is(&ws);
            click_row_link(&mut ws, MirrorField::Items);
            without_the_block(&mut ws, block);
            // Rolled back, the breakpoint's row is before the step's.
            let row = other.map(|i: usize| i + usize::from(i >= step));
            match row {
                Some(row) => ws.open_history_step(row),
                None => ws.history.open = None,
            }
            frames(&mut ws);
            assert!(!is_editing(&ws), "{other:?}");
            let after = as_it_is(&ws);
            assert_eq!((&after.0, &after.1, after.2), (&before.0, &before.1, before.2), "{other:?}");
            assert_eq!(after.3, other);
        }
    }

    /// A breakpoint there was already, anywhere, is where it was after an edit or an Escape.
    #[test]
    fn a_breakpoint_stays_where_it_was_through_an_edit() {
        for before in 1..=4 {
            let (mut ws, step, block, _) = mirror_step(true);
            ws.session.execute("primitive", &json!({"kind": "box", "at": [0, 60, 0], "length": 5, "width": 5, "height": 5})).unwrap();
            ws.session.execute("set_breakpoint", &json!({"before": before})).unwrap();
            let row = step + usize::from(before <= step);
            ws.open_history_step(row);
            let was = as_it_is(&ws);
            click_row_link(&mut ws, MirrorField::Items);
            assert_eq!(ws.session.doc.bodies.len(), 2, "{before}: the model before the step");
            without_the_block(&mut ws, block);
            ws.escape();
            assert_eq!(as_it_is(&ws), was, "{before}");
            click_row_link(&mut ws, MirrorField::Items);
            without_the_block(&mut ws, block);
            click_row_link(&mut ws, MirrorField::Items);
            assert_eq!(step_params(&ws, row)["items"], json!([]), "{before}");
            assert_eq!((ws.session.undo_depth(), ws.history.open), (was.2 + 1, Some(row)), "{before}");
            assert_eq!(ws.session.all_steps()[before].kind, "breakpoint", "{before}");
        }
    }

    /// The mirror with a fillet on its copy and a box after it, To Mirror being edited, with the breakpoint the user had
    /// `held` steps after the mirror (None: there was none). Also the steps' names from before.
    fn edited_with_later_steps(held: Option<usize>) -> (Workspace, usize, Pick, Vec<String>) {
        let (mut ws, step, block) = with_a_fillet_on_the_copy();
        ws.session.execute("primitive", &json!({"kind": "box", "at": [0, 60, 0], "length": 5, "width": 5, "height": 5})).unwrap();
        if let Some(held) = held {
            ws.session.execute("set_breakpoint", &json!({"before": step + held})).unwrap();
        }
        ws.open_history_step(step + usize::from(held == Some(0)));
        frames(&mut ws);
        let before = names(&ws);
        click_row_link(&mut ws, MirrorField::Items);
        frames(&mut ws);
        assert!(is_editing(&ws));
        (ws, step, block, before)
    }

    fn names(ws: &Workspace) -> Vec<String> {
        ws.session.all_steps().into_iter().map(|h| h.label).collect()
    }

    fn place(ws: &Workspace, name: &str) -> usize {
        names(ws).iter().position(|n| n == name).unwrap()
    }

    #[test]
    fn deleting_the_step_whose_field_is_edited_leaves_no_breakpoint_of_its_own() {
        for held in [None, Some(0), Some(1), Some(2)] {
            let (mut ws, _, _, before) = edited_with_later_steps(held);
            let mirror = place(&ws, "Mirror 01");
            crate::workspace::history::delete_step(&mut ws, mirror);
            frames(&mut ws);
            let want: Vec<_> = before.into_iter().filter(|n| n != "Mirror 01").collect();
            assert_eq!(names(&ws), want, "{held:?}");
            assert!(matches!(ws.tool, Tool::Idle) && ws.history.open.is_none(), "{held:?}");
        }
    }

    #[test]
    fn a_later_step_deleted_keeps_the_field_open() {
        for held in [None, Some(0), Some(1), Some(2)] {
            for gone in ["Fillet 01", "Box 03"] {
                for apply in [false, true] {
                    let (mut ws, _, block, before) = edited_with_later_steps(held);
                    let was = step_params(&ws, place(&ws, "Mirror 01"));
                    let later = place(&ws, gone);
                    crate::workspace::history::delete_step(&mut ws, later);
                    frames(&mut ws);
                    assert!(is_editing(&ws), "{held:?} {gone}");
                    if gone == "Fillet 01" {
                        without_the_block(&mut ws, block);
                    }
                    mirror_edit_end(&mut ws, apply);
                    frames(&mut ws);
                    let mut want: Vec<_> = before.iter().filter(|n| *n != gone).cloned().collect();
                    // With nothing left after it a breakpoint holds nothing back.
                    if want.last().is_some_and(|n| n == "Breakpoint") {
                        want.pop();
                    }
                    assert_eq!(names(&ws), want, "{held:?} {gone}");
                    let step = place(&ws, "Mirror 01");
                    assert_eq!(ws.history.open, Some(step), "{held:?} {gone}");
                    let changed = apply && gone == "Fillet 01";
                    assert_eq!(step_params(&ws, step) != was, changed, "{held:?} {gone} {apply}");
                }
            }
        }
    }

    #[test]
    fn a_later_step_moved_above_the_edited_one_keeps_the_field_open() {
        for held in [None, Some(0), Some(1), Some(2)] {
            let (mut ws, _, _, before) = edited_with_later_steps(held);
            let (from, to) = (place(&ws, "Box 03"), place(&ws, "Breakpoint"));
            ws.run("move_step", json!({"step": from, "before": to})).unwrap();
            frames(&mut ws);
            assert!(is_editing(&ws), "{held:?}");
            ws.escape();
            frames(&mut ws);
            let mut want: Vec<_> = before.into_iter().filter(|n| n != "Box 03").collect();
            if want.last().is_some_and(|n| n == "Breakpoint") {
                want.pop();
            }
            // With the breakpoint right before the mirror it goes in before both.
            let at = want.iter().position(|n| *n == if held == Some(0) { "Breakpoint" } else { "Mirror 01" }).unwrap();
            want.insert(at, "Box 03".into());
            assert_eq!(names(&ws), want, "{held:?}");
            assert_eq!(ws.history.open, Some(place(&ws, "Mirror 01")), "{held:?}");
        }
    }

    #[test]
    fn a_step_renamed_while_editing_keeps_the_field_open() {
        for name in ["Mirror 01", "Fillet 01"] {
            let (mut ws, _, _, before) = edited_with_later_steps(Some(2));
            let at = place(&ws, name);
            ws.run("rename_step", json!({"step": at, "name": "Other"})).unwrap();
            frames(&mut ws);
            assert!(is_editing(&ws), "{name}");
            ws.escape();
            let want: Vec<_> = before.iter().map(|n| if n == name { "Other".to_string() } else { n.clone() }).collect();
            assert_eq!(names(&ws), want);
        }
    }

    #[test]
    fn a_breakpoint_the_user_moves_while_editing_stays_there() {
        for held in [None, Some(0), Some(2)] {
            let (mut ws, step, _, before) = edited_with_later_steps(held);
            ws.run("set_breakpoint", json!({"before": step + 1})).unwrap();
            frames(&mut ws);
            assert!(!is_editing(&ws), "{held:?}");
            let mut want: Vec<_> = before.iter().filter(|n| *n != "Breakpoint").cloned().collect();
            want.insert(step + 1, "Breakpoint".into());
            assert_eq!(names(&ws), want, "{held:?}");
            // Or takes away.
            let (mut ws, _, _, before) = edited_with_later_steps(held);
            let at = place(&ws, "Breakpoint");
            crate::workspace::history::delete_step(&mut ws, at);
            frames(&mut ws);
            assert!(!is_editing(&ws), "{held:?}");
            assert_eq!(names(&ws), before.into_iter().filter(|n| n != "Breakpoint").collect::<Vec<_>>(), "{held:?}");
        }
    }

    /// An earlier sketch opened from History while a field is edited: the model is whole again once the sketch is left.
    #[test]
    fn a_sketch_opened_while_editing_leaves_no_breakpoint() {
        for last in [true, false] {
            let (mut s, _, block, _) = plate_and_block(hole());
            s.execute("sketch", &json!({"plane": "xy"})).unwrap();
            s.execute("line", &json!({"a": [2, -30], "b": [2, 30]})).unwrap();
            s.execute("exit_sketching", &json!({})).unwrap();
            if !last {
                s.execute("primitive", &json!({"kind": "box", "at": [0, 60, 0], "length": 5, "width": 5, "height": 5})).unwrap();
            }
            let (mut ws, _) = opened_mirror(s, json!({"items": [block.0], "plane": {"world": "yz"}}));
            let before = names(&ws);
            click_row_link(&mut ws, MirrorField::Items);
            let sketch = place(&ws, "Sketch 01");
            ws.edit_sketch_step(sketch);
            frames(&mut ws);
            assert!(!is_editing(&ws) && ws.session.active_sketch.is_some(), "{last}");
            ws.run("exit_sketching", json!({})).unwrap();
            frames(&mut ws);
            assert_eq!(names(&ws), before, "{last}");
        }
    }

    /// A box made after everything and undone, so Redo brings it back; the step's card open.
    fn with_redo(ws: &mut Workspace, step: usize) {
        ws.session.execute("primitive", &json!({"kind": "box", "at": [0, 60, 0], "length": 5, "width": 5, "height": 5})).unwrap();
        ws.session.execute("undo", &json!({})).unwrap();
        ws.session.selection.clear();
        ws.open_history_step(step);
        frames(ws);
        assert!(ws.session.can_redo());
    }

    #[test]
    fn redo_is_still_there_after_an_edit_that_changes_nothing() {
        let escape: fn(&mut Workspace, Pick) = |ws, block| {
            click_row_link(ws, MirrorField::Items);
            without_the_block(ws, block);
            ws.escape();
        };
        let unchanged: fn(&mut Workspace, Pick) = |ws, _| {
            click_row_link(ws, MirrorField::Items);
            click_row_link(ws, MirrorField::Plane);
            click_row_link(ws, MirrorField::Plane);
        };
        // The fillet can't do without the copy.
        let refused: fn(&mut Workspace, Pick) = |ws, block| {
            click_row_link(ws, MirrorField::Items);
            without_the_block(ws, block);
            click_row_link(ws, MirrorField::Items);
            assert!(is_editing(ws));
            ws.escape();
        };
        let refused_chip: fn(&mut Workspace, Pick) = |ws, _| {
            click_text(ws, "×", 1);
            assert!(is_editing(ws));
            ws.escape();
        };
        for (way, leave) in [("Esc", escape), ("Done", unchanged), ("refused Done", refused), ("refused ×", refused_chip)] {
            let (mut ws, step, block) = with_a_fillet_on_the_copy();
            with_redo(&mut ws, step);
            let before = as_it_is(&ws);
            leave(&mut ws, block);
            frames(&mut ws);
            assert_eq!(as_it_is(&ws), before, "{way}");
            assert!(ws.session.can_redo(), "{way}");
            ws.run("redo", json!({})).unwrap();
            assert_eq!(ws.session.doc.bodies.len(), before.1.len() + 1, "{way}: the box again");
            assert!(!ws.session.can_redo(), "{way}");
        }
        // A change made ends it, as any does.
        let (mut ws, step, block, _) = mirror_step(true);
        with_redo(&mut ws, step);
        click_row_link(&mut ws, MirrorField::Items);
        without_the_block(&mut ws, block);
        click_row_link(&mut ws, MirrorField::Items);
        assert!(!ws.session.can_redo());
    }

    /// A step that names a body the model no longer has: Escape leaves it, a Done takes the body out of it.
    #[test]
    fn a_done_takes_lost_picks_out_of_the_step() {
        let (mut ws, step) = old_mirror_step();
        let block = step_params(&ws, step)["items"][0].clone();
        ws.session.doc.history[step].entries[0].params["items"] = json!([block, 999]);
        let before = as_it_is(&ws);
        click_row_link(&mut ws, MirrorField::Items);
        assert_eq!(mirroring(&mut ws).picks.len(), 1);
        ws.escape();
        assert_eq!(as_it_is(&ws), before);
        click_row_link(&mut ws, MirrorField::Items);
        click_row_link(&mut ws, MirrorField::Items);
        let p = step_params(&ws, step);
        assert_eq!((&p["items"], &p["origin"]), (&json!([block]), &json!([5, 0, 0])));
    }

    /// A plate with a tall post at one end: nothing of the body is at the middle of the top of its box.
    #[test]
    fn an_edited_steps_badges_are_on_the_body_and_the_wall() {
        // Where the badge of To Mirror sits, for a step with what `picked` names.
        let badge = |picked: fn(ItemId, Vec<u32>) -> Value| {
            let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Mirror badge");
            s.execute("primitive", &json!({"kind": "box", "at": [30, 0, 0], "length": 60, "width": 20, "height": 5})).unwrap();
            let body = s.doc.bodies[0].id;
            for add in [
                json!({"kind": "box", "at": [5, 0, 5], "length": 10, "width": 10, "height": 40, "result": "union", "from": [body.0]}),
                json!({"kind": "cylinder", "at": [45, 0, 0], "diameter": 6, "height": 5, "result": "subtract", "from": [body.0]}),
            ] {
                s.execute("primitive", &add).unwrap();
            }
            let wall = face_between(&s, body, 41.0, 49.0);
            assert_eq!((s.doc.bodies.len(), wall.len()), (1, 1));
            let mut params = picked(body, wall);
            (params["origin"], params["normal"]) = (json!([30, 0, 0]), json!([1, 0, 0]));
            let (mut ws, _) = opened_mirror(s, params);
            click_row_link(&mut ws, MirrorField::Items);
            mirroring(&mut ws).picks[0].1
        };

        let at = badge(|body, _| json!({"items": [body.0]}));
        let on_plate = (at.z - 5.0).abs() < 1e-3 && (0.0..=60.0).contains(&at.x) && at.y.abs() <= 10.0;
        let on_post = (at.z - 45.0).abs() < 1e-3 && (0.0..=10.0).contains(&at.x) && at.y.abs() <= 5.0;
        assert!(on_plate || on_post, "on a top of the body: {at}");

        let at = badge(|body, wall| json!({"faces": [{"body": body.0, "faces": wall}]}));
        let from_axis = glam::dvec2(at.x - 45.0, at.y).length();
        assert!((from_axis - 3.0).abs() < 0.1 && (0.0..=5.0).contains(&at.z), "on the hole's wall: {at}");
    }

    /// A plate with holes A to D along y at x -30, each its own step after the plate's. C is the wide one.
    fn four_holes() -> (shapecraft_engine::Session, ItemId) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Four holes");
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 110, "width": 70, "height": 8})).unwrap();
        for (y, d) in [(-24, 6), (-9, 7), (8, 12), (25, 6)] {
            s.execute("primitive", &json!({"kind": "cylinder", "at": [-30, y, 0], "diameter": d, "height": 8, "result": "subtract"}))
                .unwrap();
        }
        let plate = s.doc.bodies[0].id;
        s.selection.clear();
        (s, plate)
    }

    /// The round walls on one side of the plate of [`four_holes`], by where along y they are: number and place.
    fn walls(s: &shapecraft_engine::Session, plate: ItemId, copies: bool) -> Vec<(u32, i64)> {
        let shape = &s.doc.body(plate).unwrap().shape;
        let (lo, hi) = if copies { (20.0, 40.0) } else { (-40.0, -20.0) };
        let middle = |f: u32| {
            let bb = s.kernel.bounds(&s.kernel.face(shape, f).unwrap()).unwrap();
            (f, ((bb.min.y + bb.max.y) / 2.0).round() as i64)
        };
        let mut found: Vec<_> = face_between(s, plate, lo, hi).into_iter().map(middle).collect();
        found.sort_by_key(|w| w.1);
        found
    }

    fn wall_at(s: &shapecraft_engine::Session, plate: ItemId, y: i64) -> Pick {
        Pick::Face { body: plate, face: walls(s, plate, false).iter().find(|w| w.1 == y).unwrap().0 }
    }

    fn click_wall(ws: &mut Workspace, pick: Pick) {
        let mut t = mirroring(ws).clone();
        t.click(&ws.session, crate::workspace::tools::MirrorHit::Pick(pick), glam::DVec3::ZERO);
        ws.set_mirror(t);
    }

    /// Hole B mirrored, its To Mirror edited, and hole A suppressed meanwhile: the walls have other numbers then.
    fn renumbered_while_edited() -> (Workspace, usize, ItemId) {
        let (s, plate) = four_holes();
        let Pick::Face { face, .. } = wall_at(&s, plate, -9) else { unreachable!() };
        let (mut ws, step) = opened_mirror(s, json!({"faces": [{"body": plate.0, "faces": [face]}], "plane": {"world": "yz"}}));
        click_row_link(&mut ws, MirrorField::Items);
        ws.run("suppress_step", json!({"step": 1})).unwrap();
        frames(&mut ws);
        assert_ne!(wall_at(&ws.session, plate, -9), Pick::Face { body: plate, face }, "it has another number now");
        (ws, step, plate)
    }

    #[test]
    fn a_picked_face_stays_picked_when_an_earlier_step_changes() {
        let (mut ws, step, plate) = renumbered_while_edited();
        let b = wall_at(&ws.session, plate, -9);
        assert_eq!((mirroring(&mut ws).selection(), &ws.session.selection), (vec![b], &vec![b]));
        click_row_link(&mut ws, MirrorField::Items);
        assert!(!is_editing(&ws));
        assert_eq!(walls(&ws.session, plate, true).iter().map(|w| w.1).collect::<Vec<_>>(), [-9]);
        assert_eq!(ws.session.all_steps()[step].error, None);
    }

    /// The holes at -9 and 8 mirrored, the one at 8 out: the step's card open.
    fn mirror_with_a_hole_out() -> (Workspace, usize, ItemId) {
        let (s, plate) = four_holes();
        let [kept, gone] = [-9, 8].map(|y| walls(&s, plate, false).iter().find(|w| w.1 == y).unwrap().0);
        let (mut ws, step) = opened_mirror(s, json!({"faces": [{"body": plate.0, "faces": [kept, gone]}], "plane": {"world": "yz"}}));
        ws.run("suppress_step", json!({"step": 3})).unwrap();
        frames(&mut ws);
        assert!(ws.session.all_steps()[step].missing.is_some());
        (ws, step, plate)
    }

    fn copies(ws: &Workspace, plate: ItemId) -> Vec<i64> {
        walls(&ws.session, plate, true).iter().map(|w| w.1).collect()
    }

    #[test]
    fn a_mirror_keeps_a_face_that_is_gone_unless_its_chip_is_closed() {
        for change in ["plane", "faces", "chip"] {
            let (mut ws, step, plate) = mirror_with_a_hole_out();
            click_row_link(&mut ws, if change == "plane" { MirrorField::Plane } else { MirrorField::Items });
            if change == "plane" {
                let mut t = mirroring(&mut ws).clone();
                t.plane = Some((MirrorPlane::Free { origin: glam::DVec3::X, normal: glam::DVec3::X }, glam::DVec3::X));
                ws.set_mirror(t);
            } else {
                let c = wall_at(&ws.session, plate, 25);
                click_wall(&mut ws, c);
            }
            if change == "chip" {
                assert!(matches!(&step_rows(&ws, ws.history.open.unwrap()).unwrap().1[0], Row::Chips(_, p) if p.len() == 3));
                let gone = mirroring(&mut ws).gone[0];
                mirror_drop(&mut ws, Some(gone));
            }
            let field = mirroring(&mut ws).field.unwrap();
            click_row_link(&mut ws, field);
            assert!(!is_editing(&ws));
            ws.run("suppress_step", json!({"step": 3, "suppressed": false})).unwrap();
            assert_eq!(ws.session.all_steps()[step].problem(), None, "{change}");
            let want: &[i64] = match change {
                "plane" => &[-9, 8],
                "faces" => &[-9, 8, 25],
                _ => &[-9, 25],
            };
            assert_eq!(copies(&ws, plate), want, "{change}");
        }
    }

    #[test]
    fn a_turn_keeps_a_face_that_is_gone_unless_its_chip_is_closed() {
        for change in ["angle", "faces", "chip"] {
            let (mut s, plate) = four_holes();
            let of = |s: &shapecraft_engine::Session, y: i64| walls(s, plate, false).iter().find(|w| w.1 == y).unwrap().0;
            let (first, gone) = (of(&s, -9), of(&s, 8));
            let turn = json!({"faces": [{"body": plate.0, "faces": [first, gone]}], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 180, "copy": true, "tool": "axis"});
            s.execute("rotate", &turn).unwrap();
            s.selection.clear();
            let step = s.all_steps().len() - 1;
            let mut ws = Workspace::new(s, crate::settings::Settings::default());
            ws.run("suppress_step", json!({"step": 3})).unwrap();
            ws.open_history_step(step);
            step_tool(&mut ws);
            sync_rotate_step(&mut ws);
            let more = Pick::Face { body: plate, face: of(&ws.session, 25) };
            let slot = step_picks::step_slots(&ws.session.all_steps()[step])[0];
            let before = ws.card.tool_before.as_ref().unwrap();
            let Tool::RotateAxis(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
            match change {
                "angle" => t.angle = 540.0,
                _ => t.toggle(before, more, glam::DVec3::ZERO),
            }
            if change == "chip" {
                let gone = rotate_tool(&ws).gone[0];
                rotate_step_drop(&mut ws, step, slot, gone);
            }
            sync_rotate_step(&mut ws);
            ws.tool = Tool::Idle;
            ws.run("suppress_step", json!({"step": 3, "suppressed": false})).unwrap();
            assert_eq!(ws.session.all_steps()[step].problem(), None, "{change}");
            // (Half a turn about the middle: a copy lies at minus its hole's place.)
            let want: &[i64] = match change {
                "angle" => &[-9, 8],
                "faces" => &[-9, 8, 25],
                _ => &[-9, 25],
            };
            let mut made: Vec<i64> = copies(&ws, plate).iter().map(|y| -y).collect();
            made.sort_unstable();
            assert_eq!(made, want, "{change}");
        }
    }

    /// The other cards that send a list of edges or faces send the one that is gone too.
    #[test]
    fn a_fillet_and_a_shell_keep_what_is_gone() {
        for kind in ["fillet", "shell"] {
            let (mut s, plate) = four_holes();
            let shape = s.doc.body(plate).unwrap().shape.clone();
            let (list, size) = if kind == "fillet" { ("edges", "radius") } else { ("faces", "thickness") };
            let picks: Vec<u32> = if kind == "fillet" {
                let wall = walls(&s, plate, false).iter().find(|w| w.1 == 8).unwrap().0;
                let upright = |e: &u32| {
                    let bb = s.kernel.bounds(&s.kernel.edge(&shape, *e).unwrap()).unwrap();
                    bb.max.z - bb.min.z > 7.9 && bb.max.x - bb.min.x < 1e-3 && bb.min.x > 54.0
                };
                let corner = (0..s.kernel.edge_count(&shape).unwrap()).find(upright).unwrap();
                vec![corner, s.kernel.face_edges(&shape, wall).unwrap()[0]]
            } else {
                let flat = |f: &u32| s.kernel.face_plane(&shape, *f).ok().flatten().is_some_and(|p| p.normal.z > 0.9);
                vec![(0..s.kernel.face_count(&shape).unwrap()).find(flat).unwrap(), walls(&s, plate, false)[0].0]
            };
            let gone = if kind == "fillet" { 3 } else { 1 };
            s.execute(kind, &json!({"body": plate.0, (list): picks, (size): 1})).unwrap();
            s.selection.clear();
            let step = s.all_steps().len() - 1;
            let mut ws = Workspace::new(s, crate::settings::Settings::default());
            ws.run("suppress_step", json!({"step": gone})).unwrap();
            assert!(ws.session.all_steps()[step].missing.is_some(), "{kind}");
            ws.open_history_step(step);
            step_tool(&mut ws);
            assert_eq!(ws.tool.opened_step().map(|o| o.0), Some(step), "{kind}");
            ws.numeric = Some("1.5".into());
            ws.commit_tool();
            assert_eq!(step_params(&ws, step)[size], json!(1.5), "{kind}");
            ws.run("suppress_step", json!({"step": gone, "suppressed": false})).unwrap();
            assert_eq!(ws.session.all_steps()[step].problem(), None, "{kind}");
            assert_eq!(step_params(&ws, step)[list].as_array().map(Vec::len), Some(2), "{kind}");
        }
    }

    #[test]
    fn a_marked_step_says_so_in_history() {
        let (mut ws, step, _) = mirror_with_a_hole_out();
        ws.show_history = true;
        let ctx = egui::Context::default();
        // The open step's "Fix…", and the "!" on the History button.
        let marks = |ws: &mut Workspace| {
            drawn(&ctx, ws, 0.0, vec![]);
            let shapes = drawn(&ctx, ws, 0.31, vec![]);
            let badge = |s: &egui::Shape| matches!(s, egui::Shape::Circle(c) if c.fill == theme::c(0xff3c30));
            (texts(&shapes).iter().any(|t| t.0 == "Fix…"), shapes.iter().any(badge))
        };
        assert_eq!(ws.history.open, Some(step));
        assert_eq!(marks(&mut ws), (true, true));
        ws.run("suppress_step", json!({"step": 3, "suppressed": false})).unwrap();
        assert_eq!(marks(&mut ws), (false, false));
    }

    #[test]
    fn a_face_with_the_number_another_had_is_written() {
        let (mut ws, _, plate) = renumbered_while_edited();
        let (b, c) = (wall_at(&ws.session, plate, -9), wall_at(&ws.session, plate, 8));
        click_wall(&mut ws, b);
        click_wall(&mut ws, c);
        assert_eq!(mirroring(&mut ws).selection(), [c]);
        click_row_link(&mut ws, MirrorField::Items);
        assert_eq!(walls(&ws.session, plate, true).iter().map(|w| w.1).collect::<Vec<_>>(), [8]);
        // And it is that hole that is followed from then on.
        ws.run("suppress_step", json!({"step": 1, "suppressed": false})).unwrap();
        assert_eq!(walls(&ws.session, plate, true).iter().map(|w| w.1).collect::<Vec<_>>(), [8]);
    }

    #[test]
    fn the_running_tool_keeps_its_faces_when_an_earlier_step_changes() {
        let (mut s, plate) = four_holes();
        s.selection = vec![wall_at(&s, plate, -9)];
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.start_tool(crate::workspace::toolbar::ToolKind::Mirror);
        let c = wall_at(&ws.session, plate, 8);
        click_wall(&mut ws, c);
        // A flat face as the plane has a number to follow too.
        let side = |s: &shapecraft_engine::Session| {
            let shape = &s.doc.body(plate).unwrap().shape;
            let flat = |f: &u32| s.kernel.face_plane(shape, *f).ok().flatten().is_some_and(|p| p.normal.x > 0.9);
            MirrorPlane::Face { body: plate, face: (0..s.kernel.face_count(shape).unwrap()).find(flat).unwrap() }
        };
        let mut t = mirroring(&mut ws).clone();
        t.plane = Some((side(&ws.session), glam::DVec3::ZERO));
        ws.set_mirror(t);
        ws.session.execute("suppress_step", &json!({"step": 1})).unwrap();
        frames(&mut ws);
        let now = [wall_at(&ws.session, plate, -9), wall_at(&ws.session, plate, 8)];
        let plane = side(&ws.session);
        let t = mirroring(&mut ws);
        assert_eq!((t.selection(), t.plane.map(|p| p.0)), (now.to_vec(), Some(plane)));
    }

    /// The step's card is the History sidebar's: the tool's button doesn't offer options of its own.
    #[test]
    fn the_button_has_no_options_while_a_step_is_edited() {
        let (mut ws, _, _, _) = mirror_step(true);
        click_row_link(&mut ws, MirrorField::Items);
        assert_eq!((ws.running_tool().map(|d| d.label), ws.has_options()), (Some("Mirror"), false));
        ws.escape();
        ws.start_tool(crate::workspace::toolbar::ToolKind::Mirror);
        assert!(ws.has_options());
    }

    #[test]
    fn another_tool_started_while_editing_finds_the_model_restored() {
        let (mut ws, step, _, _) = mirror_step(true);
        let before = as_it_is(&ws);
        click_row_link(&mut ws, MirrorField::Items);
        ws.start_tool(crate::workspace::toolbar::ToolKind::Union);
        assert_eq!(ws.session.doc.bodies.len(), 3);
        frames(&mut ws);
        // (The step closes as with its Done.)
        let closed = (before.0.clone(), before.1.clone(), before.2, None);
        assert_eq!(as_it_is(&ws), closed);
        // A tool put up some other way too.
        ws.tool = Tool::Idle;
        ws.open_history_step(step);
        frames(&mut ws);
        click_row_link(&mut ws, MirrorField::Items);
        ws.tool = Tool::Project;
        frames(&mut ws);
        assert_eq!(as_it_is(&ws), before);
    }

    #[test]
    fn backspace_deletes_nothing_while_a_steps_field_is_edited() {
        let (mut ws, _, _, _) = mirror_step(true);
        click_row_link(&mut ws, MirrorField::Items);
        let before = as_it_is(&ws);
        ws.key(egui::Key::Backspace, egui::Modifiers::NONE);
        assert!(is_editing(&ws));
        assert_eq!(as_it_is(&ws), before);
    }

    /// A step made before the breakpoint meanwhile (an item deleted in Items) stays, and the edit still goes into its
    /// own step.
    #[test]
    fn a_step_made_while_editing_keeps_the_edit_on_its_step() {
        for apply in [true, false] {
            let (mut ws, step, block) = with_a_fillet_on_the_copy();
            let was = step_params(&ws, step);
            click_row_link(&mut ws, MirrorField::Items);
            ws.session
                .execute("primitive", &json!({"kind": "box", "at": [0, 60, 0], "length": 5, "width": 5, "height": 5, "result": "new"}))
                .unwrap();
            frames(&mut ws);
            assert!(is_editing(&ws));
            let new = ws.session.doc.bodies.last().unwrap().id;
            ws.session.selection = vec![Pick::Body { body: new }];
            ws.mirror_selected_bodies();
            mirror_edit_end(&mut ws, apply);
            assert!(!ws.session.at_breakpoint());
            assert_eq!(ws.history.open, Some(step + 1));
            assert_eq!(ws.session.all_steps()[step + 1].kind, "mirror");
            let now = step_params(&ws, step + 1);
            let Pick::Body { body } = block else { panic!() };
            let want = if apply { json!([body.0, new.0]) } else { was["items"].clone() };
            assert_eq!(now["items"], want, "{apply}");
        }
    }

    /// The History rebuilt in the background: the field opens, ends and comes back refused all the same.
    #[test]
    fn a_slow_history_loses_no_mirror_edit() {
        let settle = |ws: &mut Workspace| {
            let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                frames(ws);
                if ws.working.is_none() && !ws.preview_pending() || std::time::Instant::now() > until {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(ws.working.is_none());
        };
        let (mut ws, step, block) = with_a_fillet_on_the_copy();
        let before = as_it_is(&ws);
        ws.heavy_wait = std::time::Duration::ZERO;
        mirror_edit(&mut ws, step, MirrorField::Items);
        settle(&mut ws);
        assert_eq!(mirroring(&mut ws).picks.len(), 2);
        mirror_drop(&mut ws, Some(block));
        settle(&mut ws);
        mirror_edit_end(&mut ws, true);
        settle(&mut ws);
        assert_eq!(mirroring(&mut ws).picks.len(), 1, "the fillet can't do without the copy: back with the picks");
        mirror_edit_end(&mut ws, false);
        settle(&mut ws);
        assert_eq!(as_it_is(&ws), before);
        // The wall out instead works, and the other field opens after it.
        mirror_edit(&mut ws, step, MirrorField::Items);
        settle(&mut ws);
        let wall = mirroring(&mut ws).selection()[1];
        mirror_drop(&mut ws, Some(wall));
        let open = ws.history.open.unwrap();
        mirror_edit(&mut ws, open, MirrorField::Plane);
        settle(&mut ws);
        assert_eq!(mirroring(&mut ws).field, Some(MirrorField::Plane));
        mirror_edit_end(&mut ws, false);
        settle(&mut ws);
        assert_eq!(step_params(&ws, step)["faces"], json!([]));
        assert_eq!((ws.session.undo_depth(), ws.history.open), (before.2 + 1, Some(step)));
    }

    /// [`edited_with_later_steps`] with the block out of the field and a box made meanwhile, so that leaving the field
    /// rebuilds the History, which goes on in the background.
    fn slow_to_leave() -> (Workspace, Vec<String>) {
        let (mut ws, _, block, before) = edited_with_later_steps(None);
        without_the_block(&mut ws, block);
        ws.run("primitive", json!({"kind": "box", "at": [0, 90, 0], "length": 5, "width": 5, "height": 5, "result": "new"})).unwrap();
        frames(&mut ws);
        ws.toasts.clear();
        ws.heavy_wait = std::time::Duration::ZERO;
        (ws, before)
    }

    fn said(ws: &Workspace, part: &str) -> usize {
        ws.toasts.iter().filter(|t| t.text.contains(part)).count()
    }

    #[test]
    fn a_canceled_way_out_with_the_card_open_opens_the_field_again() {
        let (mut ws, _) = slow_to_leave();
        ws.escape();
        assert!(ws.working.is_some());
        ws.cancel_working();
        frames(&mut ws);
        assert_eq!(mirroring(&mut ws).picks.len(), 1, "the field again, as it was");
        assert_eq!(ws.history.open, Some(place(&ws, "Mirror 01")));
        assert_eq!(said(&ws, "was left before"), 0);
        ws.escape();
        finish_working(&mut ws);
        assert!(!is_editing(&ws) && !ws.session.at_breakpoint());
    }

    /// With nothing to open again, one Cancel is the end of it: the breakpoint stays, which is said, and moves as any.
    #[test]
    fn a_canceled_way_out_without_the_field_leaves_the_breakpoint_and_says_so() {
        let ways: [(&str, &str, fn(&mut Workspace)); 4] = [
            ("card closed", "Mirror 01", |ws| ws.history.open = None),
            ("step deleted", "Fillet 01", |ws| {
                // The deletion itself is done at once.
                ws.heavy_wait = crate::workspace::working::WAIT_INLINE;
                let step = place(ws, "Mirror 01");
                crate::workspace::history::delete_step(ws, step);
                ws.heavy_wait = std::time::Duration::ZERO;
            }),
            ("other step", "Mirror 01", |ws| ws.open_history_step(0)),
            ("other tool", "Mirror 01", |ws| ws.tool = Tool::Project),
        ];
        for (way, next, leave) in ways {
            let (mut ws, before) = slow_to_leave();
            let whole = if way == "step deleted" { before.len() } else { before.len() + 1 };
            leave(&mut ws);
            mirror_tend(&mut ws);
            assert!(ws.working.is_some(), "{way}");
            ws.cancel_working();
            for _ in 0..3 {
                frames(&mut ws);
                assert!(ws.working.is_none(), "{way}: not started again");
            }
            let left = format!("The breakpoint was left before {next}; drag it down to see the later steps");
            assert_eq!(
                ws.toasts.iter().filter(|t| t.text == left).count(),
                1,
                "{way}: {:?}",
                ws.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
            );
            let open = match way {
                "other step" => Some(0),
                "other tool" => Some(place(&ws, "Mirror 01")),
                _ => None,
            };
            assert_eq!(ws.history.open, open, "{way}");
            assert_eq!(matches!(ws.tool, Tool::Project), way == "other tool", "{way}");
            // Work goes on, and the breakpoint moved down gives everything.
            ws.toasts.clear();
            ws.run("set_breakpoint", json!({}));
            finish_working(&mut ws);
            assert!(!ws.session.at_breakpoint(), "{way}");
            assert_eq!(names(&ws).len(), whole, "{way}");
            assert_eq!(said(&ws, "was left before"), 0, "{way}");
        }
    }

    /// A rebuild that fails by itself: its reason once, the breakpoint left once, and no second try.
    #[test]
    fn a_failed_way_out_is_not_tried_again() {
        for wait in [std::time::Duration::ZERO, crate::workspace::working::WAIT_INLINE] {
            for closed in [true, false] {
                let (mut ws, _) = slow_to_leave();
                ws.heavy_wait = wait;
                // A step that can't be replayed.
                ws.session.doc.future.last_mut().unwrap().entries.clear();
                if closed {
                    ws.history.open = None;
                    mirror_tend(&mut ws);
                } else {
                    ws.escape();
                }
                finish_working(&mut ws);
                assert_eq!(said(&ws, "older version"), 1, "{wait:?} {closed}");
                ws.toasts.retain(|t| !t.text.contains("older version"));
                for _ in 0..3 {
                    frames(&mut ws);
                    assert!(ws.working.is_none());
                }
                assert_eq!(said(&ws, "older version"), 0, "{wait:?} {closed}: no second try");
                assert_eq!(said(&ws, "was left before Mirror 01"), usize::from(closed), "{wait:?} {closed}");
                assert_eq!(is_editing(&ws), !closed, "{wait:?} {closed}");
            }
        }
    }

    /// The edited step moved away from the breakpoint, its card still open: its field can't open there again, so one
    /// Cancel or failure ends it.
    #[test]
    fn a_way_out_for_a_step_moved_later_is_tried_once() {
        for fails in [false, true] {
            for wait in [std::time::Duration::ZERO, crate::workspace::working::WAIT_INLINE] {
                if !fails && !wait.is_zero() {
                    continue; // Nothing to cancel.
                }
                let (mut ws, _) = slow_to_leave();
                let (from, end) = (place(&ws, "Mirror 01"), names(&ws).len());
                ws.run("move_step", json!({"step": from, "before": end})).unwrap();
                if fails {
                    ws.session.doc.future.last_mut().unwrap().entries.clear();
                }
                ws.heavy_wait = wait;
                mirror_tend(&mut ws);
                if fails {
                    finish_working(&mut ws);
                    assert_eq!(said(&ws, "older version"), 1, "{wait:?}");
                    ws.toasts.clear();
                } else {
                    ws.cancel_working();
                }
                for _ in 0..3 {
                    frames(&mut ws);
                    assert!(ws.working.is_none() && !is_editing(&ws), "{fails} {wait:?}");
                }
                assert_eq!(said(&ws, "older version"), 0, "{wait:?}: no second try");
                assert_eq!(said(&ws, "was left before Fillet 01"), 1, "{fails} {wait:?}");
                assert_eq!(ws.history.open, Some(place(&ws, "Mirror 01")), "{fails} {wait:?}");
                assert!(ws.session.selection.is_empty(), "{fails} {wait:?}");
            }
        }
    }

    /// Edit... on the other field, nothing changed, when the History can't be rebuilt: the first field is open again, and
    /// what is done there goes into the mirror or nowhere.
    #[test]
    fn a_failed_switch_of_fields_stays_on_the_step() {
        let (mut ws, _, block, _) = edited_with_later_steps(None);
        ws.run("primitive", json!({"kind": "box", "at": [0, 90, 0], "length": 5, "width": 5, "height": 5, "result": "new"})).unwrap();
        ws.session.doc.future.last_mut().unwrap().entries.clear();
        frames(&mut ws);
        let entries = |ws: &Workspace| ws.session.all_steps().into_iter().map(|h| (h.label, h.entries)).collect::<Vec<_>>();
        let before = entries(&ws);
        for changed in [false, true] {
            if changed {
                without_the_block(&mut ws, block);
            }
            ws.toasts.clear();
            click_row_link(&mut ws, MirrorField::Plane);
            assert_eq!(said(&ws, "older version"), 1, "{changed}");
            for _ in 0..3 {
                frames(&mut ws);
            }
            assert_eq!(mirroring(&mut ws).field, Some(MirrorField::Items), "{changed}");
            assert_eq!(ws.history.open, Some(place(&ws, "Mirror 01")), "{changed}");
            assert_eq!(ws.card.mirror_at.as_ref().map(|at| at.step), Some(place(&ws, "Mirror 01")), "{changed}");
            mirror_edit_end(&mut ws, true);
            frames(&mut ws);
            assert_eq!(entries(&ws), before, "{changed}: no step was edited");
        }
        // The step that can't be replayed gone, the change goes into the mirror and nothing else.
        let last = names(&ws).len() - 1;
        crate::workspace::history::delete_step(&mut ws, last);
        frames(&mut ws);
        click_row_link(&mut ws, MirrorField::Items);
        let (now, mirror) = (entries(&ws), place(&ws, "Mirror 01"));
        assert_eq!(step_params(&ws, mirror)["items"], json!([]));
        // (The fillet's edges are found again on every rebuild, so their numbers may differ.)
        let others = |list: Vec<(String, Vec<shapecraft_doc::LogEntry>)>| -> Vec<_> {
            let list = list.into_iter().filter(|(n, _)| !["Mirror 01", "Breakpoint", "Fillet 01"].contains(&n.as_str()));
            list.map(|(n, e)| (n, e.into_iter().map(|e| e.params).collect::<Vec<_>>())).collect()
        };
        assert_eq!(others(now), others(before[..before.len() - 1].to_vec()));
    }

    /// Another refusal takes the place of the one in the red bar at once; only the passing message waits.
    #[test]
    fn the_red_bar_always_says_the_current_reason() {
        let mut ws = mirror_scene();
        mirroring(&mut ws).plane = across(MirrorPlane::World(0));
        frames(&mut ws);
        let first = ws.mirror_refusal().map(str::to_string);
        assert!(first.is_some());
        ws.toasts.clear();
        mirroring(&mut ws).keep = false;
        let ctx = egui::Context::default();
        drawn(&ctx, &mut ws, 0.0, vec![]);
        let now = ws.preview.as_ref().and_then(|p| p.error.clone());
        assert_ne!(now, first);
        assert_eq!(ws.mirror_refusal(), now.as_deref());
        assert!(ws.toasts.is_empty(), "not said yet");
        drawn(&ctx, &mut ws, 0.31, vec![]);
        assert_eq!(ws.toasts.iter().map(|t| Some(&t.text)).collect::<Vec<_>>(), [now.as_ref()]);
    }

    /// A box with the Pattern - Linear tool started on it, the body picked.
    fn linear_scene() -> Workspace {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Linear card");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [10, 10]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 5})).unwrap();
        s.active_sketch = None;
        s.selection = vec![shapecraft_doc::Pick::Body { body: s.doc.bodies[0].id }];
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.start_tool(crate::workspace::toolbar::ToolKind::Pattern);
        assert!(matches!(ws.tool, Tool::Pattern(_)), "{:?}", ws.tool);
        ws.options_menu = Some(egui::pos2(0.0, 0.0));
        ws
    }

    #[test]
    fn the_linear_pattern_card_lists_every_setting() {
        let mut ws = linear_scene();
        assert_eq!(options_card(&ws).map(|(title, _)| title), Some("Pattern - Linear"));
        assert_eq!(
            card_labels(&ws),
            [
                "Bodies",
                "Faces",
                "Result",
                "Direction #1",
                "Distance Type",
                "Distance",
                "Quantity",
                "Direction #2",
                "Distance Type",
                "Distance",
                "Quantity",
                "Direction #3",
                "Distance Type",
                "Distance",
                "Quantity"
            ]
        );
        // A fresh tool repeats nothing yet, in any direction.
        let (_, rows) = options_card(&ws).unwrap();
        let shown: Vec<(&str, String)> = rows
            .iter()
            .filter_map(|r| match r {
                Row::Choice(_, k, v, _) => Some((*k, (*v).to_string())),
                Row::Number(_, k, _, v, _) => Some((*k, v.to_string())),
                _ => None,
            })
            .collect();
        let fresh = |k: usize| DIR_KEYS[k].into_iter().zip(["Spacing", "0", "1"].map(String::from));
        assert_eq!(shown, (0..3).flat_map(fresh).collect::<Vec<_>>());
        let Tool::Pattern(t) = &mut ws.tool else { panic!() };
        t.result = "subtract";
        assert_eq!(
            card_labels(&ws),
            [
                "Bodies",
                "Faces",
                "Result",
                "Subtract From",
                "Direction #1",
                "Distance Type",
                "Distance",
                "Quantity",
                "Direction #2",
                "Distance Type",
                "Distance",
                "Quantity",
                "Direction #3",
                "Distance Type",
                "Distance",
                "Quantity"
            ]
        );
    }

    /// A box with the Pattern - Linear tool started on two of its faces.
    fn linear_faces_scene() -> Workspace {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Linear faces");
        s.execute("primitive", &json!({"kind": "box", "length": 10, "width": 10, "height": 5})).unwrap();
        let body = s.doc.bodies[0].id;
        s.selection = vec![shapecraft_doc::Pick::Face { body, face: 0 }, shapecraft_doc::Pick::Face { body, face: 1 }];
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.start_tool(crate::workspace::toolbar::ToolKind::Pattern);
        assert!(matches!(&ws.tool, Tool::Pattern(t) if t.faces.is_some()), "{:?}", ws.tool);
        ws.options_menu = Some(egui::pos2(0.0, 0.0));
        ws
    }

    #[test]
    fn a_linear_card_of_faces_has_no_result() {
        let mut ws = linear_faces_scene();
        assert_eq!(
            card_labels(&ws),
            [
                "Bodies",
                "Faces",
                "Direction #1",
                "Distance Type",
                "Distance",
                "Quantity",
                "Direction #2",
                "Distance Type",
                "Distance",
                "Quantity",
                "Direction #3",
                "Distance Type",
                "Distance",
                "Quantity"
            ]
        );
        let Tool::Pattern(t) = &mut ws.tool else { panic!() };
        (t.dirs[0].distance, t.dirs[0].count) = (20.0, 3);
        assert!(!ws.badges().iter().any(|(b, _)| *b == super::super::badges::Badge::Result));
    }

    #[test]
    fn the_cross_on_a_linear_face_chip_drops_that_face() {
        let mut ws = linear_faces_scene();
        let Tool::Pattern(t) = &mut ws.tool else { panic!() };
        (t.active, t.dirs[1].distance, t.dirs[1].count) = (1, 20.0, 4);
        linear_drop(&mut ws, 1, 0);
        let t = linear_tool(&ws);
        assert_eq!(t.faces.as_ref().map(|f| f.1.clone()), Some(vec![1]));
        assert_eq!((t.active, t.dirs[1].distance, t.dirs[1].count), (1, 20.0, 4));
        linear_drop(&mut ws, 1, 0);
        assert_eq!(linear_tool(&ws).faces.as_ref().map(|f| f.1.len()), Some(1));
    }

    #[test]
    fn card_choices_drive_the_running_linear_pattern() {
        let mut ws = linear_scene();
        use super::super::tools::LinearDir;
        apply(&mut ws, Source::Options, "distance_type.0", json!("total"));
        apply(&mut ws, Source::Options, "distance.0", json!(30.0));
        apply(&mut ws, Source::Options, "count.0", json!(4));
        apply(&mut ws, Source::Options, "distance.1", json!(30.0));
        apply(&mut ws, Source::Options, "count.1", json!(2));
        apply(&mut ws, Source::Options, "distance.2", json!(-8.0));
        let Tool::Pattern(t) = &ws.tool else { panic!() };
        assert_eq!(
            t.dirs,
            [
                LinearDir { distance: 30.0, count: 4, total: true },
                LinearDir { distance: 30.0, count: 2, total: false },
                LinearDir { distance: -8.0, count: 1, total: false }
            ]
        );
        assert_eq!(t.active, 0, "a card edit doesn't take hold of its direction");
        // A direction the card doesn't have changes nothing.
        apply(&mut ws, Source::Options, "count.3", json!(9));
        apply(&mut ws, Source::Options, "count", json!(9));
        assert_eq!(linear_tool(&ws).dirs.map(|d| d.count), [4, 2, 1]);
        for r in ["new", "union", "subtract", "intersect", "subtract"] {
            apply(&mut ws, Source::Options, "result", json!(r));
            let Tool::Pattern(t) = &ws.tool else { panic!() };
            assert_eq!(t.result, r);
        }
    }

    /// The linear card is taller than a small window: it stays inside it, and what is cut off can be scrolled to.
    #[test]
    fn a_linear_card_taller_than_the_window_scrolls() {
        let ws = linear_scene();
        let (_, rows) = options_card(&ws).unwrap();
        let full = 52.0 + rows.iter().map(Row::height).sum::<f32>();
        assert!(full > 700.0, "{full}");
        assert_eq!(card_fit(full, 700.0), (700.0, full - 700.0));
        assert_eq!(card_fit(full, 1200.0), (full, 0.0), "a card that fits doesn't scroll");
    }

    #[test]
    fn a_card_quantity_past_the_grid_cap_toasts() {
        let mut ws = linear_scene();
        apply(&mut ws, Source::Options, "count.0", json!(200));
        apply(&mut ws, Source::Options, "count.1", json!(3));
        assert!(ws.toasts.iter().any(|t| t.text.contains("at most 500")), "{:?}", ws.toasts.iter().map(|t| &t.text).collect::<Vec<_>>());
        assert_eq!(linear_tool(&ws).dirs.map(|d| d.count), [200, 1, 1]);
        ws.toasts.clear();
        apply(&mut ws, Source::Options, "count.1", json!(2.5));
        assert!(ws.toasts.iter().any(|t| t.text.contains("whole number")));
        assert_eq!(linear_tool(&ws).dirs.map(|d| d.count), [200, 1, 1]);
    }

    /// Distance Type on the running tool: the distance shown stays, the copies move closer under Total.
    #[test]
    fn the_running_linear_patterns_distance_type_keeps_the_distance_shown() {
        let mut ws = linear_scene();
        let Tool::Pattern(t) = &mut ws.tool else { panic!() };
        (t.dirs[0].distance, t.dirs[0].count) = (20.0, 3);
        apply(&mut ws, Source::Options, "distance_type.0", json!("total"));
        let d = linear_tool(&ws).dirs[0];
        assert_eq!((d.distance, d.count, d.total, d.gap()), (20.0, 3, true, 10.0));
        assert!(!linear_tool(&ws).dirs[1].total, "the other directions keep their type");
        apply(&mut ws, Source::Options, "distance_type.0", json!("spacing"));
        let d = linear_tool(&ws).dirs[0];
        assert_eq!((d.distance, d.total, d.gap()), (20.0, false, 20.0));
    }

    #[test]
    fn a_curve_linear_pattern_has_no_card() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Curve card");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("circle", &json!({"center": [10, 10], "radius": 3})).unwrap();
        let sketch = s.doc.sketches[0].id;
        s.selection = vec![shapecraft_doc::Pick::SketchEntity { sketch, entity: 0 }];
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.start_tool(crate::workspace::toolbar::ToolKind::Pattern);
        assert!(matches!(ws.tool, Tool::Pattern(_)), "{:?}", ws.tool);
        assert!(options_card(&ws).is_none());
    }

    #[test]
    fn card_choices_drive_the_running_pattern() {
        let mut ws = circular_scene(false);
        apply(&mut ws, Source::Options, "spacing", json!("spacing"));
        apply(&mut ws, Source::Options, "orientation", json!("uniform"));
        apply(&mut ws, Source::Options, "count", json!(8));
        apply(&mut ws, Source::Options, "angle", json!(45.0));
        let Tool::CircularPattern(t) = &ws.tool else { panic!() };
        assert!(t.spacing && t.uniform && t.count == 8 && t.angle == 45.0);
        for r in ["new", "union", "subtract", "intersect", "subtract"] {
            apply(&mut ws, Source::Options, "result", json!(r));
            let Tool::CircularPattern(t) = &ws.tool else { panic!() };
            assert_eq!(t.result, r);
        }
    }

    /// Pattern - Circular running on `picks`, round Z, 5 over 270°, Uniform.
    fn running_pattern(s: shapecraft_engine::Session, picks: Vec<shapecraft_doc::Pick>) -> Workspace {
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.session.selection = picks;
        ws.start_tool(crate::workspace::toolbar::ToolKind::CircularPattern);
        let Tool::CircularPattern(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        assert!(t.set_about(&ws.session, super::super::tools::CircularAxis::Free(glam::DVec3::ZERO, glam::DVec3::Z)));
        (t.count, t.angle, t.uniform) = (5, 270.0, true);
        ws
    }

    fn kept_settings(t: &super::super::tools::CircularPatternTool) {
        assert_eq!((t.count, t.angle, t.uniform), (5, 270.0, true));
    }

    #[test]
    fn a_bodies_chip_cross_lets_go_of_that_body() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Two boxes");
        s.execute("primitive", &json!({"kind": "box", "at": [25, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        s.execute("primitive", &json!({"kind": "box", "at": [45, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let (a, b) = (s.doc.bodies[0].id, s.doc.bodies[1].id);
        let mut ws = running_pattern(s, vec![shapecraft_doc::Pick::Body { body: a }, shapecraft_doc::Pick::Body { body: b }]);
        circular_drop(&mut ws, 0, 1);
        let t = circular_tool(&ws);
        assert_eq!(t.items, vec![a]);
        assert!(t.about.is_some());
        kept_settings(&t);
        assert_eq!(ws.session.selection, vec![shapecraft_doc::Pick::Body { body: a }]);
        // The last body stays, as a click on it does.
        circular_drop(&mut ws, 0, 0);
        assert_eq!(circular_tool(&ws).items, vec![a]);
    }

    #[test]
    fn a_faces_chip_cross_lets_go_of_that_face() {
        let (s, body, rib, ..) = ribbed_cylinder();
        let picks = rib.iter().map(|&face| shapecraft_doc::Pick::Face { body, face }).collect();
        let mut ws = running_pattern(s, picks);
        circular_drop(&mut ws, 1, 0);
        let t = circular_tool(&ws);
        assert_eq!(t.faces, Some((body, rib[1..].to_vec())));
        assert!(t.items.is_empty() && t.about.is_some());
        kept_settings(&t);
    }

    #[test]
    fn the_axis_chip_cross_lets_go_of_the_axis() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Box");
        s.execute("primitive", &json!({"kind": "box", "at": [25, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let a = s.doc.bodies[0].id;
        let mut ws = running_pattern(s, vec![shapecraft_doc::Pick::Body { body: a }]);
        circular_drop(&mut ws, 2, 0);
        let t = circular_tool(&ws);
        assert!(t.about.is_none() && t.turn.is_none());
        assert_eq!(t.items, vec![a]);
        kept_settings(&t);
    }

    fn step_volume(ws: &Workspace) -> f64 {
        ws.session.doc.bodies.iter().map(|b| ws.session.kernel.mass_props(&b.shape).unwrap().volume).sum()
    }

    /// A 10 × 10 × 5 box at x 20..30, repeated round Z: `count` in all over `angle`. Returns the step.
    fn box_ring(count: u32, angle: f64) -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Box ring");
        s.execute("primitive", &json!({"kind": "box", "at": [25, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let body = s.doc.bodies[0].id;
        let ring = json!({"items": [body.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "count": count, "angle": angle});
        s.execute("pattern_circular", &ring).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        (Workspace::new(s, crate::settings::Settings::default()), step)
    }

    /// The opened `box_ring` step's tool.
    fn ring_tool(ws: &Workspace) -> super::super::tools::CircularPatternTool {
        let Tool::CircularPattern(t) = &ws.tool else { panic!("no pattern tool") };
        t.clone()
    }

    #[test]
    fn a_moved_center_keeps_the_direction() {
        let (mut ws, step) = box_ring(4, 360.0);
        ws.open_history_step(step);
        step_tool(&mut ws);
        let mut t = ring_tool(&ws);
        assert!(t.set_center(glam::DVec3::new(10.0, 0.0, 0.0)));
        assert_eq!(t.pivot, glam::DVec3::new(10.0, 0.0, 0.0));
        assert_eq!(t.turn.unwrap().0, glam::DVec3::Z);
        assert_eq!(t.about, Some(super::super::tools::CircularAxis::Free(glam::DVec3::new(10.0, 0.0, 0.0), glam::DVec3::Z)));
        assert_eq!((t.count, t.angle), (4, 360.0), "the settings stay");
        // Straight below the box's middle (25, 0, 2.5): the arm is still a unit vector square to Z.
        assert!(t.set_center(glam::DVec3::new(25.0, 0.0, 0.0)));
        let (d, arm) = t.turn.unwrap();
        assert!((arm.length() - 1.0).abs() < 1e-9 && arm.dot(d).abs() < 1e-9);
        assert!(t.request(t.angle).is_some());
    }

    #[test]
    fn a_tool_without_an_axis_has_no_center_to_move() {
        let (mut ws, _) = box_ring(4, 360.0);
        ws.session.selection = vec![shapecraft_doc::Pick::Body { body: ws.session.doc.bodies[0].id }];
        let mut t = super::super::tools::CircularPatternTool::from_selection(&ws.session).unwrap();
        let was = t.pivot;
        assert!(!t.set_center(glam::DVec3::ONE));
        assert_eq!(t.pivot, was);
    }

    /// `box_ring`, its step opened with its tool, picking the center.
    fn picking_ring() -> (Workspace, usize) {
        let (mut ws, step) = box_ring(4, 360.0);
        ws.open_history_step(step);
        step_tool(&mut ws);
        sync_circular_step(&mut ws);
        toggle_center_picking(&mut ws);
        (ws, step)
    }

    fn synced(ws: &mut Workspace) {
        for _ in 0..3 {
            sync_circular_step(ws);
        }
    }

    #[test]
    fn a_picked_center_goes_into_the_step_and_picking_stays_on() {
        let (mut ws, step) = picking_ring();
        assert!(ring_tool(&ws).picking_center);
        let Tool::CircularPattern(t) = &mut ws.tool else { panic!() };
        assert!(t.set_center(glam::DVec3::new(10.0, 0.0, 0.0)));
        synced(&mut ws);
        let p = step_params(&ws, step);
        assert!(same_value(&p["origin"], &json!([10.0, 0.0, 0.0])) && same_value(&p["axis"], &json!([0.0, 0.0, 1.0])), "{p}");
        assert_eq!(p["count"], json!(4));
        let t = ring_tool(&ws);
        assert!(t.picking_center, "the rebuilt tool is still picking");
        assert_eq!(t.pivot, glam::DVec3::new(10.0, 0.0, 0.0));
        toggle_center_picking(&mut ws);
        assert!(!ring_tool(&ws).picking_center);
    }

    #[test]
    fn a_center_picked_on_a_pattern_about_an_edge_keeps_the_edges_direction() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "About an edge");
        s.execute("primitive", &json!({"kind": "box", "at": [25, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let body = s.doc.bodies[0].id;
        let shape = s.doc.bodies[0].shape.clone();
        // An upright edge of the box.
        let edge = (0..s.kernel.edge_count(&shape).unwrap())
            .find(|e| s.kernel.axis_of(&shape, shapecraft_kernel::SubShape::Edge(*e)).ok().flatten().is_some_and(|a| a.dir.z.abs() > 0.99))
            .unwrap();
        s.execute("pattern_circular", &json!({"items": [body.0], "about": {"body": body.0, "edge": edge}, "count": 4})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        sync_circular_step(&mut ws);
        let dir = ring_tool(&ws).turn.unwrap().0;
        toggle_center_picking(&mut ws);
        let Tool::CircularPattern(t) = &mut ws.tool else { panic!() };
        assert!(t.set_center(glam::DVec3::ZERO));
        synced(&mut ws);
        let p = step_params(&ws, step);
        assert!(p.get("about").is_none_or(Value::is_null), "{p}");
        assert!(same_value(&p["origin"], &json!([0.0, 0.0, 0.0])) && same_value(&p["axis"], &json!(dir.to_array())), "{p}");
    }

    #[test]
    fn picking_a_center_without_a_click_leaves_the_step_alone() {
        let (mut ws, step) = box_ring(4, 360.0);
        ws.open_history_step(step);
        step_tool(&mut ws);
        sync_circular_step(&mut ws);
        let (before, depth) = (step_params(&ws, step), ws.session.undo_depth());
        toggle_center_picking(&mut ws);
        synced(&mut ws);
        toggle_center_picking(&mut ws);
        synced(&mut ws);
        assert_eq!(step_params(&ws, step), before);
        assert_eq!(ws.session.undo_depth(), depth);
    }

    #[test]
    fn escape_while_picking_a_center_only_ends_the_picking() {
        let (mut ws, step) = picking_ring();
        let Tool::CircularPattern(t) = &mut ws.tool else { panic!() };
        assert!(t.set_center(glam::DVec3::new(10.0, 0.0, 0.0)));
        synced(&mut ws);
        ws.escape();
        let t = ring_tool(&ws);
        assert!(!t.picking_center && t.step.is_some() && ws.history.open == Some(step));
        assert!(same_value(&step_params(&ws, step)["origin"], &json!([10.0, 0.0, 0.0])));
    }

    /// A Ø40 × 30 cylinder with a 3 × 2 × 20 rib on its +X side: (session, body, rib faces, cylinder volume, rib volume).
    fn ribbed_cylinder() -> (shapecraft_engine::Session, ItemId, Vec<u32>, f64, f64) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Ribbed");
        s.execute("primitive", &json!({"kind": "cylinder", "diameter": 40, "height": 30})).unwrap();
        let cyl = s.kernel.mass_props(&s.doc.bodies[0].shape).unwrap().volume;
        s.execute("primitive", &json!({"kind": "box", "at": [20.5, 0, 5], "length": 3, "width": 2, "height": 20})).unwrap();
        let (a, b) = (s.doc.bodies[0].id.0, s.doc.bodies[1].id.0);
        s.execute("union", &json!({"target": a, "tools": [b]})).unwrap();
        let v = s.execute("inspect", &json!({})).unwrap().value;
        let rib: Vec<u32> = v["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["center"][0].as_f64().is_some_and(|x| x > 19.0))
            .map(|f| f["face"].as_u64().unwrap() as u32)
            .collect();
        let r = s.kernel.mass_props(&s.doc.bodies[0].shape).unwrap().volume - cyl;
        let body = s.doc.bodies[0].id;
        (s, body, rib, cyl, r)
    }

    /// The rib repeated 6 times round the cylinder's axis, as one faces step: (workspace, step, body, rib faces,
    /// cylinder volume, rib volume).
    fn rib_ring() -> (Workspace, usize, ItemId, Vec<u32>, f64, f64) {
        let (mut s, body, rib, cyl, r) = ribbed_cylinder();
        s.execute("pattern_circular", &json!({"body": body.0, "faces": rib, "origin": [0, 0, 0], "axis": [0, 0, 1], "count": 6})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        (Workspace::new(s, crate::settings::Settings::default()), step, body, rib, cyl, r)
    }

    fn step_params(ws: &Workspace, step: usize) -> Value {
        ws.session.all_steps()[step].entries[0].params.clone()
    }

    fn circular_tool(ws: &Workspace) -> super::super::tools::CircularPatternTool {
        if let Tool::CircularPattern(t) = &ws.tool { Some(t.clone()) } else { None }.unwrap()
    }

    fn circular_slot(label: &str) -> Slot {
        *step_picks::slots("pattern_circular").iter().find(|s| s.label == label).unwrap()
    }

    #[test]
    fn a_circular_pattern_step_reopens_its_tool() {
        let (mut ws, step) = box_ring(6, 360.0);
        ws.open_history_step(step);
        step_tool(&mut ws);
        let t = circular_tool(&ws);
        assert_eq!((t.count, t.items.len(), t.angle), (6, 1, 360.0));
        assert_eq!(t.step.map(|s| s.0), Some(step));
        assert!(t.about.is_some() && t.faces.is_none());

        let (mut ws, step, body, rib, ..) = rib_ring();
        ws.open_history_step(step);
        step_tool(&mut ws);
        let t = circular_tool(&ws);
        assert_eq!(t.faces, Some((body, rib)));
        assert!(t.items.is_empty() && t.about.is_some() && t.step.is_some());
    }

    #[test]
    fn the_history_card_edits_the_pattern_in_place() {
        let (mut ws, step) = box_ring(6, 360.0);
        ws.open_history_step(step);
        apply(&mut ws, Source::Step(step), "count", json!(12.0));
        assert_eq!(step_params(&ws, step)["count"], json!(12));
        assert_eq!(ws.session.all_steps().iter().filter(|h| h.kind == "pattern_circular").count(), 1);
        assert_eq!(ws.session.doc.bodies.len(), 12);

        let (mut ws, step, _, _, cyl, r) = rib_ring();
        ws.open_history_step(step);
        apply(&mut ws, Source::Step(step), "count", json!(12.0));
        assert_eq!(step_params(&ws, step)["count"], json!(12));
        assert_eq!(ws.session.doc.bodies.len(), 1);
        assert!((step_volume(&ws) - (cyl + 12.0 * r)).abs() < 1e-6 * cyl, "{} vs {}", step_volume(&ws), cyl + 12.0 * r);
    }

    #[test]
    fn spacing_round_trips_through_the_history_card() {
        let (mut ws, step) = box_ring(4, 360.0);
        ws.open_history_step(step);
        apply(&mut ws, Source::Step(step), "spacing", json!("spacing"));
        assert_eq!(step_params(&ws, step)["angle"], json!(360.0), "the total stays");
        assert_eq!(card_value(&ws, step, "angle"), Some(90.0));
        apply(&mut ws, Source::Step(step), "angle", json!(60.0));
        assert_eq!(step_params(&ws, step)["angle"], json!(180.0), "60 × 3");
        assert_eq!(card_value(&ws, step, "angle"), Some(60.0));
        apply(&mut ws, Source::Step(step), "spacing", json!("total"));
        assert_eq!(card_value(&ws, step, "angle"), Some(180.0));
    }

    #[test]
    fn repicking_faces_clears_bodies_on_the_step() {
        let (mut s, body, rib, cyl, r) = ribbed_cylinder();
        s.execute("primitive", &json!({"kind": "box", "at": [100, 0, 0], "length": 4, "width": 4, "height": 4})).unwrap();
        let other = s.doc.bodies[1].id;
        s.execute("pattern_circular", &json!({"items": [other.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "count": 6})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_picks::begin(&mut ws, step, circular_slot("Faces"), serde_json::Map::new());
        for &face in &rib {
            step_picks::click(&mut ws, Some(shapecraft_doc::Pick::Face { body, face }));
        }
        step_picks::end(&mut ws, true);
        let p = step_params(&ws, step);
        assert!(ws.session.all_steps()[step].error.is_none(), "{:?}", ws.session.all_steps()[step].error);
        assert_eq!(p["faces"], json!(rib), "{p}");
        assert!(p.get("items").is_none(), "{p}");
        let ribbed = ws.session.kernel.mass_props(&ws.session.doc.body(body).unwrap().shape).unwrap().volume;
        assert!((ribbed - (cyl + 6.0 * r)).abs() < 1e-6 * cyl);
    }

    #[test]
    fn a_faces_step_card_has_no_result_row() {
        let (ws, step, _, rib, ..) = rib_ring();
        let (title, rows, _) = step_rows(&ws, step).unwrap();
        assert!(title.contains("Pattern - Circular"), "{title}");
        let labels: Vec<(&str, Option<usize>)> = rows
            .iter()
            .map(|r| match r {
                Row::Picks(l, _, n) => (*l, Some(*n)),
                Row::Chips(l, _)
                | Row::Switch(l, ..)
                | Row::Segments(l, ..)
                | Row::Choice(l, ..)
                | Row::Number(l, ..)
                | Row::List(l, ..)
                | Row::Section(l) => (*l, None),
            })
            .collect();
        assert_eq!(
            labels,
            [
                ("Bodies", Some(0)),
                ("Faces", Some(rib.len())),
                ("Center", Some(1)),
                ("Angle Type", None),
                ("Angle", None),
                ("Orientation", None),
                ("Quantity", None)
            ]
        );
        let (ws, step) = box_ring(6, 360.0);
        let (_, rows, _) = step_rows(&ws, step).unwrap();
        assert!(matches!(rows.first(), Some(Row::Picks("Bodies", _, 1))));
        assert!(matches!(rows.last(), Some(Row::Segments("Result", ..))));
    }

    /// Return on an opened step's tool changes that step; no second pattern is made.
    #[test]
    fn return_on_an_opened_pattern_edits_its_step() {
        let (mut ws, step) = box_ring(6, 360.0);
        ws.open_history_step(step);
        step_tool(&mut ws);
        ws.tool = Tool::CircularPattern(super::super::tools::CircularPatternTool { count: 8, ..circular_tool(&ws) });
        ws.commit_tool();
        assert_eq!(step_params(&ws, step)["count"], json!(8));
        assert_eq!(ws.session.all_steps().iter().filter(|h| h.kind == "pattern_circular").count(), 1);
        assert_eq!(ws.session.doc.bodies.len(), 8);
        assert_eq!(ws.tool.opened_step().map(|s| s.0), Some(step), "its tool stays");
        apply(&mut ws, Source::Step(step), "count", json!(10.0));
        ws.commit_tool();
        assert_eq!(step_params(&ws, step)["count"], json!(10), "Return keeps the card's count");
    }

    /// Changes made on an opened step's canvas tool reach the step at once, with nothing typed; Done keeps them.
    #[test]
    fn canvas_changes_on_an_opened_pattern_reach_its_step() {
        let (mut ws, step) = box_ring(6, 360.0);
        ws.open_history_step(step);
        step_tool(&mut ws);
        let depth = ws.session.undo_depth();
        ws.badge_pick(super::super::badges::Badge::Orientation, 0);
        sync_circular_step(&mut ws);
        assert_eq!(step_params(&ws, step)["orientation"], json!("uniform"), "the badge reaches the step");
        ws.tool = Tool::CircularPattern(super::super::tools::CircularPatternTool { count: 8, ..circular_tool(&ws) });
        ws.press_done();
        assert_eq!(step_params(&ws, step)["count"], json!(8), "Done keeps the count");
        assert_eq!(step_params(&ws, step)["orientation"], json!("uniform"));
        assert!(matches!(ws.tool, Tool::Idle) && ws.history.open.is_none());
        assert_eq!(ws.session.doc.bodies.len(), 8);
        assert_eq!(ws.session.all_steps().iter().filter(|h| h.kind == "pattern_circular").count(), 1);

        // Cancel goes back to how the step was when it opened.
        ws.open_history_step(step);
        step_tool(&mut ws);
        ws.tool = Tool::CircularPattern(super::super::tools::CircularPatternTool { count: 4, ..circular_tool(&ws) });
        sync_circular_step(&mut ws);
        assert_eq!(ws.session.doc.bodies.len(), 4);
        ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel);
        assert_eq!(step_params(&ws, step)["count"], json!(8));
        assert!(ws.session.undo_depth() >= depth);
    }

    /// Pulling an opened circular pattern step shows the rebuilt model before release; nothing is committed while held.
    #[test]
    fn a_held_circular_pattern_step_shows_the_pull_before_release() {
        let (mut ws, step) = box_ring(6, 360.0);
        ws.open_history_step(step);
        step_tool(&mut ws);
        let Tool::CircularPattern(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        t.count = 8;
        t.dragging = Some((0.0, 0.0));
        settle(&mut ws);
        assert_eq!(ws.shown_doc().bodies.len(), 8, "the pull shows");
        assert_eq!(ws.session.doc.bodies.len(), 6, "nothing committed while held");
    }

    /// An undo while the step is open moves its tool back rather than being written over.
    #[test]
    fn an_undo_on_an_opened_pattern_moves_its_tool() {
        let (mut ws, step) = box_ring(6, 360.0);
        ws.open_history_step(step);
        step_tool(&mut ws);
        ws.tool = Tool::CircularPattern(super::super::tools::CircularPatternTool { count: 8, ..circular_tool(&ws) });
        sync_circular_step(&mut ws);
        let _ = ws.run("undo", json!({}));
        sync_circular_step(&mut ws);
        assert_eq!((circular_tool(&ws).count, step_params(&ws, step)["count"].clone()), (6, json!(6)));
        sync_circular_step(&mut ws);
        assert_eq!(step_params(&ws, step)["count"], json!(6), "it stays undone");
    }

    /// Opening a step whose count is a variable changes nothing: no edit, no undo step, the expression kept.
    #[test]
    fn opening_a_pattern_with_an_expression_count_leaves_it_be() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Expression count");
        s.execute("set_variable", &json!({"name": "n", "value": "6"})).unwrap();
        s.execute("primitive", &json!({"kind": "box", "at": [25, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let body = s.doc.bodies[0].id;
        s.execute("pattern_circular", &json!({"items": [body.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "count": "n"})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        let (before, depth) = (step_params(&ws, step), ws.session.undo_depth());
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert_eq!(circular_tool(&ws).count, 6);
        for _ in 0..3 {
            sync_circular_step(&mut ws);
        }
        ws.press_done();
        assert_eq!(step_params(&ws, step), before);
        assert_eq!(ws.session.undo_depth(), depth);
    }

    /// A Spacing ring: 4 copies of a box round Z over `angle` (the whole spread), its step opened. Returns the step.
    fn spacing_ring(angle: f64) -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Spacing count");
        s.execute("primitive", &json!({"kind": "box", "at": [25, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let body = s.doc.bodies[0].id;
        let ring = json!({"items": [body.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "count": 4, "angle": angle, "spacing": true});
        s.execute("pattern_circular", &ring).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        sync_circular_step(&mut ws);
        (ws, step)
    }

    /// Spacing on, 4 over 240° (80° apart): Quantity 3 from the card keeps 80° apart, so the spread is 160°. A full
    /// circle of 4 (90° apart) made 3 keeps 90° too: 180°.
    #[test]
    fn a_card_quantity_on_a_spacing_pattern_keeps_the_spacing() {
        for (angle, total) in [(240.0, 160.0), (360.0, 180.0)] {
            let (mut ws, step) = spacing_ring(angle);
            let depth = ws.session.undo_depth();
            apply(&mut ws, Source::Step(step), "count", json!(3.0));
            for _ in 0..3 {
                sync_circular_step(&mut ws);
            }
            let p = step_params(&ws, step);
            assert_eq!((p["count"].clone(), p["angle"].as_f64()), (json!(3), Some(total)), "{p}");
            assert_eq!(ws.session.undo_depth(), depth + 1, "one edit");
        }
    }

    /// Quantity from the card and from the canvas tool make the same step.
    #[test]
    fn a_spacing_quantity_from_the_card_and_the_canvas_agree() {
        for angle in [240.0, 360.0] {
            let (mut card, step) = spacing_ring(angle);
            apply(&mut card, Source::Step(step), "count", json!(3.0));
            sync_circular_step(&mut card);
            let (mut canvas, _) = spacing_ring(angle);
            canvas.tool = Tool::CircularPattern(super::super::tools::CircularPatternTool { count: 3, ..circular_tool(&canvas) });
            sync_circular_step(&mut canvas);
            let (a, b) = (step_params(&card, step), step_params(&canvas, step));
            for key in CIRCULAR_KEYS {
                assert!(same_circular(key, a.get(*key), b.get(*key)), "{key}: card {a}, canvas {b}");
            }
        }
    }

    /// Three 20 × 20 × 10 posts at +X, +Y and −X and a block standing 2 mm into the first, patterned four times
    /// about Z with `result`: one copy lands in the second post, one in the third. (workspace, step, [a, b, c, block])
    fn posts(result: &str) -> (Workspace, usize, [ItemId; 4]) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Posts");
        let mut ids = Vec::new();
        for (lo, hi) in [([10, -10], [30, 10]), ([-10, 10], [10, 30]), ([-30, -10], [-10, 10]), ([28, -2], [32, 2])] {
            s.execute("sketch", &json!({"plane": "xy"})).unwrap();
            s.execute("rectangle", &json!({"corner": lo, "opposite": hi})).unwrap();
            s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10, "result": "new"})).unwrap();
            ids.push(s.doc.bodies.last().unwrap().id);
        }
        // The last extrude left its cap picked; the pattern is of the block alone.
        s.selection.clear();
        let ring = json!({"items": [ids[3].0], "origin": [0, 0, 0], "axis": [0, 0, 1], "count": 4, "result": result});
        s.execute("pattern_circular", &ring).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        (ws, step, [ids[0], ids[1], ids[2], ids[3]])
    }

    /// With Union, Intersect or Subtract the card names the bodies the copies went into, under a Result row that
    /// says which it is.
    #[test]
    fn a_combining_circular_pattern_card_names_the_bodies_it_works_on() {
        for (result, label, name) in
            [("union", "Union With", "Union"), ("intersect", "Intersect With", "Intersect"), ("subtract", "Subtract From", "Subtract")]
        {
            let (ws, step, [_, b, c, _]) = posts(result);
            let (_, rows, _) = step_rows(&ws, step).unwrap();
            let Some(Row::Segments("Result", sub, icons_, lit, "result", values)) = rows.get(rows.len() - 2) else {
                panic!("{result}: no Result row before the last")
            };
            assert_eq!(*sub, name);
            assert_eq!(*values, ["new", "union", "intersect", "subtract"]);
            assert_eq!(*icons_, [Icon::Body, Icon::Union, Icon::Intersect, Icon::Subtract]);
            assert_eq!(values[*lit], result);
            assert!(matches!(rows.last(), Some(Row::Picks(l, "body", 2)) if *l == label), "{result}");
            assert_eq!(cut_list(&ws, step), Some(vec![b, c]));
        }
        let (ws, step) = box_ring(6, 360.0);
        let (_, rows, _) = step_rows(&ws, step).unwrap();
        assert!(matches!(rows.last(), Some(Row::Segments("Result", "New Body", ..))));
    }

    /// Edit... on the row picks the bodies again; they stay when the Result changes.
    #[test]
    fn a_circular_pattern_card_picks_its_target_bodies() {
        let (mut ws, step, [_, b, c, _]) = posts("subtract");
        cut_begin(&mut ws, step, true);
        cut_done(&mut ws, step);
        assert!(ws.cut_edit.is_some(), "an empty list is refused");
        ws.cut_edit.as_mut().unwrap().1.push(b);
        cut_done(&mut ws, step);
        assert!(ws.cut_edit.is_none());
        assert_eq!(cut_list(&ws, step), Some(vec![b]));
        let volume = |ws: &Workspace, id: ItemId| ws.session.kernel.mass_props(&ws.session.doc.body(id).unwrap().shape).unwrap().volume;
        assert!((volume(&ws, c) - 4000.0).abs() < 1e-6, "the third post is no longer cut");
        assert!((volume(&ws, b) - 3920.0).abs() < 1e-6);
        assert_eq!(ws.session.all_steps()[step].entries[0].params["from"], json!([b.0]));
        apply(&mut ws, Source::Step(step), "result", json!("union"));
        let (_, rows, _) = step_rows(&ws, step).unwrap();
        assert!(matches!(rows.last(), Some(Row::Picks("Union With", "body", 1))));
        assert_eq!(cut_list(&ws, step), Some(vec![b]));
    }

    /// A 10 × 10 × 5 box at x -5..5 patterned along X with `extra` over `{count 3, spacing 20}`; or, with `post`,
    /// a 4 × 4 block reaching halfway into a 20 × 20 post at x 10..30 with one copy 10 mm on.
    fn lane_row(post: bool, extra: Value) -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Lane row");
        let mut p = if post {
            s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 4, "width": 4, "height": 10})).unwrap();
            s.execute("primitive", &json!({"kind": "box", "at": [20, 0, 0], "length": 20, "width": 20, "height": 10})).unwrap();
            json!({"items": [s.doc.bodies[0].id.0], "direction": [1, 0, 0], "spacing": 10, "count": 2})
        } else {
            s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
            json!({"items": [s.doc.bodies[0].id.0], "direction": [1, 0, 0], "spacing": 20, "count": 3})
        };
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        s.execute("pattern", &p).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        (Workspace::new(s, crate::settings::Settings::default()), step)
    }

    /// A 10 × 10 × 5 box at x -5..5 patterned with `directions` (X, Y, Z) and `extra`: the workspace and the step.
    fn grid_row(directions: Value, extra: Value) -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Grid row");
        s.execute("set_variable", &json!({"name": "n", "value": "3"})).unwrap();
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let mut p = json!({"items": [s.doc.bodies[0].id.0], "directions": directions});
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        s.execute("pattern", &p).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        (Workspace::new(s, crate::settings::Settings::default()), step)
    }

    fn dir(distance: f64, count: u32, total: bool) -> LinearDir {
        LinearDir { distance, count, total }
    }

    #[test]
    fn a_grid_step_reopens_with_its_directions_and_pivot() {
        let dirs =
            json!([{"distance": 20, "count": 3}, {"distance": 30, "count": 2, "distance_type": "total"}, {"distance": 0, "count": 1}]);
        let (mut ws, step) = grid_row(dirs, json!({"pivot": [5, 5, 5]}));
        assert_eq!(ws.session.doc.bodies.len(), 6);
        ws.open_history_step(step);
        step_tool(&mut ws);
        let t = linear_tool(&ws);
        assert_eq!(t.dirs, [dir(20.0, 3, false), dir(30.0, 2, true), LinearDir::OFF]);
        assert_eq!((t.active, t.pivot), (0, glam::DVec3::splat(5.0)));
        // What the opened tool asks for is the grid, where the gizmo stands included.
        let (_, v) = t.request(t.dirs[0].distance);
        assert_eq!(v["directions"].as_array().map(Vec::len), Some(3), "{v}");
        assert_eq!(v["pivot"], json!([5.0, 5.0, 5.0]));
        assert!(v.get("direction").is_none() && v.get("spacing").is_none(), "{v}");
    }

    #[test]
    fn an_old_step_opens_on_its_axis() {
        let (mut ws, step) = lane_row(false, json!({"direction": [0, -1, 0], "spacing": 4, "count": 3, "distance_type": "total"}));
        assert_eq!(card_value(&ws, step, "distance.1"), Some(-8.0));
        ws.open_history_step(step);
        step_tool(&mut ws);
        let t = linear_tool(&ws);
        assert_eq!(t.dirs, [LinearDir::OFF, dir(-8.0, 3, true), LinearDir::OFF]);
        assert_eq!(t.active, 0);
    }

    /// A box repeated along −Y in the single-direction form, its gap `n + 1` and quantity `n` typed, with n = 3, as
    /// Total (a span of 8): the workspace and the step.
    fn old_expression_row() -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Old expressions");
        s.execute("set_variable", &json!({"name": "n", "value": "3"})).unwrap();
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let old =
            json!({"items": [s.doc.bodies[0].id.0], "direction": [0, -1, 0], "spacing": "n + 1", "count": "n", "distance_type": "total"});
        s.execute("pattern", &old).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        (Workspace::new(s, crate::settings::Settings::default()), step)
    }

    #[test]
    fn an_unchanged_opened_old_step_writes_nothing() {
        let (mut ws, step) = old_expression_row();
        let (before, depth) = (step_params(&ws, step), ws.session.undo_depth());
        ws.open_history_step(step);
        step_tool(&mut ws);
        for _ in 0..3 {
            sync_linear_step(&mut ws);
        }
        ws.press_done();
        assert_eq!(step_params(&ws, step), before);
        assert_eq!(ws.session.undo_depth(), depth);
    }

    /// An older step's typed quantity and distance go with it into its direction: the span for Total, its side kept.
    #[test]
    fn an_old_steps_expressions_go_into_its_direction() {
        let (mut ws, step) = old_expression_row();
        assert_eq!(card_value(&ws, step, "distance.1"), Some(-8.0));
        apply(&mut ws, Source::Step(step), "distance.0", json!(25.0));
        let p = step_params(&ws, step);
        assert_eq!(p["directions"][0], json!({"distance": 25.0, "count": 1}), "{p}");
        assert_eq!(p["directions"][1]["count"], json!("n"), "{p}");
        assert_eq!(p["directions"][1]["distance_type"], json!("total"), "{p}");
        for old in ["direction", "spacing", "count", "distance_type"] {
            assert!(p.get(old).is_none(), "{old} stays in {p}");
        }
        assert!(ws.session.all_steps()[step].error.is_none(), "{:?}", ws.session.all_steps()[step].error);
        assert_eq!(card_value(&ws, step, "distance.1"), Some(-8.0), "{p}");
        assert_eq!(ws.session.doc.bodies.len(), 3);
        // Both still follow the variable: 5 of them, 6 apart.
        ws.session.execute("set_variable", &json!({"name": "n", "value": "5"})).unwrap();
        assert_eq!(ws.session.doc.bodies.len(), 5);
        assert_eq!(card_value(&ws, step, "distance.1"), Some(-24.0));
    }

    #[test]
    fn an_expression_count_survives_an_edit_to_another_direction() {
        let dirs = json!([{"distance": 20, "count": "n"}, {"distance": 0, "count": 1}, {"distance": 0, "count": 1}]);
        let (mut ws, step) = grid_row(dirs, json!({}));
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert_eq!(linear_tool(&ws).dirs[0].count, 3);
        apply(&mut ws, Source::Step(step), "distance.1", json!(15.0));
        apply(&mut ws, Source::Step(step), "count.1", json!(2.0));
        sync_linear_step(&mut ws);
        let p = step_params(&ws, step);
        assert_eq!(p["directions"][0]["count"], json!("n"), "{p}");
        assert_eq!(p["directions"][1], json!({"distance": 15.0, "count": 2}), "{p}");
        assert_eq!(ws.session.doc.bodies.len(), 6);
        assert_eq!(linear_tool(&ws).dirs[1], dir(15.0, 2, false), "the opened tool takes the card's edit");
    }

    #[test]
    fn an_opened_grid_keeps_a_negative_direction() {
        let dirs = json!([{"distance": 20, "count": 2}, {"distance": 0, "count": 1}, {"distance": -7, "count": 2}]);
        let (mut ws, step) = grid_row(dirs, json!({}));
        ws.open_history_step(step);
        step_tool(&mut ws);
        let Tool::Pattern(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        t.dirs[0].count = 3;
        sync_linear_step(&mut ws);
        let p = step_params(&ws, step);
        assert_eq!((p["directions"][0]["count"].clone(), p["directions"][2]["distance"].as_f64()), (json!(3), Some(-7.0)), "{p}");
        assert_eq!(linear_tool(&ws).dirs[2], dir(-7.0, 2, false));
    }

    #[test]
    fn editing_a_closed_grid_step_from_history_keeps_total_as_its_span() {
        let dirs =
            json!([{"distance": 30, "count": 4, "distance_type": "total"}, {"distance": 0, "count": 1}, {"distance": 0, "count": 1}]);
        let (mut ws, step) = grid_row(dirs, json!({}));
        apply(&mut ws, Source::Step(step), "distance.0", json!(12.0));
        let p = step_params(&ws, step);
        assert_eq!(p["directions"][0], json!({"distance": 12.0, "count": 4, "distance_type": "total"}), "{p}");
        // More of them sit closer together over the same span.
        apply(&mut ws, Source::Step(step), "count.0", json!(7.0));
        let p = step_params(&ws, step);
        assert_eq!(p["directions"][0], json!({"distance": 12.0, "count": 7, "distance_type": "total"}), "{p}");
        let max_x = ws.session.doc.bodies.iter().filter_map(|b| b.mesh.bounds()).map(|(_, hi)| hi[0]).fold(f32::MIN, f32::max);
        assert!((max_x - 17.0).abs() < 1e-3, "{max_x}");
        // Distance Type keeps the distance shown: as the gap, the row grows.
        apply(&mut ws, Source::Step(step), "distance_type.0", json!("spacing"));
        assert_eq!(step_params(&ws, step)["directions"][0], json!({"distance": 12.0, "count": 7}));
        // A quantity that is no whole number changes nothing.
        apply(&mut ws, Source::Step(step), "count.1", json!(2.5));
        assert_eq!(step_params(&ws, step)["directions"][1], json!({"distance": 0.0, "count": 1}));
    }

    /// A step along a direction off the world axes stays as it is: one direction, turned to it.
    #[test]
    fn an_off_axis_old_step_keeps_its_one_direction() {
        let (mut ws, step) = lane_row(false, json!({"direction": [1, 1, 0]}));
        assert_eq!(card_value(&ws, step, "distance.0"), Some(20.0));
        ws.open_history_step(step);
        step_tool(&mut ws);
        let t = linear_tool(&ws);
        assert_eq!((t.dirs[0], t.active), (dir(20.0, 3, false), 0));
        assert!(t.frame.axes[0].distance(glam::DVec3::new(1.0, 1.0, 0.0).normalize()) < 1e-9, "{:?}", t.frame.axes);
        let Tool::Pattern(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        t.dirs[0].count = 4;
        sync_linear_step(&mut ws);
        apply(&mut ws, Source::Step(step), "distance.0", json!(25.0));
        // The other two have nowhere to go.
        apply(&mut ws, Source::Step(step), "distance.1", json!(9.0));
        let p = step_params(&ws, step);
        assert_eq!((p["count"].clone(), p["spacing"].clone(), p["direction"].clone()), (json!(4), json!(25.0), json!([1, 1, 0])), "{p}");
        assert!(p.get("directions").is_none(), "{p}");
    }

    /// A Quantity from the card leaves a typed gap of a step off the world axes as it was typed.
    #[test]
    fn a_quantity_edit_keeps_the_typed_spacing_of_an_off_axis_step() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Off axis");
        s.execute("set_variable", &json!({"name": "n", "value": "19"})).unwrap();
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        s.execute("pattern", &json!({"items": [s.doc.bodies[0].id.0], "direction": [1, 1, 0], "spacing": "n + 1", "count": 3})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        apply(&mut ws, Source::Step(step), "count.0", json!(4.0));
        let p = step_params(&ws, step);
        assert_eq!((p["count"].clone(), p["spacing"].clone()), (json!(4), json!("n + 1")), "{p}");
        assert_eq!(ws.session.doc.bodies.len(), 4);
    }

    fn linear_tool(ws: &Workspace) -> super::super::tools::PatternTool {
        let Tool::Pattern(t) = &ws.tool else { panic!("no linear pattern tool: {:?}", ws.tool) };
        t.clone()
    }

    fn linear_slot(label: &str) -> Slot {
        *step_picks::slots("pattern").iter().find(|s| s.label == label).unwrap()
    }

    /// A 60 x 20 x 10 slab with a 2 x 10 x 3 rib on top at x -21..-19: the session, its body, the rib's faces and
    /// the slab's volume.
    fn ribbed_slab() -> (shapecraft_engine::Session, ItemId, Vec<u32>, f64) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Ribbed slab");
        s.execute("primitive", &json!({"kind": "box", "length": 60, "width": 20, "height": 10})).unwrap();
        let slab = s.kernel.mass_props(&s.doc.bodies[0].shape).unwrap().volume;
        s.execute("primitive", &json!({"kind": "box", "at": [-20, 0, 10], "length": 2, "width": 10, "height": 3})).unwrap();
        let (a, b) = (s.doc.bodies[0].id.0, s.doc.bodies[1].id.0);
        s.execute("union", &json!({"target": a, "tools": [b]})).unwrap();
        let v = s.execute("inspect", &json!({})).unwrap().value;
        let rib: Vec<u32> = v["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["center"][2].as_f64().is_some_and(|z| z > 10.5))
            .map(|f| f["face"].as_u64().unwrap() as u32)
            .collect();
        assert_eq!(rib.len(), 5);
        let body = s.doc.bodies[0].id;
        (s, body, rib, slab)
    }

    /// The rib repeated twice along X, 10 apart: the workspace and the step.
    fn rib_row() -> (Workspace, usize, ItemId, Vec<u32>) {
        let (mut s, body, rib, _) = ribbed_slab();
        s.execute("pattern", &json!({"body": body.0, "faces": rib, "direction": [1, 0, 0], "spacing": 10, "count": 2})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        (Workspace::new(s, crate::settings::Settings::default()), step, body, rib)
    }

    #[test]
    fn a_linear_step_of_faces_lists_its_faces() {
        let (ws, step, _, rib) = rib_row();
        assert_eq!(
            step_labels(&ws, step),
            [
                "Bodies",
                "Faces",
                "Direction #1",
                "Distance Type",
                "Distance",
                "Quantity",
                "Direction #2",
                "Distance Type",
                "Distance",
                "Quantity",
                "Direction #3",
                "Distance Type",
                "Distance",
                "Quantity"
            ]
        );
        let h = &ws.session.all_steps()[step];
        assert_eq!(step_picks::picks(h, &linear_slot("Faces")).len(), rib.len());
        assert!(step_picks::picks(h, &linear_slot("Bodies")).is_empty());
    }

    #[test]
    fn a_linear_step_of_faces_opens_with_its_faces() {
        let (mut ws, step, body, rib) = rib_row();
        ws.open_history_step(step);
        step_tool(&mut ws);
        let t = linear_tool(&ws);
        assert_eq!(t.faces, Some((body, rib)));
        assert!(t.items.is_empty());
        assert_eq!(t.step.map(|s| s.0), Some(step));
        assert_eq!(t.dirs[0].distance, 10.0);
    }

    #[test]
    fn repicking_faces_on_a_linear_step_clears_its_bodies() {
        let (mut s, body, rib, slab) = ribbed_slab();
        s.execute("primitive", &json!({"kind": "box", "at": [100, 0, 0], "length": 4, "width": 4, "height": 4})).unwrap();
        let other = s.doc.bodies[1].id;
        s.execute("pattern", &json!({"items": [other.0], "direction": [1, 0, 0], "spacing": 10, "count": 2, "result": "union"})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_picks::begin(&mut ws, step, linear_slot("Faces"), serde_json::Map::new());
        for &face in &rib {
            step_picks::click(&mut ws, Some(shapecraft_doc::Pick::Face { body, face }));
        }
        step_picks::end(&mut ws, true);
        let p = step_params(&ws, step);
        assert!(ws.session.all_steps()[step].error.is_none(), "{:?}", ws.session.all_steps()[step].error);
        assert_eq!(p["faces"], json!(rib), "{p}");
        assert!(p.get("items").is_none() && p.get("result").is_none(), "{p}");
        let made = ws.session.kernel.mass_props(&ws.session.doc.body(body).unwrap().shape).unwrap().volume;
        assert!((made - (slab + 2.0 * 60.0)).abs() < 1e-6 * slab, "{made}");
    }

    fn step_labels(ws: &Workspace, step: usize) -> Vec<&'static str> {
        step_rows(ws, step)
            .expect("a card")
            .1
            .iter()
            .map(|r| match r {
                Row::Picks(l, ..)
                | Row::Chips(l, _)
                | Row::Switch(l, ..)
                | Row::Segments(l, ..)
                | Row::Choice(l, ..)
                | Row::Number(l, ..)
                | Row::List(l, ..)
                | Row::Section(l) => *l,
            })
            .collect()
    }

    #[test]
    fn a_linear_pattern_step_reopens_its_tool() {
        let (mut ws, step) = lane_row(false, json!({}));
        assert!(ws.session.all_steps()[step].label.starts_with("Pattern - Linear"), "{}", ws.session.all_steps()[step].label);
        ws.open_history_step(step);
        step_tool(&mut ws);
        let t = linear_tool(&ws);
        assert_eq!((t.dirs[0].count, t.items.len(), t.dirs[0].distance), (3, 1, 20.0));
        assert_eq!(t.step.map(|s| s.0), Some(step));
        assert!(t.frame.axes[t.active].distance(glam::DVec3::X) < 1e-9, "{:?}", t.frame.axes[t.active]);
        assert_eq!(
            step_labels(&ws, step),
            [
                "Bodies",
                "Faces",
                "Result",
                "Direction #1",
                "Distance Type",
                "Distance",
                "Quantity",
                "Direction #2",
                "Distance Type",
                "Distance",
                "Quantity",
                "Direction #3",
                "Distance Type",
                "Distance",
                "Quantity"
            ]
        );
    }

    #[test]
    fn the_history_card_edits_the_linear_pattern_in_place() {
        let (mut ws, step) = lane_row(false, json!({}));
        ws.open_history_step(step);
        apply(&mut ws, Source::Step(step), "count.0", json!(4.0));
        let p = step_params(&ws, step);
        assert_eq!(p["directions"][0], json!({"distance": 20.0, "count": 4}), "{p}");
        for old in ["direction", "spacing", "count", "distance_type"] {
            assert!(p.get(old).is_none(), "{old} stays in {p}");
        }
        assert_eq!(ws.session.doc.bodies.len(), 4);
        apply(&mut ws, Source::Step(step), "distance.0", json!(30.0));
        assert_eq!(step_params(&ws, step)["directions"][0]["distance"], json!(30.0));
        // The step ran along X; the other directions take their own rows.
        apply(&mut ws, Source::Step(step), "distance.2", json!(7.0));
        apply(&mut ws, Source::Step(step), "count.2", json!(2.0));
        let p = step_params(&ws, step);
        assert_eq!(p["directions"], json!([{"distance": 30.0, "count": 4}, {"distance": 0.0, "count": 1}, {"distance": 7.0, "count": 2}]));
        assert_eq!(ws.session.doc.bodies.len(), 8);
        assert_eq!(card_value(&ws, step, "count.1"), Some(1.0));
        apply(&mut ws, Source::Step(step), "result", json!("union"));
        assert_eq!(step_params(&ws, step)["result"], json!("union"));
        assert_eq!(ws.session.all_steps().iter().filter(|h| h.kind == "pattern").count(), 1);
    }

    #[test]
    fn the_history_card_takes_a_quantity_before_its_distance() {
        let (mut ws, step) = lane_row(false, json!({}));
        ws.open_history_step(step);
        apply(&mut ws, Source::Step(step), "count.1", json!(3.0));
        assert!(ws.toasts.is_empty(), "{:?}", ws.toasts.iter().map(|t| t.text.clone()).collect::<Vec<_>>());
        assert_eq!(step_params(&ws, step)["directions"][1], json!({"distance": 0.0, "count": 3}));
        assert_eq!(card_value(&ws, step, "count.1"), Some(3.0));
        assert_eq!(ws.session.doc.bodies.len(), 3);
        apply(&mut ws, Source::Step(step), "distance.1", json!(9.0));
        assert_eq!(ws.session.doc.bodies.len(), 9);
        // Back at no distance it keeps its quantity and repeats nothing.
        apply(&mut ws, Source::Step(step), "distance.1", json!(0.0));
        assert!(ws.toasts.is_empty());
        assert_eq!(step_params(&ws, step)["directions"][1], json!({"distance": 0.0, "count": 3}));
        assert_eq!(ws.session.doc.bodies.len(), 3);
    }

    #[test]
    fn canvas_changes_on_an_opened_linear_pattern_reach_its_step() {
        let (mut ws, step) = lane_row(false, json!({}));
        ws.open_history_step(step);
        step_tool(&mut ws);
        let Tool::Pattern(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        t.dirs[0].count = 5;
        sync_linear_step(&mut ws);
        let p = step_params(&ws, step);
        assert_eq!(p["directions"][0], json!({"distance": 20.0, "count": 5}), "{p}");
        assert!(p.get("count").is_none() && p.get("spacing").is_none() && p.get("direction").is_none(), "{p}");
        assert!(p.get("pivot").is_none(), "the gizmo wasn't moved: {p}");
        assert_eq!(linear_tool(&ws).dirs[0].count, 5, "the tool is built again from the step");
    }

    /// Pulling an opened linear pattern step shows the rebuilt model before release; nothing is committed while held.
    #[test]
    fn a_held_linear_pattern_step_shows_the_pull_before_release() {
        let (mut ws, step) = lane_row(false, json!({}));
        ws.open_history_step(step);
        step_tool(&mut ws);
        let Tool::Pattern(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        t.dirs[0].count = 5;
        t.dragging = Some((pos2(0.0, 0.0), 20.0));
        settle(&mut ws);
        assert_eq!(ws.shown_doc().bodies.len(), 5, "the pull shows");
        assert_eq!(ws.session.doc.bodies.len(), 3, "nothing committed while held");
    }

    /// Total keeps the span from the first copy to the last: more copies sit closer together.
    #[test]
    fn a_card_quantity_on_a_total_direction_keeps_its_span() {
        let (mut ws, step) = lane_row(false, json!({"spacing": 10, "count": 4, "distance_type": "total"}));
        ws.open_history_step(step);
        assert_eq!(card_value(&ws, step, "distance.0"), Some(30.0));
        apply(&mut ws, Source::Step(step), "count.0", json!(7.0));
        assert_eq!(step_params(&ws, step)["directions"][0], json!({"distance": 30.0, "count": 7, "distance_type": "total"}));
        assert_eq!(card_value(&ws, step, "distance.0"), Some(30.0));
        apply(&mut ws, Source::Step(step), "distance_type.0", json!("spacing"));
        assert_eq!(card_value(&ws, step, "distance.0"), Some(30.0), "the distance shown stays, what it spans changes");
        // On the running tool, each direction by itself.
        let mut ws = linear_scene();
        for (key, v) in [("distance_type.1", json!("total")), ("distance.1", json!(30.0)), ("count.1", json!(4)), ("count.1", json!(7))] {
            apply(&mut ws, Source::Options, key, v);
        }
        let d = linear_tool(&ws).dirs;
        assert_eq!((d[1].distance, d[1].count, d[1].gap()), (30.0, 7, 5.0));
        assert_eq!((d[0], d[2]), (super::super::tools::LinearDir::OFF, super::super::tools::LinearDir::OFF));
    }

    #[test]
    fn a_combining_linear_pattern_card_picks_its_target_bodies() {
        let (mut ws, step) = lane_row(true, json!({"result": "subtract"}));
        let post = ws.session.doc.bodies[1].id;
        assert_eq!(cut_list(&ws, step), Some(vec![post]));
        cut_begin(&mut ws, step, true);
        ws.cut_edit.as_mut().unwrap().1.push(post);
        cut_done(&mut ws, step);
        assert_eq!(ws.session.all_steps()[step].entries[0].params["from"], json!([post.0]));
        apply(&mut ws, Source::Step(step), "result", json!("union"));
        let (_, rows, _) = step_rows(&ws, step).unwrap();
        assert!(rows.iter().any(|r| matches!(r, Row::Picks("Union With", "body", 1))));
    }

    /// The copies of an opened step are in the model already: none are drawn over it, and Result stays on show.
    #[test]
    fn an_opened_linear_pattern_draws_no_see_through_copies_and_shows_its_result() {
        let (mut ws, step) = lane_row(true, json!({"result": "subtract"}));
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert!(linear_tool(&ws).step.is_some());
        assert!(ws.pattern_tinted().is_none());
        let (mut ws, step) = lane_row(false, json!({}));
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert!(ws.badges().iter().any(|(b, _)| *b == super::super::badges::Badge::Result));
    }

    #[test]
    fn a_curve_linear_pattern_step_keeps_its_card() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Curves");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("circle", &json!({"center": [10, 10], "radius": 3})).unwrap();
        let sketch = s.doc.sketches[0].id;
        s.selection = vec![shapecraft_doc::Pick::SketchEntity { sketch, entity: 0 }];
        s.execute("pattern", &json!({"direction": [1, 0, 0], "spacing": 10, "count": 3})).unwrap();
        s.active_sketch = None;
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert!(!matches!(ws.tool, Tool::Pattern(_)), "{:?}", ws.tool);
        assert!(step_rows(&ws, step).is_none_or(|(_, rows, _)| !rows.iter().any(|r| matches!(r, Row::Choice("Distance Type", ..)))));
    }

    /// A step along −X keeps its side when its distance changes on the canvas: the copies stay at negative x.
    #[test]
    fn an_opened_linear_pattern_along_minus_x_keeps_its_side() {
        let (mut ws, step) = lane_row(false, json!({"direction": [-1, 0, 0]}));
        ws.open_history_step(step);
        step_tool(&mut ws);
        let Tool::Pattern(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        assert_eq!(t.dirs[0].distance, -20.0);
        t.dirs[0].distance *= 1.5;
        sync_linear_step(&mut ws);
        assert_eq!(step_params(&ws, step)["directions"][0]["distance"], json!(-30.0));
        let max_x = ws.session.doc.bodies.iter().filter_map(|b| b.mesh.bounds()).map(|(_, hi)| hi[0]).fold(f32::MIN, f32::max);
        assert_eq!(ws.session.doc.bodies.len(), 3);
        assert!(max_x <= 5.0 + 1e-3, "every copy on the −X side: {max_x}");
    }

    /// A step saved with `"merge": true` reads Union; New Body picked on the canvas makes it New Body.
    #[test]
    fn a_merged_linear_pattern_step_goes_to_new_body_from_the_canvas() {
        let (mut ws, step) = lane_row(false, json!({"spacing": 5, "merge": true}));
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert_eq!(linear_tool(&ws).result, "union");
        ws.tool = Tool::Pattern(super::super::tools::PatternTool { result: "new", ..linear_tool(&ws) });
        sync_linear_step(&mut ws);
        assert_eq!(step_linear(&ws, step).map(|p| p.result), Some("new"));
        assert_eq!(linear_tool(&ws).result, "new");
        // A merged step whose distance changes stays Union.
        let (mut ws, step) = lane_row(false, json!({"spacing": 5, "merge": true}));
        apply(&mut ws, Source::Step(step), "distance.0", json!(6.0));
        let p = step_params(&ws, step);
        assert_eq!((p["result"].clone(), p.get("merge")), (json!("union"), None), "{p}");
    }

    /// The × on one of two bodies keeps the arrow the pattern was pulled along.
    #[test]
    fn dropping_a_body_from_the_linear_card_keeps_its_arrow() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Two");
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 4, "width": 4, "height": 4})).unwrap();
        s.execute("primitive", &json!({"kind": "box", "at": [10, 0, 0], "length": 4, "width": 4, "height": 4})).unwrap();
        s.selection = s.doc.bodies.iter().map(|b| shapecraft_doc::Pick::Body { body: b.id }).collect();
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.start_tool(crate::workspace::toolbar::ToolKind::Pattern);
        let Tool::Pattern(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        (t.active, t.dirs[2].distance, t.dirs[2].count) = (2, 20.0, 3);
        linear_drop(&mut ws, 0, 0);
        let t = linear_tool(&ws);
        assert_eq!((t.items.len(), t.active, t.dirs[2].distance), (1, 2, 20.0));
    }

    #[test]
    fn a_merged_linear_pattern_step_reads_union() {
        let (ws, step) = lane_row(false, json!({"spacing": 5, "merge": true}));
        let (_, rows, _) = step_rows(&ws, step).unwrap();
        assert!(rows.iter().any(|r| matches!(r, Row::Segments("Result", "Union", ..))));
    }

    /// A pattern that touched no other body lists its own body; Edit... then Done with nothing changed keeps it.
    #[test]
    fn confirming_a_lone_patterns_own_body_changes_nothing() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Lone");
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [28, -2], "opposite": [32, 2]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10, "result": "new"})).unwrap();
        let block = s.doc.bodies[0].id;
        s.selection.clear();
        s.execute("pattern_circular", &json!({"items": [block.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "count": 4, "result": "union"}))
            .unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        assert_eq!(cut_list(&ws, step), Some(vec![block]));
        cut_begin(&mut ws, step, false);
        cut_done(&mut ws, step);
        let volume = ws.session.kernel.mass_props(&ws.session.doc.body(block).unwrap().shape).unwrap().volume;
        assert!((volume - 640.0).abs() < 1e-6, "{volume}");
    }

    /// The × on one body's chip lets go of that body; on the last one it starts the picking over.
    #[test]
    fn a_circular_pattern_card_lets_go_of_one_target_body() {
        let (mut ws, step, [_, b, c, _]) = posts("subtract");
        target_drop(&mut ws, step, 0);
        assert_eq!(cut_list(&ws, step), Some(vec![c]));
        let volume = |ws: &Workspace, id: ItemId| ws.session.kernel.mass_props(&ws.session.doc.body(id).unwrap().shape).unwrap().volume;
        assert!((volume(&ws, b) - 4000.0).abs() < 1e-6, "the second post is whole again");
        assert!((volume(&ws, c) - 3920.0).abs() < 1e-6);
        target_drop(&mut ws, step, 0);
        assert_eq!(ws.cut_edit, Some((step, Vec::new())));
        assert!((volume(&ws, c) - 3920.0).abs() < 1e-6, "nothing changes until Done");
    }

    /// A step written with the older `"merge": true` reads as Union.
    #[test]
    fn a_merge_step_reads_as_union() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Merge ring");
        s.execute("primitive", &json!({"kind": "box", "at": [25, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let body = s.doc.bodies[0].id;
        s.execute("pattern_circular", &json!({"items": [body.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "count": 4, "merge": true}))
            .unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        assert_eq!(step_circular(&ws, step).map(|p| p.result), Some("union"));
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert_eq!(circular_tool(&ws).result, "union");
    }

    /// A step that ran on the selection (no `items`, no `body`/`faces`) reopens its tool and shows its body; a
    /// faces step logged the same way shows no bodies.
    #[test]
    fn a_step_made_from_the_selection_reopens_its_tool() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Selected ring");
        s.execute("primitive", &json!({"kind": "box", "at": [25, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let body = s.doc.bodies[0].id;
        s.selection = vec![shapecraft_doc::Pick::Body { body }];
        s.execute("pattern_circular", &json!({"origin": [0, 0, 0], "axis": [0, 0, 1], "count": 4})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        let h = ws.session.all_steps()[step].clone();
        assert_eq!(step_picks::picks(&h, &circular_slot("Bodies")).len(), 1);
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert_eq!(circular_tool(&ws).items, vec![body]);

        let (mut s, body, rib, ..) = ribbed_cylinder();
        s.selection = rib.iter().map(|&face| shapecraft_doc::Pick::Face { body, face }).collect();
        s.execute("pattern_circular", &json!({"origin": [0, 0, 0], "axis": [0, 0, 1], "count": 6})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        let h = ws.session.all_steps()[step].clone();
        assert_eq!(step_picks::picks(&h, &circular_slot("Bodies")).len(), 0);
        assert_eq!(step_picks::picks(&h, &circular_slot("Faces")).len(), rib.len());
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert_eq!(circular_tool(&ws).faces, Some((body, rib)));
    }

    /// Faces picked again with the step open, then undone: it stays undone.
    #[test]
    fn undoing_a_faces_repick_with_the_step_open_stays_undone() {
        let (mut s, body, rib, ..) = ribbed_cylinder();
        s.execute("primitive", &json!({"kind": "box", "at": [100, 0, 0], "length": 4, "width": 4, "height": 4})).unwrap();
        let other = s.doc.bodies[1].id;
        s.execute("pattern_circular", &json!({"items": [other.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "count": 6})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        sync_circular_step(&mut ws);
        // Picking from the card takes over from the canvas tool, as the card does.
        ws.tool = Tool::Idle;
        step_picks::begin(&mut ws, step, circular_slot("Faces"), serde_json::Map::new());
        for &face in &rib {
            step_picks::click(&mut ws, Some(shapecraft_doc::Pick::Face { body, face }));
        }
        step_picks::end(&mut ws, true);
        step_tool(&mut ws);
        sync_circular_step(&mut ws);
        assert!(circular_tool(&ws).faces.is_some());
        let _ = ws.run("undo", json!({}));
        for _ in 0..3 {
            sync_circular_step(&mut ws);
        }
        let p = step_params(&ws, step);
        assert_eq!(p["items"], json!([other.0]), "{p}");
        assert!(p.get("faces").is_none(), "{p}");
        assert_eq!(circular_tool(&ws).items, vec![other]);
    }

    /// An axis the step can't take is tried once; the tool goes back to the step's axis.
    #[test]
    fn a_refused_axis_on_the_opened_tool_is_tried_once() {
        let (mut ws, step, ..) = rib_ring();
        ws.open_history_step(step);
        step_tool(&mut ws);
        sync_circular_step(&mut ws);
        let (before, depth) = (step_params(&ws, step), ws.session.undo_depth());
        let mut t = circular_tool(&ws);
        assert!(t.set_about(&ws.session, super::super::tools::CircularAxis::Free(glam::DVec3::ZERO, glam::DVec3::X)));
        ws.tool = Tool::CircularPattern(t);
        sync_circular_step(&mut ws);
        assert!(ws.toasts.iter().any(|t| t.text.contains("pick the whole feature")));
        assert_eq!(step_params(&ws, step), before);
        assert_eq!(circular_tool(&ws).about, Some(super::super::tools::CircularAxis::Free(glam::DVec3::ZERO, glam::DVec3::Z)));
        ws.toasts.clear();
        for _ in 0..3 {
            sync_circular_step(&mut ws);
        }
        assert!(ws.toasts.is_empty(), "not tried again");
        assert_eq!((step_params(&ws, step), ws.session.undo_depth()), (before, depth));
    }

    /// Ruling: the faces picked again leave the rib short a side: the step can't take them and stays as it was.
    #[test]
    fn a_failing_card_edit_leaves_the_step_as_it_was() {
        let (mut ws, step, body, rib, ..) = rib_ring();
        ws.open_history_step(step);
        let before = step_params(&ws, step);
        let volume = step_volume(&ws);
        step_picks::begin(&mut ws, step, circular_slot("Faces"), serde_json::Map::new());
        step_picks::click(&mut ws, Some(shapecraft_doc::Pick::Face { body, face: rib[0] }));
        step_picks::end(&mut ws, true);
        assert_eq!(step_params(&ws, step), before);
        assert!(ws.session.all_steps()[step].error.is_none());
        assert!((step_volume(&ws) - volume).abs() < 1e-9);
        assert!(
            ws.toasts.iter().any(|t| t.text.contains("pick the whole feature")),
            "{:?}",
            ws.toasts.iter().map(|t| &t.text).collect::<Vec<_>>()
        );
    }

    /// Two 10 mm blocks at x = 0 and 30 and one turn made with Rotate Around Axis, 20° about the line along Y through
    /// (0, 0, 10) (the first block's top left edge): the second block whole and, unless `body_only`, the first block's
    /// top, which tilts about that edge. Returns the workspace and the step.
    fn axis_turn(body_only: bool) -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Axis turn");
        let mut ids = Vec::new();
        for x in [0.0, 30.0] {
            s.execute("sketch", &json!({"plane": "xy"})).unwrap();
            s.execute("rectangle", &json!({"corner": [x, 0], "opposite": [x + 10.0, 10]})).unwrap();
            s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10})).unwrap();
            ids.push(s.doc.bodies.last().unwrap().id.0);
        }
        let b = s.doc.body(ItemId(ids[0])).unwrap();
        let top = (0..s.kernel.face_count(&b.shape).unwrap())
            .find(|&f| s.kernel.face_plane(&b.shape, f).unwrap().is_some_and(|p| p.normal.z > 0.99))
            .unwrap();
        let mut p = json!({"items": [ids[1]], "origin": [0, 0, 10], "axis": [0, 1, 0], "angle": 20, "copy": false, "tool": "axis"});
        if !body_only {
            p["faces"] = json!([{"body": ids[0], "faces": [top]}]);
        }
        s.execute("rotate", &p).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        assert!(s.all_steps()[step].error.is_none());
        (Workspace::new(s, crate::settings::Settings::default()), step)
    }

    fn rotate_tool(ws: &Workspace) -> super::super::tools::RotateAxisTool {
        if let Tool::RotateAxis(t) = &ws.tool { Some(t.clone()) } else { None }.unwrap()
    }

    fn opened_axis_turn(body_only: bool) -> (Workspace, usize) {
        let (mut ws, step) = axis_turn(body_only);
        ws.open_history_step(step);
        step_tool(&mut ws);
        (ws, step)
    }

    /// The look drawn for `step` while its card is open, or its row hovered.
    fn step_look_of(ws: &mut Workspace, step: usize, hovered: bool) -> crate::workspace::history::StepLook {
        ws.show_history = true;
        ws.history.open = (!hovered).then_some(step);
        ws.history.hovered = hovered.then_some((step, ws.now));
        ws.history.looks.clear();
        ws.refresh_step_look(&egui::Context::default());
        ws.shown_look().filter(|(s, _)| *s == step).map(|(_, l)| l.clone()).unwrap()
    }

    /// The lowest and highest corner of the ghost points with x over 20 (the turned block), or under (the tilted top).
    fn ghost_span(look: &crate::workspace::history::StepLook, block: bool) -> (glam::DVec3, glam::DVec3) {
        let part = look.was.iter().flatten().filter(|p| (p.x > 20.0) == block);
        part.fold((glam::DVec3::splat(f64::MAX), glam::DVec3::splat(f64::MIN)), |(l, h), p| (l.min(*p), h.max(*p)))
    }

    fn assert_block_where_it_was(look: &crate::workspace::history::StepLook) {
        let (lo, hi) = ghost_span(look, true);
        let near = |a: glam::DVec3, b: [f64; 3]| a.distance(glam::DVec3::from(b)) < 1e-3;
        assert!(near(lo, [30.0, 0.0, 0.0]) && near(hi, [40.0, 10.0, 10.0]), "{lo}..{hi}");
    }

    #[test]
    fn a_rotate_step_shows_what_it_turned_where_it_was() {
        let (mut ws, step) = axis_turn(false);
        let l = step_look_of(&mut ws, step, false);
        assert_block_where_it_was(&l);
        // Of the block whose top tilted, only the wedge it lost (10 − 10·tan 20° at its thick end).
        let (lo, hi) = ghost_span(&l, false);
        assert!((lo.z - 6.3603).abs() < 1e-3 && (hi.z - 10.0).abs() < 1e-3 && (hi.x - 10.0).abs() < 1e-3, "{lo}..{hi}");
        assert!(!l.made.is_empty() && l.gone.is_empty() && l.faint.is_empty());
        let corner = glam::DVec3::new(40.0, 0.0, 10.0);
        assert!(l.outline.iter().flatten().any(|p| p.distance(corner) < 1e-3), "the ghost has its edges");
        // (The outline shows through everything, so on the turned bodies it would bring out their hidden edges.)
        let on_ghost = |p: &glam::DVec3| l.was.iter().flatten().any(|q| q.distance(*p) < 1e-3);
        assert!(l.outline.iter().flatten().all(on_ghost), "only the ghost is outlined");
    }

    #[test]
    fn a_hovered_rotate_step_shows_its_look_and_no_tool() {
        let (mut ws, step) = axis_turn(false);
        let sizes = |l: crate::workspace::history::StepLook| (l.was.len(), l.made.len(), l.outline.len());
        let open = sizes(step_look_of(&mut ws, step, false));
        assert!(open.0 > 0);
        assert_eq!(sizes(step_look_of(&mut ws, step, true)), open);
        assert!(matches!(ws.tool, Tool::Idle), "{:?}", ws.tool);
        assert!(ws.rotate_badges_screen().is_empty());
    }

    #[test]
    fn a_rotate_step_that_copies_has_no_ghost() {
        let (mut ws, step) = axis_turn(true);
        ws.session.execute("edit_step", &json!({"step": step, "params": {"copy": true}})).unwrap();
        let l = step_look_of(&mut ws, step, false);
        assert!(l.was.is_empty() && !l.made.is_empty(), "{} ghost, {} made", l.was.len(), l.made.len());
    }

    /// A pocket's faces copied a quarter turn round cut a second pocket: nothing left its place, so there's no ghost.
    #[test]
    fn a_rotate_step_that_copies_a_pocket_has_no_ghost() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Pocket");
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 40, "width": 40, "height": 10})).unwrap();
        let body = s.doc.bodies[0].id;
        let pocket =
            json!({"kind": "box", "at": [12, 0, 6], "length": 6, "width": 6, "height": 10, "result": "subtract", "from": [body.0]});
        s.execute("primitive", &pocket).unwrap();
        let b = s.doc.body(body).unwrap();
        let faces: Vec<u32> = (0..s.kernel.face_count(&b.shape).unwrap())
            .filter(|&f| {
                let bb = s.kernel.bounds(&s.kernel.face(&b.shape, f).unwrap()).unwrap();
                bb.min.x > 8.0 && bb.max.x < 16.0 && bb.min.y > -4.0 && bb.max.y < 4.0
            })
            .collect();
        assert_eq!(faces.len(), 5, "four walls and the floor");
        let turn = json!({"faces": [{"body": body.0, "faces": faces}], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 90, "copy": true, "tool": "axis"});
        s.execute("rotate", &turn).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        assert!(!s.step_turned_from(step).unwrap().is_empty(), "the second pocket took material away");
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        let l = step_look_of(&mut ws, step, false);
        assert!(l.was.is_empty() && !l.made.is_empty(), "{} ghost, {} made", l.was.len(), l.made.len());
    }

    /// A 10 mm box at x 30..40 mirrored across x = 20, to x 0..10. Returns the workspace and the step.
    fn mirrored_box(copy: bool) -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Mirror");
        s.execute("primitive", &json!({"kind": "box", "at": [35, 5, 0], "length": 10, "width": 10, "height": 10})).unwrap();
        let body = s.doc.bodies[0].id;
        s.execute("mirror", &json!({"items": [body.0], "origin": [20, 0, 0], "normal": [1, 0, 0], "copy": copy})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        (Workspace::new(s, crate::settings::Settings::default()), step)
    }

    #[test]
    fn a_mirror_step_shows_its_copy_hovered_or_open() {
        let (mut ws, step) = mirrored_box(true);
        let open = step_look_of(&mut ws, step, false);
        let hovered = step_look_of(&mut ws, step, true);
        assert_eq!(open.made, hovered.made);
        for l in [open, hovered] {
            let (lo, hi) = l.made.iter().flatten().fold((f64::MAX, f64::MIN), |(lo, hi), p| (lo.min(p.x), hi.max(p.x)));
            assert!(lo.abs() < 1e-3 && (hi - 10.0).abs() < 1e-3, "{lo}..{hi}");
            assert!(!l.outline.is_empty() && l.was.is_empty() && l.gone.is_empty());
        }
    }

    #[test]
    fn a_mirror_step_without_a_copy_shows_where_it_was() {
        let (mut ws, step) = mirrored_box(false);
        let l = step_look_of(&mut ws, step, false);
        assert_block_where_it_was(&l);
        assert!(!l.made.is_empty() && l.made.iter().flatten().all(|p| p.x < 10.001) && l.gone.is_empty());
        let outlined = |x: f64| l.outline.iter().flatten().any(|p| (p.x - x).abs() < 1e-3);
        assert!(outlined(0.0) && outlined(40.0), "both have their edges");
    }

    #[test]
    fn a_turn_made_another_way_keeps_the_plain_look() {
        let (mut ws, step) = plain_turn();
        let l = step_look_of(&mut ws, step, false);
        assert!(l.was.is_empty() && l.made.is_empty());
    }

    #[test]
    fn opening_a_rotate_around_axis_step_brings_its_tool_back() {
        let (mut ws, step) = axis_turn(false);
        let (before, depth) = (step_params(&ws, step), ws.session.undo_depth());
        ws.open_history_step(step);
        step_tool(&mut ws);
        let t = rotate_tool(&ws);
        assert_eq!(t.counts(), [1, 0, 1]);
        assert_eq!(t.angle, 20.0);
        assert!(!t.copy && t.axis.is_some());
        assert_eq!(ws.tool.opened_step().map(|s| s.0), Some(step));
        for _ in 0..3 {
            sync_rotate_step(&mut ws);
        }
        assert_eq!((step_params(&ws, step), ws.session.undo_depth()), (before, depth), "opening changes nothing");
        let label = ws.session.all_steps()[step].label.clone();
        assert!(label.starts_with("Rotate Around Axis"), "{label}");
        let (title, rows, _) = step_rows(&ws, step).unwrap();
        assert_eq!(title, label);
        assert_eq!(chip_kinds(&rows[0]), [0, 2], "a face and a body");
        assert!(matches!(&rows[1], Row::Picks("Axis", "axis", 1)), "Axis");
        assert!(matches!(&rows[2], Row::Number("Angle", "angle", _, a, _) if *a == 20.0), "Angle");
        assert!(matches!(&rows[3], Row::Switch("Copy", "copy", false)), "Copy");
    }

    /// A turn whose angle is an expression over a variable: the card and the handle show its value, the card its
    /// expression, and opening it changes nothing.
    #[test]
    fn a_rotate_around_axis_angle_typed_as_an_expression_opens_at_its_value() {
        let (mut ws, step) = axis_turn(true);
        ws.session.execute("set_variable", &json!({"name": "a", "value": "15"})).unwrap();
        ws.session.execute("edit_step", &json!({"step": step, "params": {"angle": "a * 2"}})).unwrap();
        let (before, depth) = (step_params(&ws, step), ws.session.undo_depth());
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert_eq!(rotate_tool(&ws).angle, 30.0, "the handle opens at the value");
        for _ in 0..3 {
            sync_rotate_step(&mut ws);
        }
        assert_eq!((step_params(&ws, step), ws.session.undo_depth()), (before, depth), "opening changes nothing");
        let (_, rows, _) = step_rows(&ws, step).unwrap();
        assert!(
            matches!(&rows[2], Row::Number("Angle", "angle", _, a, Some(e)) if *a == 30.0 && e == "a * 2"),
            "the card shows the value and the expression"
        );
        // Copy turned on leaves the angle's expression as it is.
        let Tool::RotateAxis(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        t.copy = true;
        sync_rotate_step(&mut ws);
        assert_eq!(step_params(&ws, step)["copy"], json!(true));
        assert_eq!(step_params(&ws, step)["angle"], json!("a * 2"));
    }

    /// The target badge sits where the dashed radius meets the axis.
    #[test]
    fn an_opened_rotate_step_puts_its_target_badge_at_the_foot_of_the_radius() {
        let (ws, _) = opened_axis_turn(false);
        let t = rotate_tool(&ws);
        assert!(t.foot().is_some());
        assert_eq!(t.axis_at, t.foot());
    }

    /// A box turned without Rotate Around Axis, and the turn's step.
    fn plain_turn() -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Plain turn");
        s.execute("primitive", &json!({"kind": "box", "at": [25, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let body = s.doc.bodies[0].id;
        s.execute("rotate", &json!({"items": [body.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 30})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let ws = Workspace::new(s, crate::settings::Settings::default());
        (ws, step)
    }

    #[test]
    fn a_turn_made_another_way_does_not_open_the_tool() {
        let (mut ws, step) = plain_turn();
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert!(matches!(ws.tool, Tool::Idle), "{:?}", ws.tool);
        let label = &ws.session.all_steps()[step].label;
        assert!(label.starts_with("Rotate 0"), "{label}");
    }

    #[test]
    fn an_opened_rotate_step_shows_a_pull_live_and_changes_on_release() {
        let (mut ws, step) = opened_axis_turn(false);
        let steps = ws.session.all_steps().len();
        let Tool::RotateAxis(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        t.dragging = Some((0.0, 45.0));
        t.angle = 45.0;
        settle(&mut ws);
        assert!(ws.preview.as_ref().is_some_and(|p| p.key.starts_with("edit_step") && p.doc.is_some()), "the pull shows");
        sync_rotate_step(&mut ws);
        assert_eq!(step_params(&ws, step)["angle"], json!(20), "nothing changes while held");
        let Tool::RotateAxis(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        t.dragging = None;
        sync_rotate_step(&mut ws);
        assert_eq!(step_params(&ws, step)["angle"], json!(45.0));
        assert_eq!(ws.session.all_steps().len(), steps, "the step itself changes");
        assert_eq!(rotate_tool(&ws).angle, 45.0);
    }

    /// Pulling an opened turn: what turned shows once, where it stood before the step, not where the step had put it.
    #[test]
    fn a_held_rotate_step_keeps_one_ghost_at_the_start() {
        let (mut ws, step) = opened_axis_turn(false);
        ws.show_history = true;
        let turned = rotate_tool(&ws).items()[0];
        let Tool::RotateAxis(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        t.dragging = Some((0.0, 45.0));
        t.angle = 45.0;
        settle(&mut ws);
        let (of, look) = ws.preview.as_ref().and_then(|p| p.look.as_ref()).unwrap();
        assert_eq!(*of, step);
        assert_block_where_it_was(look);
        assert!(ws.shown_doc().body(Workspace::before_id(turned)).is_none(), "no second ghost");
        assert!(ws.boolean_ghosts().is_empty());
    }

    /// A body selected before its turn was opened doesn't light up as it follows the held handle.
    #[test]
    fn a_held_rotate_step_shows_nothing_picked() {
        let (mut ws, _) = opened_axis_turn(false);
        ws.session.selection = vec![shapecraft_doc::Pick::Body { body: rotate_tool(&ws).items()[0] }];
        let Tool::RotateAxis(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        t.dragging = Some((0.0, 45.0));
        t.angle = 45.0;
        settle(&mut ws);
        assert!(ws.has_live_preview());
        assert!(ws.scene_selection().is_empty(), "{:?}", ws.scene_selection());
    }

    #[test]
    fn a_value_typed_on_an_opened_rotate_step_waits_for_enter() {
        let (mut ws, step) = opened_axis_turn(false);
        ws.numeric = Some("60".into());
        sync_rotate_step(&mut ws);
        assert_eq!(step_params(&ws, step)["angle"], json!(20));
        ws.commit_tool();
        assert_eq!(step_params(&ws, step)["angle"], json!(60.0));
        assert_eq!(ws.tool.opened_step().map(|s| s.0), Some(step), "its tool stays");
    }

    #[test]
    fn cancel_puts_an_opened_rotate_step_back() {
        let (mut ws, step) = opened_axis_turn(false);
        let Tool::RotateAxis(t) = &mut ws.tool else { panic!("{:?}", ws.tool) };
        t.angle = 45.0;
        sync_rotate_step(&mut ws);
        assert_eq!(step_params(&ws, step)["angle"], json!(45.0));
        ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel);
        assert_eq!(step_params(&ws, step)["angle"], json!(20));
        assert!(matches!(ws.tool, Tool::Idle));
    }

    #[test]
    fn a_chip_closed_on_a_rotate_step_takes_that_pick_out() {
        let (mut ws, step) = opened_axis_turn(false);
        let slot = step_picks::step_slots(&ws.session.all_steps()[step])[0];
        let k = step_picks::picks(&ws.session.all_steps()[step], &slot).iter().position(|p| step_picks::turned_kind(p) == 0).unwrap();
        step_picks::drop_one(&mut ws, step, slot, k);
        let p = step_params(&ws, step);
        assert_eq!((p["faces"].clone(), p["edges"].clone()), (json!([]), json!([])), "{p}");
        assert_eq!(p["items"].as_array().map(Vec::len), Some(1), "{p}");
        assert!(ws.pick_edit.is_none());
    }

    #[test]
    fn a_last_chip_closed_on_an_opened_rotate_step_starts_editing() {
        let (mut ws, step) = opened_axis_turn(true);
        let before = step_params(&ws, step);
        let pick = rotate_tool(&ws).selection()[0];
        let slot = step_picks::step_slots(&ws.session.all_steps()[step])[0];
        rotate_step_drop(&mut ws, step, slot, pick);
        sync_rotate_step(&mut ws);
        assert_eq!(rotate_tool(&ws).editing, Some(TurnField::Turned));
        assert!(ws.pick_edit.is_none() && !rotate_tool(&ws).has_picks());
        assert_eq!(step_params(&ws, step), before);
    }

    #[test]
    fn an_axis_chip_closed_on_an_opened_step_starts_editing_the_axis() {
        let (mut ws, step) = opened_axis_turn(false);
        let before = step_params(&ws, step);
        rotate_step_axis_off(&mut ws);
        sync_rotate_step(&mut ws);
        let t = rotate_tool(&ws);
        assert!(t.editing == Some(TurnField::Axis) && t.about.is_none() && ws.pick_edit.is_none(), "{t:?}");
        assert_eq!(step_params(&ws, step), before);
    }

    #[test]
    fn the_last_chip_dropped_starts_picking_again() {
        let (mut ws, step) = axis_turn(true);
        ws.open_history_step(step);
        let items = step_params(&ws, step)["items"].clone();
        let slot = step_picks::step_slots(&ws.session.all_steps()[step])[0];
        step_picks::drop_one(&mut ws, step, slot, 0);
        assert_eq!(step_params(&ws, ws.pick_edit.as_ref().map_or(step, |e| e.step))["items"], items);
        assert_eq!(ws.pick_edit.as_ref().map(|e| e.slot.label), Some("To Rotate"));
    }

    #[test]
    fn to_rotate_picked_again_applies_on_done() {
        let (mut ws, step) = opened_axis_turn(false);
        let slot = step_picks::step_slots(&ws.session.all_steps()[step])[0];
        step_picks::begin(&mut ws, step, slot, serde_json::Map::new());
        let face = ws.pick_edit.as_ref().and_then(|e| e.picks.iter().copied().find(|p| matches!(p, shapecraft_doc::Pick::Face { .. })));
        step_picks::click(&mut ws, face);
        let rolled = ws.pick_edit.as_ref().unwrap().step;
        assert_eq!(step_params(&ws, rolled)["faces"].as_array().map(Vec::len), Some(1), "nothing changes before Done");
        step_picks::end(&mut ws, true);
        let p = step_params(&ws, step);
        assert_eq!((p["faces"].clone(), p["items"].as_array().map(Vec::len)), (json!([]), Some(1)), "{p}");
        assert!(ws.session.all_steps()[step].error.is_none());
        sync_rotate_step(&mut ws);
        assert_eq!(rotate_tool(&ws).counts(), [0, 0, 1], "the tool is built again from the step");
    }

    /// The face-and-body turn of [`axis_turn`], made about the first block's top left edge itself (`"about"`).
    fn edge_axis_turn() -> (Workspace, usize) {
        let (ws, step) = axis_turn(false);
        let mut s = ws.session;
        let mut p = step_params_of(&s, step);
        let body = p["faces"][0]["body"].as_u64().unwrap();
        let m = &s.doc.body(ItemId(body)).unwrap().mesh;
        let edge = m
            .edges
            .iter()
            .zip(&m.edge_ids)
            .find(|(l, _)| l.iter().all(|q| q[0].abs() < 1e-6 && (q[2] - 10.0).abs() < 1e-6))
            .map(|(_, e)| *e)
            .unwrap();
        let _ = s.execute("undo", &json!({})).unwrap();
        for k in ["origin", "axis"] {
            p.as_object_mut().unwrap().remove(k);
        }
        p["about"] = json!({"body": body, "edge": edge});
        s.execute("rotate", &p).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        assert!(s.all_steps()[step].error.is_none());
        (Workspace::new(s, crate::settings::Settings::default()), step)
    }

    fn step_params_of(s: &shapecraft_engine::Session, step: usize) -> Value {
        s.all_steps()[step].entries[0].params.clone()
    }

    #[test]
    fn a_chip_closed_while_the_axis_is_picked_again_leaves_both_alone() {
        let (mut ws, step) = edge_axis_turn();
        ws.open_history_step(step);
        let slots = step_picks::step_slots(&ws.session.all_steps()[step]);
        step_picks::begin(&mut ws, step, slots[1], serde_json::Map::new());
        let (rolled, axis_picks) = ws.pick_edit.as_ref().map(|e| (e.step, e.picks.clone())).unwrap();
        assert_eq!(axis_picks.len(), 1);
        let faces = step_params(&ws, rolled)["faces"].clone();
        step_picks::drop_one(&mut ws, rolled, slots[0], 0);
        let ed = ws.pick_edit.as_ref().unwrap();
        assert_eq!((ed.slot, &ed.picks), (slots[1], &axis_picks), "the Axis edit is untouched");
        assert_eq!(step_params(&ws, rolled)["faces"], faces);
    }

    #[test]
    fn an_unmarked_turns_axis_picked_again_keeps_its_line() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Plain turn axis");
        s.execute("primitive", &json!({"kind": "box", "at": [25, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let body = s.doc.bodies[0].id;
        s.execute("rotate", &json!({"items": [body.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 30})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        let axis = step_picks::step_slots(&ws.session.all_steps()[step])[1];
        step_picks::begin(&mut ws, step, axis, serde_json::Map::new());
        let edge = ws.session.doc.body(body).unwrap().mesh.edge_ids[0];
        step_picks::click(&mut ws, Some(shapecraft_doc::Pick::Edge { body, edge }));
        step_picks::end(&mut ws, true);
        let p = step_params(&ws, step);
        assert_eq!((p["origin"].clone(), p["axis"].clone()), (json!([0, 0, 0]), json!([0, 0, 1])), "{p}");
        assert_eq!(p["about"], json!({"body": body.0, "edge": edge}), "{p}");
    }

    /// A step's `origin` and `axis`, if it has both.
    fn line_of(p: &Value) -> Option<[[f64; 3]; 2]> {
        Some([serde_json::from_value(p.get("origin")?.clone()).ok()?, serde_json::from_value(p.get("axis")?.clone()).ok()?])
    }

    /// Starts Axis ▸ Edit... on the step.
    fn pick_axis_again(ws: &mut Workspace, step: usize) {
        ws.open_history_step(step);
        let slot = step_picks::step_slots(&ws.session.all_steps()[step])[1];
        step_picks::begin(ws, step, slot, serde_json::Map::new());
    }

    /// The Axis row's noun and count on the step's card.
    fn axis_row(ws: &Workspace, step: usize) -> Option<(&'static str, usize)> {
        let (_, rows, _) = step_rows(ws, step)?;
        rows.iter().find_map(|r| if let Row::Picks("Axis", noun, n) = r { Some((*noun, *n)) } else { None })
    }

    #[test]
    fn a_turn_about_an_edge_takes_an_origin_axis() {
        let (mut ws, step) = edge_axis_turn();
        // The whole block only: its other one's top can't turn about Z on its own.
        let _ = ws.run("edit_step", json!({"step": step, "params": {"faces": null}}));
        let before = step_params(&ws, step);
        pick_axis_again(&mut ws, step);
        step_picks::take_world_axis(&mut ws, 2);
        let rolled = ws.pick_edit.as_ref().unwrap().step;
        assert_eq!(axis_row(&ws, rolled), Some(("axis", 1)));
        step_picks::end(&mut ws, true);
        assert!(ws.pick_edit.is_none());
        let p = step_params(&ws, step);
        assert_eq!(p.get("about"), None, "{p}");
        assert_eq!(line_of(&p), Some([[0.0; 3], [0.0, 0.0, 1.0]]), "{p}");
        assert!(ws.session.all_steps()[step].error.is_none());
        let _ = ws.run("undo", json!({}));
        assert_eq!(step_params(&ws, step), before);
    }

    #[test]
    fn a_turn_about_a_line_takes_an_edge() {
        let (mut ws, step) = axis_turn(false);
        let body = step_params(&ws, step)["faces"][0]["body"].as_u64().unwrap();
        pick_axis_again(&mut ws, step);
        let m = &ws.session.doc.body(ItemId(body)).unwrap().mesh;
        let edge = m
            .edges
            .iter()
            .zip(&m.edge_ids)
            .find(|(l, _)| l.iter().all(|q| q[0].abs() < 1e-6 && (q[2] - 10.0).abs() < 1e-6))
            .map(|(_, e)| *e)
            .unwrap();
        step_picks::click(&mut ws, Some(shapecraft_doc::Pick::Edge { body: ItemId(body), edge }));
        step_picks::end(&mut ws, true);
        let p = step_params(&ws, step);
        assert_eq!(p["about"], json!({"body": body, "edge": edge}), "{p}");
        assert!(p.get("origin").is_none() && p.get("axis").is_none(), "{p}");
    }

    #[test]
    fn a_turn_about_a_line_opens_with_it_and_done_keeps_it() {
        let (mut ws, step) = axis_turn(false);
        pick_axis_again(&mut ws, step);
        let ed = ws.pick_edit.as_ref().unwrap();
        assert_eq!((ed.line, ed.count()), (Some((glam::DVec3::Z * 10.0, glam::DVec3::Y)), 1));
        assert_eq!(axis_row(&ws, ed.step), Some(("axis", 1)));
        step_picks::end(&mut ws, true);
        assert!(ws.pick_edit.is_none());
        let p = step_params(&ws, step);
        assert_eq!(line_of(&p), Some([[0.0, 0.0, 10.0], [0.0, 1.0, 0.0]]), "{p}");
        assert_eq!(p.get("about"), None, "{p}");
    }

    #[test]
    fn a_turn_takes_a_sketch_line_as_its_axis() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Turn about a line");
        s.execute("sketch", &json!({"plane": "xz"})).unwrap();
        s.execute("line", &json!({"a": [20, 0], "b": [20, 10]})).unwrap();
        let sketch = s.active_sketch.unwrap();
        s.active_sketch = None;
        s.execute("primitive", &json!({"kind": "box", "at": [40, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let body = s.doc.bodies[0].id.0;
        s.execute("rotate", &json!({"items": [body], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 30, "tool": "axis"})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        pick_axis_again(&mut ws, step);
        let line = shapecraft_doc::Pick::SketchEntity { sketch, entity: 0 };
        step_picks::click(&mut ws, Some(line));
        assert_eq!(ws.session.selection, [line]);
        assert_eq!(ws.pick_edit.as_ref().unwrap().count(), 1);
        step_picks::end(&mut ws, true);
        let p = step_params(&ws, step);
        let [o, d] = line_of(&p).unwrap();
        assert!((glam::DVec3::from(o) - glam::DVec3::X * 20.0).length() < 1e-9, "{p}");
        assert!((d[2].abs() - 1.0).abs() < 1e-9, "{p}");
        assert_eq!(p.get("about"), None, "{p}");
    }

    #[test]
    fn the_same_axis_clicked_again_lets_go() {
        let (mut ws, step) = edge_axis_turn();
        pick_axis_again(&mut ws, step);
        step_picks::take_world_axis(&mut ws, 0);
        assert!(ws.pick_edit.as_ref().unwrap().picks.is_empty() && ws.session.selection.is_empty());
        step_picks::take_world_axis(&mut ws, 0);
        assert_eq!(ws.pick_edit.as_ref().unwrap().count(), 0);
        step_picks::end(&mut ws, true);
        assert!(ws.pick_edit.is_some(), "nothing picked keeps picking");
    }

    #[test]
    fn an_origin_axis_dropped_from_its_chip_is_picked_again() {
        let (mut ws, step) = axis_turn(true);
        ws.open_history_step(step);
        let slot = step_picks::step_slots(&ws.session.all_steps()[step])[1];
        step_picks::drop_one(&mut ws, step, slot, 0);
        assert_eq!(ws.pick_edit.as_ref().unwrap().count(), 0);
        step_picks::take_world_axis(&mut ws, 0);
        let rolled = ws.pick_edit.as_ref().unwrap().step;
        step_picks::drop_one(&mut ws, rolled, slot, 0);
        assert_eq!(ws.pick_edit.as_ref().unwrap().count(), 0, "dropped while picking");
        step_picks::take_world_axis(&mut ws, 0);
        step_picks::end(&mut ws, true);
        assert_eq!(line_of(&step_params(&ws, step)), Some([[0.0; 3], [1.0, 0.0, 0.0]]));
    }

    /// Closing a chip of one row while another is picked again changes neither.
    #[test]
    fn a_chip_closed_on_another_row_leaves_the_pick_alone() {
        let (mut ws, step) = axis_turn(true);
        ws.open_history_step(step);
        let slots = step_picks::step_slots(&ws.session.all_steps()[step]);
        for (picking, closed) in [(slots[1], slots[0]), (slots[0], slots[1])] {
            step_picks::begin(&mut ws, step, picking, serde_json::Map::new());
            let ed = ws.pick_edit.clone().unwrap();
            step_picks::drop_one(&mut ws, ed.step, closed, 0);
            let now = ws.pick_edit.as_ref().unwrap();
            assert_eq!((&now.picks, now.line), (&ed.picks, ed.line), "{}", picking.label);
            ws.escape();
        }
    }

    #[test]
    fn escape_leaves_the_axis_as_it_was() {
        let (mut ws, step) = edge_axis_turn();
        let before = step_params(&ws, step);
        pick_axis_again(&mut ws, step);
        step_picks::take_world_axis(&mut ws, 2);
        ws.escape();
        assert!(ws.pick_edit.is_none());
        assert_eq!(step_params(&ws, step), before);
    }

    #[test]
    fn a_plain_turn_takes_an_origin_axis() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Plain turn");
        s.execute("primitive", &json!({"kind": "box", "at": [25, 0, 0], "length": 10, "width": 10, "height": 5})).unwrap();
        let body = s.doc.bodies[0].id.0;
        s.execute("rotate", &json!({"items": [body], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 30})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        assert_eq!(axis_row(&ws, step), Some(("axis", 1)));
        pick_axis_again(&mut ws, step);
        step_picks::take_world_axis(&mut ws, 0);
        step_picks::end(&mut ws, true);
        let p = step_params(&ws, step);
        assert_eq!(line_of(&p), Some([[0.0; 3], [1.0, 0.0, 0.0]]), "{p}");
        assert_eq!(p.get("about"), None, "{p}");
    }

    #[test]
    fn a_revolves_axis_edit_takes_no_free_line() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Revolve axis");
        s.execute("sketch", &json!({"plane": "xz"})).unwrap();
        s.execute("rectangle", &json!({"corner": [5, 0], "opposite": [10, 10]})).unwrap();
        let sketch = s.active_sketch.unwrap().0;
        s.execute("revolve", &json!({"sketch": sketch, "region": 0, "axis": {"origin": [0, 0, 0], "dir": [0, 0, 1]}, "angle": 360}))
            .unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        let slot = step_picks::step_slots(&ws.session.all_steps()[step])[0];
        assert_eq!(slot.label, "Axis");
        step_picks::begin(&mut ws, step, slot, serde_json::Map::new());
        step_picks::take_world_axis(&mut ws, 0);
        let ed = ws.pick_edit.as_ref().unwrap();
        assert_eq!((ed.line, ed.count()), (None, 0));
    }

    /// A 20 mm box whose top Offset Face pushed out 2 (or to a total of 22), an edge filleted after it, and the offset
    /// step opened. The box's height is the variable `h`.
    fn opened_offset(total: bool) -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Offset step");
        s.execute("set_variable", &json!({"name": "h", "value": "20"})).unwrap();
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": "h", "result": "new"})).unwrap();
        let body = s.doc.bodies[0].id;
        let (top, bottom) = (flat(&s, glam::DVec3::Z), flat(&s, glam::DVec3::NEG_Z));
        let mut p = json!({"body": body.0, "faces": [top], "distance": 2});
        if total {
            p = json!({"body": body.0, "faces": [top], "distance": 22, "distance_type": "total", "opposite": {"body": body.0, "face": bottom}});
        }
        s.execute("offset_face", &p).unwrap();
        let step = s.all_steps().len() - 1;
        let m = &s.doc.bodies[0].mesh;
        let edge = m.edges.iter().zip(&m.edge_ids).find(|(l, _)| l.iter().all(|p| p[0].abs() < 1e-4 && p[1].abs() < 1e-4)).unwrap().1;
        s.execute("fillet", &json!({"body": body.0, "edges": [edge], "radius": 1})).unwrap();
        s.selection.clear();
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        (ws, step)
    }

    /// The first body's flat face looking along `dir`.
    fn flat(s: &shapecraft_engine::Session, dir: glam::DVec3) -> u32 {
        let b = &s.doc.bodies[0].shape;
        (0..s.kernel.face_count(b).unwrap())
            .find(|&f| s.kernel.face_plane(b, f).unwrap().is_some_and(|p| p.normal.dot(dir) > 0.99))
            .unwrap()
    }

    fn offset_tool(ws: &Workspace) -> super::super::tools::OffsetFaceTool {
        let Tool::OffsetFace(t) = &ws.tool else { panic!("no offset tool: {:?}", ws.tool) };
        t.clone()
    }

    /// What the arrow's value reads: the total or the offset.
    fn offset_shown(ws: &Workspace) -> f64 {
        let t = offset_tool(ws);
        t.shown(t.kind())
    }

    /// The offset arrow pulled to `d` and let go.
    fn pull_offset(ws: &mut Workspace, d: f64) {
        ws.tool = Tool::OffsetFace(super::super::tools::OffsetFaceTool { distance: d, dragging: None, ..offset_tool(ws) });
        ws.commit_tool();
        step_tool(ws);
    }

    fn labels(ws: &Workspace, step: usize) -> (String, Vec<&'static str>) {
        let (title, rows, _) = step_rows(ws, step).unwrap();
        let label = |r: &Row| match r {
            Row::Picks(l, ..) | Row::Choice(l, ..) | Row::Number(l, ..) => *l,
            _ => "other",
        };
        (title, rows.iter().map(label).collect())
    }

    /// The lowest and highest corner of these points.
    fn span<'a>(points: impl Iterator<Item = &'a glam::DVec3>) -> (glam::DVec3, glam::DVec3) {
        points.fold((glam::DVec3::splat(f64::MAX), glam::DVec3::splat(f64::MIN)), |(l, h), p| (l.min(*p), h.max(*p)))
    }

    #[test]
    fn an_offset_step_is_green_all_over_with_its_old_face_outlined() {
        // Pulled out: a 20 mm box to 22. Hovered and open look the same.
        for hovered in [true, false] {
            let (mut ws, step) = opened_offset(false);
            let look = step_look_of(&mut ws, step, hovered);
            let (lo, hi) = span(look.made.iter().flatten());
            assert!(lo.z.abs() < 1e-4 && (hi.z - 22.0).abs() < 1e-4, "the whole body: {lo} {hi}");
            assert!(look.outline.iter().flatten().all(|p| (p.z - 20.0).abs() < 1e-4) && !look.outline.is_empty());
            assert!(look.gone.is_empty() && look.was.is_empty() && look.faint.is_empty());
        }
    }

    #[test]
    fn a_pushed_in_offset_step_outlines_the_face_outside_it() {
        let (mut ws, step) = offset_on(|s| {
            s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
            json!({"body": s.doc.bodies[0].id.0, "faces": [flat(s, glam::DVec3::Z)], "distance": -3})
        });
        let look = step_look_of(&mut ws, step, false);
        let (lo, hi) = span(look.made.iter().flatten());
        assert!(lo.z.abs() < 1e-4 && (hi.z - 17.0).abs() < 1e-4, "the smaller body: {lo} {hi}");
        assert!(look.outline.iter().flatten().all(|p| (p.z - 20.0).abs() < 1e-4) && !look.outline.is_empty());
        assert!(look.gone.is_empty());
    }

    #[test]
    fn a_round_offset_step_outlines_its_old_wall() {
        // Pulled out of the part a rod grows and a hole shrinks, pushed in the other way round.
        for (hole, r) in [(false, 6.0_f64), (true, 4.0), (false, 4.0), (true, 6.0)] {
            let (mut ws, step) = opened_round(hole, Some("diameter"), json!(2.0 * r));
            let look = step_look_of(&mut ws, step, false);
            let radius = |p: &glam::DVec3| p.truncate().length();
            let (lo, hi) = span(look.made.iter().flatten());
            assert!(lo.z.abs() < 1e-4 && (hi.z - 20.0).abs() < 1e-4, "hole {hole}, {r}: the whole body: {lo} {hi}");
            assert!(look.made.iter().flatten().any(|p| (radius(p) - r).abs() < 1e-3), "hole {hole}, {r}: the new wall");
            assert!(!look.outline.is_empty() && look.gone.is_empty(), "hole {hole}, {r}");
            for p in look.outline.iter().flatten() {
                assert!((radius(p) - 5.0).abs() < 1e-3, "hole {hole}, {r}: {p}");
                assert!(p.z.abs() < 1e-4 || (p.z - 20.0).abs() < 1e-4, "hole {hole}, {r}: {p}");
            }
            // The rims only: no line up the wall.
            assert!(look.outline.iter().all(|[a, b]| (a.z - b.z).abs() < 1e-4), "hole {hole}");
        }
    }

    /// A plate with a hole at x = -15 and a rod standing on it at 15, both `d` wide; the hole's wall, the rod's and the
    /// plate's top, which touches both, moved by an Offset Face step.
    fn opened_plate(d: i32) -> (Workspace, usize) {
        offset_on(|s| {
            let plate = json!({"kind": "box", "at": [0, 0, 0], "length": 60, "width": 30, "height": 10});
            let rod = json!({"kind": "cylinder", "at": [15, 0, 0], "diameter": d, "height": 20, "result": "union"});
            let hole = json!({"kind": "cylinder", "at": [-15, 0, 0], "diameter": d, "height": 10, "result": "subtract"});
            for p in [plate, rod, hole] {
                s.execute("primitive", &p).unwrap();
            }
            let b = &s.doc.bodies[0];
            let plane = |f| s.kernel.face_plane(&b.shape, f).unwrap();
            let moved = |f: &u32| plane(*f).is_none_or(|p| p.normal.z > 0.99 && (p.origin.z - 10.0).abs() < 1e-6);
            let faces: Vec<u32> = (0..s.kernel.face_count(&b.shape).unwrap()).filter(moved).collect();
            assert_eq!(faces.len(), 3);
            json!({"body": b.id.0, "faces": faces, "distance": 1})
        })
    }

    /// The lines around each of these faces, one face after the other, with the two faces beside each.
    fn lines_around(m: &shapecraft_kernel::Mesh, faces: &[u32]) -> Vec<([glam::DVec3; 2], [u32; 2])> {
        let at = |p: &[f32; 3]| glam::Vec3::from(*p).as_dvec3();
        let around = |face: &u32| {
            let own: Vec<_> = m.edges.iter().zip(&m.edge_faces).filter(|(_, f)| f.contains(face)).collect();
            own.into_iter().flat_map(|(l, f)| l.windows(2).map(|w| ([at(&w[0]), at(&w[1])], *f)))
        };
        faces.iter().flat_map(around).collect()
    }

    /// As text, in one order whatever theirs is.
    fn sorted<T: std::fmt::Debug>(all: impl IntoIterator<Item = T>) -> Vec<String> {
        let mut all: Vec<String> = all.into_iter().map(|x| format!("{x:?}")).collect();
        all.sort();
        all
    }

    #[test]
    fn faces_that_touch_are_each_teal_once_with_all_their_lines() {
        use crate::workspace::viewport::scene::ALIGN_TINT;
        let (mut ws, _) = opened_plate(10);
        offset_face::edit(&mut ws, OffsetField::Faces);
        let (m, faces) = (before(&ws).doc.bodies[0].mesh.clone(), offset_tool(&ws).faces);
        let own = super::super::history::triangles(&m).filter(|(k, _)| faces.contains(&m.triangle_faces[*k])).map(|(_, t)| t);
        assert_eq!(sorted(teal(&ws, false)), sorted(own));
        let line = |o| match o {
            shapecraft_render::Overlay::Line { a, b, color, width } if color == ALIGN_TINT.with_alpha(255) => Some(([a, b], width)),
            _ => None,
        };
        let lines = lines_around(&m, &faces).into_iter().map(|(l, _)| (l, 1.0_f32));
        assert_eq!(sorted(ws.overlays().into_iter().filter_map(line)), sorted(lines));
    }

    #[test]
    fn each_old_edge_knows_the_ways_its_two_sides_look() {
        // Also around a wide wall, whose triangles meet its rim at other points than the line has.
        for d in [10, 24] {
            let (mut ws, step) = opened_plate(d);
            let look = step_look_of(&mut ws, step, false);
            let b = &before(&ws).doc.bodies[0];
            let lines = lines_around(&b.mesh, &offset_tool(&ws).faces);
            assert_eq!(sorted(&look.outline), sorted(lines.iter().map(|(l, _)| l)));
            assert_eq!(look.beside.len(), look.outline.len());
            // (A face's own way there: a flat one's normal, a wall's away from its middle, or toward it in the hole.)
            let way = |face, p: glam::DVec3| {
                if let Some(plane) = ws.session.kernel.face_plane(&b.shape, face).unwrap() {
                    return plane.normal;
                }
                let side = p.x.signum();
                (p - glam::DVec3::new(15.0 * side, 0.0, p.z)).normalize() * side
            };
            for ([a, b], sides) in look.outline.iter().zip(&look.beside) {
                let middle = (*a + *b) / 2.0;
                let agree = |f: [u32; 2]| f.iter().zip(sides).all(|(f, n)| n.normalize_or_zero().dot(way(*f, middle)) > 0.99);
                assert!(lines.iter().any(|(l, f)| l == &[*a, *b] && agree(*f)), "{d} wide: {a} {b} {sides:?}");
            }
        }
    }

    /// The body from before a step hides the far side of its own old face, as it did then.
    #[test]
    fn an_old_walls_far_edge_is_hidden_by_the_old_body() {
        for hole in [false, true] {
            let (mut ws, step) = opened_round(hole, Some("diameter"), json!(if hole { 8.0 } else { 12.0 }));
            let look = step_look_of(&mut ws, step, false);
            assert!(look.beside.len() == look.outline.len() && look.beside.iter().flatten().all(|n| n.length() > 0.0), "hole {hole}");
            for ortho in [0.0, 1.0] {
                // From the front and above.
                (ws.camera.yaw, ws.camera.pitch, ws.camera.ortho) = (0.0, 0.6, ortho);
                let lines: Vec<glam::DVec3> = ws
                    .overlays()
                    .into_iter()
                    .filter_map(|o| match o {
                        shapecraft_render::Overlay::Line { a, b, color, .. } if color == shapecraft_render::Rgba::hex(0) => {
                            Some((a + b) / 2.0)
                        }
                        _ => None,
                    })
                    .collect();
                let on = |z: f64, side: f64| lines.iter().any(|p| (p.z - z).abs() < 1e-4 && p.y * side > 3.0);
                assert!(on(20.0, 1.0) && on(20.0, -1.0), "hole {hole}, ortho {ortho}: all of the upper rim");
                // A rod's wall is seen from outside, a hole's from inside.
                let seen = if hole { 1.0 } else { -1.0 };
                assert!(on(0.0, seen) && !on(0.0, -seen), "hole {hole}, ortho {ortho}: half of the lower rim");
            }
        }
    }

    #[test]
    fn an_offset_of_several_bodies_is_green_on_all() {
        let (mut ws, step) = opened_offset_of(|s| {
            let cylinder = &s.doc.bodies[1];
            let top = (0..3).find(|&f| s.kernel.face_plane(&cylinder.shape, f).unwrap().is_some_and(|p| p.normal.z > 0.99)).unwrap();
            json!({"body": s.doc.bodies[0].id.0, "faces": [flat(s, glam::DVec3::Z)],
                "more": [{"body": cylinder.id.0, "faces": [top]}], "distance": 2})
        });
        let look = step_look_of(&mut ws, step, false);
        let (lo, hi) = span(look.made.iter().flatten());
        assert!(lo.x < 20.0 && hi.x > 40.0 && (hi.z - 22.0).abs() < 1e-4, "both bodies: {lo} {hi}");
        let outline = || look.outline.iter().flatten();
        assert!(outline().any(|p| p.x < 20.0) && outline().any(|p| p.x > 40.0));
        assert!(outline().all(|p| (p.z - 20.0).abs() < 1e-4));
    }

    #[test]
    fn a_later_step_stays_out_of_the_offsets_look() {
        let (mut ws, step) = opened_offset(false);
        let corner = glam::DVec3::new(20.0, 0.0, 22.0);
        let body = ws.session.doc.bodies[0].id;
        let m = &ws.session.doc.bodies[0].mesh;
        let on_edge = |p: &[f32; 3]| (p[0] - 20.0).abs() < 1e-4 && (p[2] - 22.0).abs() < 1e-4;
        let edge = *m.edges.iter().zip(&m.edge_ids).find(|(l, _)| l.iter().all(on_edge)).unwrap().1;
        ws.session.execute("fillet", &json!({"body": body.0, "edges": [edge], "radius": 1})).unwrap();
        ws.session.selection.clear();
        let now = &ws.session.doc.bodies[0].mesh;
        assert!(now.positions.iter().all(|p| glam::Vec3::from(*p).as_dvec3().distance(corner) > 1e-3), "filleted away");
        let look = step_look_of(&mut ws, step, true);
        let (lo, hi) = span(look.made.iter().flatten());
        assert!(lo.z.abs() < 1e-4 && (hi.z - 22.0).abs() < 1e-4, "the whole body: {lo} {hi}");
        assert!(look.made.iter().flatten().any(|p| p.distance(corner) < 1e-3), "as the offset left it");
    }

    #[test]
    fn a_pulled_offset_step_stays_green_with_its_old_face_in_place() {
        let (mut ws, step) = opened_offset(false);
        ws.show_history = true;
        let t = offset_tool(&ws);
        ws.tool = Tool::OffsetFace(super::super::tools::OffsetFaceTool { distance: 5.0, dragging: Some((pos2(0.0, 0.0), 2.0)), ..t });
        settle(&mut ws);
        let (shown, look) = ws.shown_look().unwrap();
        assert_eq!(shown, step);
        let (lo, hi) = span(look.made.iter().flatten());
        assert!(lo.z.abs() < 1e-4 && (hi.z - 25.0).abs() < 1e-4, "the pull shows: {lo} {hi}");
        assert!(look.outline.iter().flatten().all(|p| (p.z - 20.0).abs() < 1e-4) && !look.outline.is_empty());
    }

    #[test]
    fn an_offset_step_of_a_project_just_opened_gets_its_look() {
        let (ws, step) = opened_offset(false);
        let opened = shapecraft_engine::Session::with_document(ws.session.kernel.clone(), ws.session.doc.clone(), None);
        let mut ws = Workspace::new(opened, crate::settings::Settings::default());
        ws.show_history = true;
        ws.history.open = Some(step);
        let ctx = egui::Context::default();
        let until = std::time::Instant::now() + std::time::Duration::from_secs(30);
        // (As each frame does it: the open step's own model comes first, then its look.)
        while ws.shown_look().is_none_or(|(_, l)| l.made.is_empty()) && std::time::Instant::now() < until {
            ws.refresh_step_look(&ctx);
            step_tool(&mut ws);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(matches!(ws.tool, Tool::OffsetFace(_)), "its arrow is up too");
        let (_, look) = ws.shown_look().unwrap();
        let (lo, hi) = span(look.made.iter().flatten());
        assert!(lo.z.abs() < 1e-4 && (hi.z - 22.0).abs() < 1e-4, "the whole body: {lo} {hi}");
        assert!(look.outline.iter().flatten().all(|p| (p.z - 20.0).abs() < 1e-4) && !look.outline.is_empty());
    }

    #[test]
    fn an_opened_offset_face_step_has_its_arrow() {
        for (total, shown) in [(false, 2.0), (true, 22.0)] {
            let (ws, step) = opened_offset(total);
            let t = offset_tool(&ws);
            assert_eq!((t.kind() == super::super::tools::OffsetKind::Total, t.step.map(|(i, _)| i)), (total, Some(step)));
            assert!((t.distance - 2.0).abs() < 1e-9 && (offset_shown(&ws) - shown).abs() < 1e-9);
            assert!((t.anchor.z - 20.0).abs() < 1e-6, "on the face before the step: {}", t.anchor);
        }
    }

    #[test]
    fn a_pulled_offset_step_previews_and_changes_on_release() {
        for total in [false, true] {
            let (mut ws, step) = opened_offset(total);
            let steps = ws.session.all_steps().len();
            let reads = |d: f64| if total { 20.0 + d } else { d };
            for d in [5.0, 0.0, 4.0] {
                let t = offset_tool(&ws);
                ws.tool =
                    Tool::OffsetFace(super::super::tools::OffsetFaceTool { distance: d, dragging: Some((egui::pos2(0.0, 0.0), 2.0)), ..t });
                step_tool(&mut ws);
                settle(&mut ws);
                assert!((f64::from(top(&ws.shown_doc())) - 20.0 - d).abs() < 1e-4, "held at {d}: {}", top(&ws.shown_doc()));
                assert_eq!(card_value(&ws, step, "distance"), Some(reads(d)));
                assert_eq!(step_param(&ws, step, "distance"), Some(reads(2.0)), "nothing changes while held");
            }
            pull_offset(&mut ws, 4.0);
            assert_eq!((step_param(&ws, step, "distance"), ws.session.all_steps().len()), (Some(reads(4.0)), steps));
            assert!(ws.tool.opened_step().is_some(), "the arrow stays");
            pull_offset(&mut ws, 0.0);
            assert_eq!((step_param(&ws, step, "distance"), ws.session.all_steps().len()), (Some(reads(0.0)), steps), "0 keeps the step");
        }
    }

    #[test]
    fn done_keeps_a_pulled_offset_and_cancel_takes_it_back() {
        for (how, kept) in [("done", 5.0), ("return", 5.0), ("cancel", 2.0), ("escape", 2.0)] {
            for total in [false, true] {
                let (mut ws, step) = opened_offset(total);
                assert!(ws.done_ready());
                pull_offset(&mut ws, 5.0);
                match how {
                    "done" => ws.press_done(),
                    "return" => ws.key(egui::Key::Enter, egui::Modifiers::NONE),
                    "cancel" => ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel),
                    _ => ws.escape(),
                }
                let reads = if total { 20.0 + kept } else { kept };
                assert_eq!((step_param(&ws, step, "distance"), ws.history.open), (Some(reads), None), "{how}");
            }
        }
    }

    #[test]
    fn switching_an_offset_steps_type_keeps_the_shape() {
        for by_card in [false, true] {
            let (mut ws, step) = opened_offset(true);
            let steps = ws.session.all_steps().len();
            for (total, reads) in [(false, 2.0), (true, 22.0), (true, 22.0)] {
                let (depth, same) = (ws.session.undo_depth(), offset_tool(&ws).total == total);
                if by_card {
                    apply(&mut ws, Source::Step(step), "distance_type", json!(if total { "total" } else { "offset" }));
                } else {
                    super::super::offset_face::set_kind(&mut ws, if total { OffsetKind::Total } else { OffsetKind::Offset });
                }
                step_tool(&mut ws);
                assert_eq!((step_param(&ws, step, "distance"), offset_shown(&ws)), (Some(reads), reads));
                assert_eq!(step_params(&ws, step).get("opposite").is_some(), total);
                assert!((top(&ws.session.doc) - 22.0).abs() < 1e-4);
                assert_eq!((ws.session.all_steps().len(), ws.session.undo_depth()), (steps, depth + usize::from(!same)));
            }
        }
    }

    #[test]
    fn the_cards_distance_moves_the_offset_arrow() {
        for total in [false, true] {
            let (mut ws, step) = opened_offset(total);
            let base = if total { 20.0 } else { 0.0 };
            for (typed, kept) in [(3.0, 3.0), (-500.0, 3.0)] {
                apply(&mut ws, Source::Step(step), "distance", json!(base + typed));
                step_tool(&mut ws);
                assert_eq!((offset_tool(&ws).distance, step_param(&ws, step, "distance")), (kept, Some(base + kept)), "{typed}");
            }
            let was = step_param(&ws, step, "distance");
            pull_offset(&mut ws, -500.0);
            assert_eq!((offset_tool(&ws).distance, step_param(&ws, step, "distance")), (3.0, was), "a pull it can't take goes back");
        }
    }

    #[test]
    fn a_number_typed_on_an_offset_step_sets_what_is_shown() {
        for (total, offset) in [(true, 5.0), (false, 25.0)] {
            let (mut ws, step) = opened_offset(total);
            let steps = ws.session.all_steps().len();
            ws.numeric = Some("25".into());
            ws.commit_tool();
            step_tool(&mut ws);
            assert_eq!((step_param(&ws, step, "distance"), offset_tool(&ws).distance), (Some(25.0), offset));
            assert_eq!(ws.session.all_steps().len(), steps);
        }
    }

    #[test]
    fn an_offset_steps_expression_stays_until_a_pull() {
        for (total, text) in [(false, "1 + 1"), (true, "h + 2")] {
            let (mut ws, step) = opened_offset(total);
            apply(&mut ws, Source::Step(step), "distance", json!(text));
            step_tool(&mut ws);
            assert_eq!(offset_tool(&ws).distance, 2.0);
            let depth = ws.session.undo_depth();
            ws.commit_tool();
            assert_eq!((step_params(&ws, step)["distance"].as_str(), ws.session.undo_depth()), (Some(text), depth));
            pull_offset(&mut ws, 5.0);
            assert_eq!(step_param(&ws, step, "distance"), Some(if total { 25.0 } else { 5.0 }));
        }
    }

    #[test]
    fn an_offset_arrow_follows_an_earlier_step() {
        for (total, distance) in [(true, 7.0), (false, 2.0)] {
            let (mut ws, _) = opened_offset(total);
            ws.run("set_variable", json!({"name": "h", "value": "15"})).unwrap();
            step_tool(&mut ws);
            let t = offset_tool(&ws);
            assert!((t.thickness.unwrap() - 15.0).abs() < 1e-6 && (t.distance - distance).abs() < 1e-6, "{t:?}");
            assert!((t.anchor.z - 15.0).abs() < 1e-6);
        }
    }

    #[test]
    fn cancel_on_an_offset_step_goes_back_past_an_undo() {
        let (mut ws, step) = opened_offset(false);
        for d in [5.0, 6.0] {
            pull_offset(&mut ws, d);
        }
        ws.run("undo", json!({})).unwrap();
        step_tool(&mut ws);
        assert_eq!(offset_tool(&ws).distance, 5.0, "undo takes the arrow back");
        ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel);
        assert_eq!(step_param(&ws, step, "distance"), Some(2.0));
    }

    #[test]
    fn an_offset_arrow_follows_the_steps_faces() {
        let (mut ws, step) = opened_offset(false);
        let mut base = ws.session.fork();
        base.doc = ws.session.model_before_rebuilt(step).unwrap();
        let side = flat(&base, glam::DVec3::X);
        ws.run("edit_step", json!({"step": step, "params": {"faces": [side]}})).unwrap();
        step_tool(&mut ws);
        assert_eq!((offset_tool(&ws).faces, offset_tool(&ws).dir.x.round()), (vec![side], 1.0));
        ws.run("undo", json!({})).unwrap();
        step_tool(&mut ws);
        assert_eq!(offset_tool(&ws).dir.z.round(), 1.0);
    }

    /// A 20 mm box (its height the variable `h`), a plane made with these parameters and a later one 5 mm from it; the
    /// first plane's step opened.
    fn opened_plane(from: impl Fn(&shapecraft_engine::Session) -> Value, distance: Value) -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Offset plane step");
        s.execute("set_variable", &json!({"name": "h", "value": "20"})).unwrap();
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": "h", "result": "new"})).unwrap();
        s.active_sketch = None;
        let from = from(&s);
        s.execute("offset_plane", &json!({"from": from, "distance": distance})).unwrap();
        let step = s.all_steps().len() - 1;
        s.execute("offset_plane", &json!({"from": {"plane": s.doc.planes[0].id.0}, "distance": 5})).unwrap();
        s.selection.clear();
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        (ws, step)
    }

    fn on_top(s: &shapecraft_engine::Session) -> Value {
        json!({"body": s.doc.bodies[0].id.0, "face": flat(s, glam::DVec3::Z)})
    }

    fn plane_tool(ws: &Workspace) -> super::super::tools::OffsetPlaneTool {
        let Tool::OffsetPlane(t) = &ws.tool else { panic!("no offset plane tool: {:?}", ws.tool) };
        t.clone()
    }

    /// The plane's arrow pulled to `d` and let go.
    fn pull_plane(ws: &mut Workspace, d: f64) {
        ws.tool = Tool::OffsetPlane(super::super::tools::OffsetPlaneTool { distance: d, dragging: None, ..plane_tool(ws) });
        ws.commit_tool();
        step_tool(ws);
    }

    fn plane_z(d: &shapecraft_doc::Document, k: usize) -> f64 {
        d.planes[k].plane.origin.z
    }

    #[test]
    fn an_opened_offset_plane_step_has_its_arrow() {
        let sketch = |s: &shapecraft_engine::Session| json!({"sketch": s.doc.sketches[0].id.0});
        for ((ws, step), start) in [
            (opened_plane(on_top, json!(10)), 20.0),
            (opened_plane(|_| json!("xy"), json!(10)), 0.0),
            (opened_plane(sketch, json!(10)), 0.0),
        ] {
            let t = plane_tool(&ws);
            assert_eq!((t.step.map(|(i, _)| i), t.distance), (Some(step), 10.0));
            assert!((t.anchor.z - start).abs() < 1e-6 && t.dir.z > 0.999, "{t:?}");
            assert_eq!(t.made.map(|p| p.id), Some(ws.session.doc.planes[0].id));
        }
    }

    #[test]
    fn an_offset_plane_step_opens_from_another_plane() {
        let (mut ws, step) = opened_plane(on_top, json!(10));
        ws.open_history_step(step + 1);
        step_tool(&mut ws);
        step_tool(&mut ws);
        let t = plane_tool(&ws);
        assert!((t.anchor.z - 30.0).abs() < 1e-6 && t.distance == 5.0, "{t:?}");
        assert_eq!(t.made.map(|p| p.id), Some(ws.session.doc.planes[1].id));
    }

    #[test]
    fn an_offset_plane_that_is_the_first_step_opens() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Offset plane step");
        s.execute("offset_plane", &json!({"from": "xz", "distance": -4})).unwrap();
        s.selection.clear();
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(0);
        step_tool(&mut ws);
        let t = plane_tool(&ws);
        assert_eq!((t.distance, t.made.as_ref().map(|p| p.id)), (-4.0, Some(ws.session.doc.planes[0].id)));
        assert!(t.anchor.length() < 1e-6, "{t:?}");
    }

    #[test]
    fn an_offset_plane_step_opens_in_a_project_just_opened() {
        let (ws, step) = opened_plane(on_top, json!(10));
        for i in [step, step + 1] {
            let opened = shapecraft_engine::Session::with_document(ws.session.kernel.clone(), ws.session.doc.clone(), None);
            let mut again = Workspace::new(opened, crate::settings::Settings::default());
            again.open_history_step(i);
            step_tool(&mut again);
            assert_eq!(plane_tool(&again).made.map(|p| p.id), Some(ws.session.doc.planes[i - step].id));
        }
    }

    #[test]
    fn a_pulled_offset_plane_step_previews_and_changes_on_release() {
        let (mut ws, step) = opened_plane(on_top, json!(10));
        let counts = |ws: &Workspace| (ws.session.all_steps().len(), ws.session.doc.planes.len());
        let was = counts(&ws);
        for d in [15.0, 0.0, -5.0] {
            ws.tool = Tool::OffsetPlane(super::super::tools::OffsetPlaneTool {
                distance: d,
                dragging: Some((egui::pos2(0.0, 0.0), 10.0)),
                ..plane_tool(&ws)
            });
            step_tool(&mut ws);
            settle(&mut ws);
            let shown = ws.shown_doc();
            assert!((plane_z(&shown, 0) - 20.0 - d).abs() < 1e-6 && (plane_z(&shown, 1) - 25.0 - d).abs() < 1e-6, "held at {d}");
            assert_eq!(step_param(&ws, step, "distance"), Some(10.0), "nothing changes while held");
        }
        pull_plane(&mut ws, 15.0);
        assert_eq!((step_param(&ws, step, "distance"), counts(&ws)), (Some(15.0), was));
        assert!((plane_z(&ws.session.doc, 1) - 40.0).abs() < 1e-6);
        assert!(ws.tool.opened_step().is_some(), "the arrow stays");
    }

    #[test]
    fn done_keeps_a_pulled_offset_plane_and_cancel_takes_it_back() {
        for (how, kept) in [("done", 15.0), ("return", 15.0), ("cancel", 10.0), ("escape", 10.0)] {
            let (mut ws, step) = opened_plane(on_top, json!(10));
            assert!(ws.done_ready());
            pull_plane(&mut ws, 15.0);
            match how {
                "done" => ws.press_done(),
                "return" => ws.key(egui::Key::Enter, egui::Modifiers::NONE),
                "cancel" => ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel),
                _ => ws.escape(),
            }
            assert_eq!((step_param(&ws, step, "distance"), ws.history.open), (Some(kept), None), "{how}");
            assert!(matches!(ws.tool, Tool::Idle));
            // Opened again: Cancel leaves what was kept before.
            step_tool(&mut ws);
            ws.open_history_step(step);
            step_tool(&mut ws);
            pull_plane(&mut ws, 18.0);
            ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel);
            assert_eq!(step_param(&ws, step, "distance"), Some(kept), "{how}");
        }
        assert!(opened_plane(on_top, json!(0)).0.done_ready(), "also at 0");
    }

    #[test]
    fn the_cards_distance_moves_the_offset_plane_arrow() {
        let (mut ws, step) = opened_plane(on_top, json!(10));
        for asked in [json!(12), json!(2e6)] {
            apply(&mut ws, Source::Step(step), "distance", asked);
            step_tool(&mut ws);
            assert_eq!((plane_tool(&ws).distance, step_param(&ws, step, "distance")), (12.0, Some(12.0)));
        }
        pull_plane(&mut ws, 2e6);
        assert_eq!((plane_tool(&ws).distance, step_param(&ws, step, "distance")), (12.0, Some(12.0)), "a pull it can't take goes back");
    }

    #[test]
    fn a_number_typed_on_an_offset_plane_step_changes_it() {
        let (mut ws, step) = opened_plane(on_top, json!(10));
        let steps = ws.session.all_steps().len();
        ws.numeric = Some("25".into());
        ws.commit_tool();
        step_tool(&mut ws);
        assert_eq!((step_param(&ws, step, "distance"), plane_tool(&ws).distance), (Some(25.0), 25.0));
        assert_eq!(ws.session.all_steps().len(), steps);
    }

    #[test]
    fn an_offset_plane_steps_expression_stays_until_a_pull() {
        let (mut ws, step) = opened_plane(on_top, json!("h / 2"));
        assert_eq!(plane_tool(&ws).distance, 10.0);
        let depth = ws.session.undo_depth();
        ws.commit_tool();
        assert_eq!((step_params(&ws, step)["distance"].as_str(), ws.session.undo_depth()), (Some("h / 2"), depth));
        pull_plane(&mut ws, 5.0);
        assert_eq!(step_param(&ws, step, "distance"), Some(5.0));
    }

    #[test]
    fn an_offset_plane_arrow_follows_an_earlier_step() {
        let (mut ws, step) = opened_plane(on_top, json!(10));
        ws.run("set_variable", json!({"name": "h", "value": "15"})).unwrap();
        step_tool(&mut ws);
        assert!((plane_tool(&ws).anchor.z - 15.0).abs() < 1e-6 && plane_tool(&ws).distance == 10.0);
        pull_plane(&mut ws, 12.0);
        ws.run("undo", json!({})).unwrap();
        step_tool(&mut ws);
        assert_eq!(plane_tool(&ws).distance, 10.0, "undo takes the arrow back");
        ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel);
        assert_eq!(step_param(&ws, step, "distance"), Some(10.0));
        assert!((plane_z(&ws.session.doc, 0) - 30.0).abs() < 1e-6, "h is 20 again");
    }

    #[test]
    fn an_offset_plane_steps_card_has_plane_offset_and_size() {
        for (ws, step) in [opened_plane(on_top, json!(10)), opened_plane(|_| json!("xy"), json!(10))] {
            assert_eq!(labels(&ws, step).1, ["Plane", "Offset", "Size"]);
            let (_, rows, _) = step_rows(&ws, step).unwrap();
            assert!(matches!(rows[0], Row::Picks("Plane", "face", 1)));
            assert_eq!(card_value(&ws, step, "size"), Some(ws.session.doc.planes[0].size));
        }
    }

    #[test]
    fn a_size_on_the_card_resizes_the_plane_where_it_is() {
        let (mut ws, step) = opened_plane(on_top, json!(10));
        let (was, tool, steps) = (ws.session.doc.planes[0].plane, plane_tool(&ws), ws.session.all_steps().len());
        for asked in [json!(8), json!(0.5), json!(2e6)] {
            apply(&mut ws, Source::Step(step), "size", asked);
            step_tool(&mut ws);
            assert_eq!((step_param(&ws, step, "size"), card_value(&ws, step, "size")), (Some(8.0), Some(8.0)));
            let (plane, t) = (&ws.session.doc.planes[0], plane_tool(&ws));
            assert_eq!((plane.size, plane.plane.origin, plane.plane.x), (8.0, was.origin, was.x));
            assert_eq!((t.anchor, t.distance, ws.session.all_steps().len()), (tool.anchor, tool.distance, steps));
        }
        ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel);
        assert!(step_params(&ws, step).get("size").is_none());
    }

    #[test]
    fn an_automatic_size_stays_automatic() {
        let (mut ws, step) = opened_plane(on_top, json!(10));
        pull_plane(&mut ws, 15.0);
        ws.press_done();
        assert!(step_params(&ws, step).get("size").is_none());
    }

    #[test]
    fn the_card_follows_a_held_offset_plane_arrow() {
        let (mut ws, step) = opened_plane(on_top, json!("h / 2"));
        let offset = |ws: &Workspace| step_rows(ws, step).unwrap().1.into_iter().nth(1);
        assert!(matches!(offset(&ws), Some(Row::Number("Offset", "distance", _, 10.0, Some(e))) if e == "h / 2"));
        ws.tool = Tool::OffsetPlane(super::super::tools::OffsetPlaneTool {
            distance: 15.0,
            dragging: Some((egui::pos2(0.0, 0.0), 10.0)),
            ..plane_tool(&ws)
        });
        assert!(matches!(offset(&ws), Some(Row::Number("Offset", "distance", _, 15.0, None))));
    }

    #[test]
    fn other_planes_keep_their_reference_row() {
        let slots = step_picks::slots("plane_parallel_face");
        assert_eq!((slots[0].label, slots[0].noun), ("Reference", "item"));
        assert_eq!(nothing_picked(step_picks::slots("offset_plane")[0].label), "Select a face or a plane...");
    }

    #[test]
    fn the_planes_x_keeps_the_cards_numbers() {
        for size in [None, Some(8.0)] {
            let (mut ws, step) = opened_plane(on_top, json!("h / 2"));
            if let Some(v) = size {
                apply(&mut ws, Source::Step(step), "size", json!(v));
                step_tool(&mut ws);
            }
            let was = card_value(&ws, step, "size");
            assert!(was.is_some());
            plane_let_go(&mut ws, step);
            step_tool(&mut ws);
            let (_, rows, _) = step_rows(&ws, step).unwrap();
            assert!(matches!(rows[0], Row::Picks("Plane", "face", 0)));
            assert_eq!((card_value(&ws, step, "distance"), card_value(&ws, step, "size")), (Some(10.0), was));
            assert!(ws.session.all_steps()[step..].iter().all(|h| h.error.is_some()), "it and the later plane fail");
            assert!(step_error(&ws, step).is_some());
        }
    }

    #[test]
    fn numbers_wait_while_nothing_is_picked() {
        let (mut ws, step) = opened_plane(on_top, json!(10));
        assert!(ws.tool.takes_numbers());
        plane_let_go(&mut ws, step);
        step_tool(&mut ws);
        apply(&mut ws, Source::Step(step), "distance", json!(12));
        step_tool(&mut ws);
        assert_eq!((card_value(&ws, step, "distance"), step_param(&ws, step, "distance")), (Some(10.0), Some(10.0)));
        assert!(!ws.tool.takes_numbers());
        let t = plane_tool(&ws);
        assert!(t.editing && !t.has_start(), "{t:?}");
    }

    /// A box and a cylinder beside it, Offset Face run with these parameters and its step opened.
    fn opened_offset_of(params: impl Fn(&shapecraft_engine::Session) -> Value) -> (Workspace, usize) {
        offset_on(|s| {
            s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
            s.execute("primitive", &json!({"kind": "cylinder", "at": [60, 0, 0], "diameter": 20, "height": 20})).unwrap();
            params(s)
        })
    }

    fn wall(s: &shapecraft_engine::Session) -> u32 {
        (0..3).find(|&f| s.kernel.face_plane(&s.doc.bodies[1].shape, f).unwrap().is_none()).unwrap()
    }

    #[test]
    fn offset_steps_with_one_way_to_measure_show_no_type() {
        let ids = |s: &shapecraft_engine::Session| (s.doc.bodies[0].id.0, s.doc.bodies[1].id.0);
        let two =
            opened_offset_of(|s| json!({"body": ids(s).0, "faces": [flat(s, glam::DVec3::Z), flat(s, glam::DVec3::X)], "distance": 2}));
        let bodies = opened_offset_of(
            |s| json!({"body": ids(s).0, "faces": [flat(s, glam::DVec3::X)], "more": [{"body": ids(s).1, "faces": [wall(s)]}], "distance": 2}),
        );
        for (mut ws, step) in [two, bodies] {
            assert_eq!(labels(&ws, step).1, ["Face", "Offset Distance"]);
            let volumes = |ws: &Workspace| -> Vec<f64> {
                ws.session.doc.bodies.iter().map(|b| ws.session.kernel.mass_props(&b.shape).unwrap().volume).collect()
            };
            let several = !offset_tool(&ws).more.is_empty();
            let was = volumes(&ws);
            pull_offset(&mut ws, 4.0);
            assert_eq!(step_param(&ws, step, "distance"), Some(4.0));
            let grown = was.iter().zip(volumes(&ws)).filter(|(a, b)| *b > **a + 1.0).count();
            assert_eq!(grown, if several { 2 } else { 1 });
        }
    }

    /// A 10 mm rod, or a 20 mm block with a 10 mm hole through it (the circle's size is step 0's), its round wall
    /// offset with this type and distance, and the step opened.
    fn opened_round(hole: bool, kind: Option<&str>, distance: Value) -> (Workspace, usize) {
        offset_on(|s| {
            s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 10, "height": 20})).unwrap();
            if hole {
                let rod = s.doc.bodies[0].id.0;
                s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
                let block = s.doc.bodies.iter().find(|b| b.id.0 != rod).unwrap().id.0;
                s.execute("subtract", &json!({"target": block, "tools": [rod]})).unwrap();
            }
            let mut p = json!({"body": s.doc.bodies[0].id.0, "faces": its_wall(s), "distance": distance.clone()});
            if let Some(kind) = kind {
                p["distance_type"] = json!(kind);
            }
            p
        })
    }

    /// The radius of the first body's round wall.
    fn wall_radius(doc: &shapecraft_doc::Document, ws: &Workspace) -> f64 {
        let mut s = ws.session.fork();
        s.doc = doc.clone();
        let b = &s.doc.bodies[0];
        let r = (0..s.kernel.face_count(&b.shape).unwrap()).find_map(|f| s.face_radius(b.id, f)).unwrap();
        (r * 1e4).round() / 1e4
    }

    #[test]
    fn a_round_faces_step_opens_with_its_type() {
        for hole in [false, true] {
            // Pulled out of the part: a rod grows, a hole shrinks.
            let r = if hole { 4.0 } else { 6.0 };
            for (kind, row, reads) in [
                (Some("diameter"), "Diameter", 2.0 * r),
                (Some("radius"), "Radius", r),
                (Some("offset"), "Offset Distance", 1.0),
                (None, "Offset Distance", 1.0),
            ] {
                let (ws, step) = opened_round(hole, kind, json!(reads));
                assert_eq!(wall_radius(&ws.session.doc, &ws), r);
                assert_eq!(labels(&ws, step).1, ["Face", "Distance Type", row], "hole {hole}, {kind:?}");
                assert_eq!(card_value(&ws, step, "distance"), Some(reads));
                let t = offset_tool(&ws);
                assert!((offset_shown(&ws) - reads).abs() < 1e-6 && (t.distance - 1.0).abs() < 1e-6, "{t:?}");
                // On the wall as it was before the step, halfway up, looking out of the part.
                assert!((t.anchor.truncate().length() - 5.0).abs() < 1e-6 && (t.anchor.z - 10.0).abs() < 1e-4, "{}", t.anchor);
                assert_eq!(t.dir.dot(t.anchor.with_z(0.0)) < 0.0, hole);
            }
        }
    }

    #[test]
    fn switching_a_round_steps_type_keeps_the_shape() {
        for hole in [false, true] {
            let r = if hole { 4.0 } else { 6.0 };
            let (mut ws, step) = opened_round(hole, None, json!(1));
            let steps = ws.session.all_steps().len();
            for (kind, reads) in [("diameter", 2.0 * r), ("radius", r), ("radius", r), ("offset", 1.0), ("diameter", 2.0 * r)] {
                let same = step_params(&ws, step).get("distance_type").and_then(Value::as_str) == Some(kind);
                let depth = ws.session.undo_depth();
                apply(&mut ws, Source::Step(step), "distance_type", json!(kind));
                step_tool(&mut ws);
                assert_eq!(step_params(&ws, step)["distance_type"], json!(kind));
                assert!((step_param(&ws, step, "distance").unwrap() - reads).abs() < 1e-6 && (offset_shown(&ws) - reads).abs() < 1e-6);
                assert_eq!(wall_radius(&ws.session.doc, &ws), r);
                assert_eq!((ws.session.all_steps().len(), ws.session.undo_depth()), (steps, depth + usize::from(!same)));
            }
        }
    }

    #[test]
    fn a_pulled_diameter_step_previews_and_changes_on_release() {
        for hole in [false, true] {
            let after = |d: f64| if hole { 5.0 - d } else { 5.0 + d };
            let (mut ws, step) = opened_round(hole, Some("diameter"), json!(2.0 * after(1.0)));
            for d in [2.0, 0.0, 3.0] {
                let t = offset_tool(&ws);
                ws.tool =
                    Tool::OffsetFace(super::super::tools::OffsetFaceTool { distance: d, dragging: Some((egui::pos2(0.0, 0.0), 1.0)), ..t });
                step_tool(&mut ws);
                settle(&mut ws);
                assert_eq!(wall_radius(&ws.shown_doc(), &ws), after(d), "held at {d}");
                assert!((card_value(&ws, step, "distance").unwrap() - 2.0 * after(d)).abs() < 1e-6);
            }
            pull_offset(&mut ws, 3.0);
            assert!((step_param(&ws, step, "distance").unwrap() - 2.0 * after(3.0)).abs() < 1e-6);
            assert_eq!(wall_radius(&ws.session.doc, &ws), after(3.0));
            // One it can't take goes back.
            pull_offset(&mut ws, if hole { 6.0 } else { -6.0 });
            assert!((offset_tool(&ws).distance - 3.0).abs() < 1e-6);
            assert_eq!(wall_radius(&ws.session.doc, &ws), after(3.0));
        }
    }

    #[test]
    fn a_number_typed_on_a_round_step_is_its_size() {
        for (kind, r) in [("diameter", 4.0), ("radius", 8.0)] {
            let (mut ws, step) = opened_round(false, Some(kind), json!(12));
            ws.numeric = Some("8".into());
            ws.commit_tool();
            step_tool(&mut ws);
            assert_eq!((step_param(&ws, step, "distance"), wall_radius(&ws.session.doc, &ws)), (Some(8.0), r));
            // What is typed in the card stays as typed until a pull.
            apply(&mut ws, Source::Step(step), "distance", json!("4 + 3"));
            step_tool(&mut ws);
            ws.commit_tool();
            assert_eq!(step_params(&ws, step)["distance"], json!("4 + 3"));
            assert!((offset_shown(&ws) - 7.0).abs() < 1e-6);
        }
    }

    #[test]
    fn a_diameter_step_keeps_its_size_when_the_rod_changes() {
        let (mut ws, step) = opened_round(false, Some("diameter"), json!(14));
        ws.run("edit_step", json!({"step": 0, "params": {"diameter": 12}})).unwrap();
        step_tool(&mut ws);
        assert_eq!((step_param(&ws, step, "distance"), wall_radius(&ws.session.doc, &ws)), (Some(14.0), 7.0));
        assert!((offset_tool(&ws).distance - 1.0).abs() < 1e-6 && (offset_tool(&ws).anchor.truncate().length() - 6.0).abs() < 1e-6);
    }

    #[test]
    fn another_face_keeps_a_diameter_steps_offset() {
        // A 10 mm rod standing on a 30 mm one.
        let stacked = || {
            offset_on(|s| {
                s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 30, "height": 10})).unwrap();
                s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 10], "diameter": 10, "height": 10})).unwrap();
                let (a, b) = (s.doc.bodies[0].id.0, s.doc.bodies[1].id.0);
                s.execute("union", &json!({"target": a, "tools": [b]})).unwrap();
                s.selection.clear();
                json!({"body": s.doc.bodies[0].id.0, "faces": [wall_of(s, 5.0)], "distance": 12, "distance_type": "diameter"})
            })
        };
        let again = |ws: &mut Workspace, step: usize, to: &dyn Fn(&shapecraft_engine::Session) -> Option<u32>| {
            let slot = step_picks::step_slots(&ws.session.all_steps()[step])[0];
            ws.tool = Tool::Idle;
            step_picks::begin(ws, step, slot, serde_json::Map::new());
            if let Some(face) = to(&ws.session) {
                let body = ws.session.doc.bodies[0].id;
                ws.pick_edit.as_mut().unwrap().picks.clear();
                step_picks::click(ws, Some(shapecraft_doc::Pick::Face { body, face }));
            }
            step_picks::end(ws, true);
            step_tool(ws);
        };
        let kept = |ws: &Workspace, step: usize| {
            let p = step_params(ws, step);
            (p["distance_type"].as_str().map(str::to_string), step_param(ws, step, "distance").map(|v| (v * 1e4).round() / 1e4))
        };
        let (mut ws, step) = stacked();
        again(&mut ws, step, &|s| Some(wall_of(s, 15.0)));
        assert_eq!(kept(&ws, step), (Some("diameter".into()), Some(32.0)));
        let (mut ws, step) = stacked();
        again(&mut ws, step, &|s| Some(flat_at(s, glam::DVec3::Z, 20.0)));
        assert_eq!(kept(&ws, step), (Some("offset".into()), Some(1.0)));
        // The same face: what was typed stays.
        let (mut ws, step) = stacked();
        apply(&mut ws, Source::Step(step), "distance", json!("6 * 2"));
        again(&mut ws, step, &|_| None);
        assert_eq!(step_params(&ws, step)["distance"], json!("6 * 2"));
    }

    /// The first body's round face of this radius.
    fn wall_of(s: &shapecraft_engine::Session, r: f64) -> u32 {
        let b = &s.doc.bodies[0];
        (0..s.kernel.face_count(&b.shape).unwrap()).find(|&f| s.face_radius(b.id, f).is_some_and(|x| (x - r).abs() < 1e-3)).unwrap()
    }

    #[test]
    fn a_radius_given_to_several_faces_opens_only_its_card() {
        // Two 10 mm holes in one block.
        let (ws, step) = offset_on(|s| {
            s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 60, "width": 20, "height": 20})).unwrap();
            let block = s.doc.bodies[0].id.0;
            for x in [-15, 15] {
                s.execute("primitive", &json!({"kind": "cylinder", "at": [x, 0, 0], "diameter": 10, "height": 20})).unwrap();
                let rod = s.doc.bodies.iter().find(|b| b.id.0 != block).unwrap().id.0;
                s.execute("subtract", &json!({"target": block, "tools": [rod]})).unwrap();
            }
            s.selection.clear();
            let b = &s.doc.bodies[0];
            let walls: Vec<u32> = (0..s.kernel.face_count(&b.shape).unwrap()).filter(|&f| s.face_radius(b.id, f).is_some()).collect();
            assert_eq!(walls.len(), 2);
            json!({"body": block, "faces": walls, "distance": 6, "distance_type": "radius"})
        });
        assert!(matches!(ws.tool, Tool::Idle), "{:?}", ws.tool);
        assert_eq!((ws.history.open, labels(&ws, step).1), (Some(step), vec!["Face", "Radius"]));
    }

    #[test]
    fn a_failed_diameter_step_offers_no_type() {
        let (mut ws, step) = opened_round(false, Some("diameter"), json!(12));
        ws.session.doc.history[step].error = Some("the face is gone".into());
        assert_eq!(labels(&ws, step).1, ["Face", "Diameter"]);
    }

    #[test]
    fn a_pulled_round_face_makes_a_step_of_its_type() {
        let mut ws = running_offset(a_cylinder, its_wall);
        apply(&mut ws, Source::Options, "distance", json!(12.0));
        let steps = ws.session.all_steps().len();
        let kept = |ws: &Workspace| {
            let p = step_params(ws, steps - 1);
            (p.get("distance_type").and_then(Value::as_str).map(str::to_string), p["distance"].as_f64().map(|v| (v * 1e6).round() / 1e6))
        };
        assert_eq!((ws.is_live(), kept(&ws)), (true, (Some("diameter".into()), Some(12.0))));
        let depth = ws.session.undo_depth();
        for (kind, reads) in [("radius", 6.0), ("offset", 1.0), ("radius", 6.0)] {
            apply(&mut ws, Source::Options, "distance_type", json!(kind));
            let named = (kind != "offset").then(|| kind.to_string());
            assert_eq!(kept(&ws), (named, Some(reads)));
            assert_eq!((ws.session.all_steps().len(), ws.session.undo_depth()), (steps, depth));
            assert_eq!(wall_radius(&ws.session.doc, &ws), 6.0);
        }
        // The next one starts with the type used last.
        ws.press_done();
        let body = ws.session.doc.bodies[0].id;
        ws.session.selection = its_wall(&ws.session).into_iter().map(|face| shapecraft_doc::Pick::Face { body, face }).collect();
        ws.start_tool(crate::workspace::ToolKind::OffsetFace);
        assert_eq!(running_reads(&ws), (Some("Radius"), 6.0));
    }

    #[test]
    fn an_offset_step_on_a_fillets_face_changes_itself() {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Offset step");
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
        let body = s.doc.bodies[0].id.0;
        s.execute("fillet", &json!({"body": body, "edges": [0], "radius": 4})).unwrap();
        let b = &s.doc.bodies[0].shape;
        let round = (0..s.kernel.face_count(b).unwrap()).find(|&f| s.kernel.face_plane(b, f).unwrap().is_none()).unwrap();
        s.execute("offset_face", &json!({"body": body, "faces": [round], "distance": 0.5})).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        assert!(offset_tool(&ws).fillet.is_none());
        pull_offset(&mut ws, 1.0);
        assert_eq!((step_param(&ws, step, "distance"), step_param(&ws, step - 1, "radius")), (Some(1.0), Some(4.0)));
    }

    #[test]
    fn an_offset_steps_card_reads_in_order() {
        let (ws, step) = opened_offset(true);
        let rows = vec!["Face", "Distance Type", "Total Distance", "Opposite Face"];
        assert_eq!(labels(&ws, step), ("Offset Face 01".to_string(), rows));
        let (ws, step) = opened_offset(false);
        assert_eq!(labels(&ws, step).1, ["Face", "Distance Type", "Offset Distance"]);
    }

    #[test]
    fn a_type_picked_while_the_face_is_picked_again_ends_that_first() {
        let (mut ws, step) = opened_offset(false);
        let slot = step_picks::step_slots(&ws.session.all_steps()[step])[0];
        step_picks::begin(&mut ws, step, slot, serde_json::Map::new());
        let rolled = ws.pick_edit.as_ref().unwrap().step;
        step_tool(&mut ws);
        assert_eq!(labels(&ws, rolled).1, ["Face", "Distance Type", "Offset Distance"]);
        apply(&mut ws, Source::Step(rolled), "distance_type", json!("total"));
        step_tool(&mut ws);
        assert!(ws.pick_edit.is_none());
        assert_eq!((step_param(&ws, step, "distance"), offset_shown(&ws)), (Some(22.0), 22.0));
    }

    /// Offset Face run on a body with `params` made by `make` (which returns them), then its step opened.
    fn offset_on(make: impl Fn(&mut shapecraft_engine::Session) -> Value) -> (Workspace, usize) {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Offset step");
        let p = make(&mut s);
        s.execute("offset_face", &p).unwrap();
        s.selection.clear();
        let step = s.all_steps().len() - 1;
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.open_history_step(step);
        step_tool(&mut ws);
        (ws, step)
    }

    /// The first body's flat face looking along `dir` that lies `at` along it.
    fn flat_at(s: &shapecraft_engine::Session, dir: glam::DVec3, at: f64) -> u32 {
        let b = &s.doc.bodies[0].shape;
        (0..s.kernel.face_count(b).unwrap())
            .find(|&f| {
                s.kernel.face_plane(b, f).unwrap().is_some_and(|p| p.normal.dot(dir) > 0.99 && (p.origin.dot(dir) - at).abs() < 1e-6)
            })
            .unwrap()
    }

    fn total_params(s: &shapecraft_engine::Session, face: u32, opposite: u32, distance: Value) -> Value {
        let body = s.doc.bodies[0].id.0;
        json!({"body": body, "faces": [face], "distance": distance, "distance_type": "total", "opposite": {"body": body, "face": opposite}})
    }

    /// A 20 × 20 × 20 box cut away 5 deep under half of it: 20 and 15 lie behind its top.
    fn notched_box(s: &mut shapecraft_engine::Session) {
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
        let body = s.doc.bodies[0].id.0;
        s.execute("primitive", &json!({"kind": "box", "at": [15, 0, -5], "length": 20, "width": 60, "height": 10})).unwrap();
        let tool = s.doc.bodies[1].id.0;
        s.execute("subtract", &json!({"target": body, "tools": [tool]})).unwrap();
        s.selection.clear();
    }

    /// [`notched_box`] with its top pushed out 2, as a total from the lower face.
    fn notched(distance: Value) -> (Workspace, usize) {
        offset_on(|s| {
            notched_box(s);
            total_params(s, flat_at(s, glam::DVec3::Z, 20.0), flat_at(s, glam::DVec3::NEG_Z, 0.0), distance.clone())
        })
    }

    /// Edit... on the card's row `label`, clicks on the faces, then Done.
    fn pick_again(ws: &mut Workspace, step: usize, label: &str, faces: &[(glam::DVec3, f64)]) {
        let slot = *step_picks::step_slots(&ws.session.all_steps()[step]).iter().find(|s| s.label == label).unwrap();
        ws.tool = Tool::Idle;
        step_picks::begin(ws, step, slot, serde_json::Map::new());
        let body = ws.session.doc.bodies[0].id;
        for (dir, at) in faces {
            // The face there goes before the new one is taken.
            if slot.held == step_picks::Held::Faces {
                ws.pick_edit.as_mut().unwrap().picks.clear();
            }
            let face = flat_at(&ws.session, *dir, *at);
            step_picks::click(ws, Some(shapecraft_doc::Pick::Face { body, face }));
        }
        step_picks::end(ws, true);
        step_tool(ws);
    }

    #[test]
    fn another_face_keeps_an_offset_steps_offset() {
        let (mut ws, step) = offset_on(|s| {
            s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 30, "width": 20, "height": 40})).unwrap();
            total_params(s, flat(s, glam::DVec3::Z), flat(s, glam::DVec3::NEG_Z), json!(42))
        });
        let before = ws.session.model_before_rebuilt(step).unwrap();
        let x = before.bodies[0].mesh.positions.iter().map(|p| f64::from(p[0])).fold(f64::MIN, f64::max);
        pick_again(&mut ws, step, "Face", &[(glam::DVec3::X, x)]);
        let t = offset_tool(&ws);
        assert_eq!((t.distance.round(), t.dir.x.round(), t.total), (2.0, 1.0, true));
        assert!((step_param(&ws, step, "distance").unwrap() - 32.0).abs() < 1e-6);
        let mut base = ws.session.fork();
        base.doc = before;
        assert_eq!(step_params(&ws, step)["opposite"]["face"].as_u64(), Some(u64::from(flat(&base, glam::DVec3::NEG_X))));
    }

    #[test]
    fn a_face_with_nothing_opposite_makes_a_total_an_offset() {
        let (mut ws, step) = offset_on(|s| {
            s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
            let body = s.doc.bodies[0].id.0;
            s.execute("chamfer", &json!({"body": body, "edges": [0], "distance": 5})).unwrap();
            total_params(s, flat(s, glam::DVec3::Z), flat(s, glam::DVec3::NEG_Z), json!(22))
        });
        let before = ws.session.model_before_rebuilt(step).unwrap();
        let k = ws.session.kernel.clone();
        let b = &before.bodies[0];
        let slanted = (0..k.face_count(&b.shape).unwrap())
            .filter_map(|f| k.face_plane(&b.shape, f).unwrap())
            .find(|p| p.normal.abs().max_element() < 0.9)
            .unwrap();
        pick_again(&mut ws, step, "Face", &[(slanted.normal, slanted.origin.dot(slanted.normal))]);
        let p = step_params(&ws, step);
        assert_eq!((p["distance"].as_f64().map(|d| (d * 1e6).round() / 1e6), p.get("opposite")), (Some(2.0), None));
        assert_eq!(p["distance_type"].as_str(), Some("offset"));
        assert_eq!(labels(&ws, step).1, ["Face", "Offset Distance"]);
    }

    #[test]
    fn an_offset_step_stays_offset_with_another_face() {
        let (mut ws, step) = opened_offset(false);
        apply(&mut ws, Source::Step(step), "distance", json!("1 + 1"));
        pick_again(&mut ws, step, "Face", &[(glam::DVec3::X, 20.0)]);
        let p = step_params(&ws, step);
        assert_eq!((p["distance"].as_str(), p.get("distance_type"), offset_tool(&ws).dir.x.round()), (Some("1 + 1"), None, 1.0));
        assert_eq!(step_picks::step_slots(&ws.session.all_steps()[step]).len(), 1, "no Opposite Face");
    }

    #[test]
    fn done_with_the_same_picks_leaves_a_total_as_it_was() {
        // Its opposite face isn't the one found by itself.
        let (mut ws, step) = notched(json!("20 + 2"));
        pick_again(&mut ws, step, "Opposite Face", &[(glam::DVec3::NEG_Z, -5.0)]);
        apply(&mut ws, Source::Step(step), "distance", json!("15 + 2"));
        let was = step_params(&ws, step);
        for label in ["Face", "Opposite Face"] {
            pick_again(&mut ws, step, label, &[]);
            assert_eq!(step_params(&ws, step), was, "{label}");
        }
    }

    #[test]
    fn another_opposite_face_keeps_the_shape() {
        let (mut ws, step) = notched(json!(22));
        pick_again(&mut ws, step, "Opposite Face", &[(glam::DVec3::NEG_Z, -5.0)]);
        assert!((step_param(&ws, step, "distance").unwrap() - 17.0).abs() < 1e-6);
        assert!((offset_shown(&ws) - 17.0).abs() < 1e-6 && (offset_tool(&ws).distance - 2.0).abs() < 1e-6);
        assert!((top(&ws.session.doc) - 22.0).abs() < 1e-4);
    }

    #[test]
    fn only_a_face_behind_is_taken_as_the_opposite_face() {
        let (mut ws, step) = notched(json!(22));
        let was = step_params(&ws, step);
        let slot = step_picks::step_slots(&ws.session.all_steps()[step])[1];
        ws.tool = Tool::Idle;
        step_picks::begin(&mut ws, step, slot, serde_json::Map::new());
        let picked = ws.pick_edit.as_ref().unwrap().picks.clone();
        let body = ws.session.doc.bodies[0].id;
        let (side, moved) = (flat(&ws.session, glam::DVec3::NEG_X), flat(&ws.session, glam::DVec3::Z));
        for (body, face) in [(body, side), (body, moved), (shapecraft_doc::ItemId(body.0 + 100), 0)] {
            ws.toasts.clear();
            step_picks::click(&mut ws, Some(shapecraft_doc::Pick::Face { body, face }));
            assert_eq!(ws.pick_edit.as_ref().unwrap().picks, picked);
            assert_eq!(ws.toasts.len(), 1, "says why");
        }
        step_picks::end(&mut ws, true);
        assert_eq!(step_params(&ws, step), was);
    }

    #[test]
    fn the_opposite_faces_x_picks_it_again() {
        let (mut ws, step) = notched(json!(22));
        let was = step_params(&ws, step);
        let slot = step_picks::step_slots(&ws.session.all_steps()[step])[1];
        ws.tool = Tool::Idle;
        step_picks::drop_one(&mut ws, step, slot, 0);
        assert!(ws.pick_edit.as_ref().is_some_and(|e| e.picks.is_empty() && e.slot == slot));
        ws.escape();
        step_tool(&mut ws);
        assert_eq!((step_params(&ws, step), offset_shown(&ws)), (was, 22.0));
    }

    /// Offset Face started on these faces of the first body of what `make` builds, its card open.
    fn running_offset(
        make: impl Fn(&mut shapecraft_engine::Session),
        faces: impl Fn(&shapecraft_engine::Session) -> Vec<u32>,
    ) -> Workspace {
        let mut s = shapecraft_engine::Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Offset Face");
        make(&mut s);
        let body = s.doc.bodies[0].id;
        s.selection = faces(&s).into_iter().map(|face| shapecraft_doc::Pick::Face { body, face }).collect();
        let mut ws = Workspace::new(s, crate::settings::Settings::default());
        ws.start_tool(crate::workspace::ToolKind::OffsetFace);
        ws.options_menu = Some(egui::pos2(0.0, 0.0));
        ws
    }

    /// Offset Face on the top of [`notched_box`].
    fn running_notched() -> Workspace {
        running_offset(notched_box, |s| vec![flat_at(s, glam::DVec3::Z, 20.0)])
    }

    fn running_labels(ws: &Workspace) -> (&'static str, Vec<&'static str>) {
        let (title, rows) = options_card(ws).unwrap();
        let label = |r: &Row| match r {
            Row::Picks(l, ..) | Row::Choice(l, ..) | Row::Number(l, ..) => *l,
            _ => "other",
        };
        (title, rows.iter().map(label).collect())
    }

    /// The running card's Distance Type and number.
    fn running_reads(ws: &Workspace) -> (Option<&'static str>, f64) {
        let (_, rows) = options_card(ws).unwrap();
        let kind = rows.iter().find_map(|r| if let Row::Choice(_, _, v, _) = r { Some(*v) } else { None });
        let value = rows.iter().find_map(|r| if let Row::Number(_, _, _, v, _) = r { Some((v * 1e6).round() / 1e6) } else { None });
        (kind, value.unwrap())
    }

    fn a_cylinder(s: &mut shapecraft_engine::Session) {
        s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 10, "height": 20})).unwrap();
    }

    fn its_wall(s: &shapecraft_engine::Session) -> Vec<u32> {
        let b = &s.doc.bodies[0].shape;
        (0..s.kernel.face_count(b).unwrap()).filter(|&f| s.kernel.face_plane(b, f).unwrap().is_none()).collect()
    }

    #[test]
    fn the_running_offset_face_card_reads_in_order() {
        let mut ws = running_notched();
        assert_eq!(running_labels(&ws), ("Offset Face", vec!["Face", "Distance Type", "Total Distance", "Opposite Face"]));
        super::super::offset_face::set_kind(&mut ws, OffsetKind::Offset);
        assert_eq!(running_labels(&ws).1, ["Face", "Distance Type", "Offset Distance"]);
        let ws = running_offset(notched_box, |s| vec![flat(s, glam::DVec3::Z), flat(s, glam::DVec3::NEG_X)]);
        assert_eq!(running_labels(&ws).1, ["Face", "Offset Distance"]);
        assert!(matches!(options_card(&ws).unwrap().1[0], Row::Picks("Face", _, 2)));
        let mut ws = running_offset(a_cylinder, its_wall);
        for (kind, number) in [("offset", "Offset Distance"), ("radius", "Radius"), ("diameter", "Diameter")] {
            apply(&mut ws, Source::Options, "distance_type", json!(kind));
            assert_eq!(running_labels(&ws).1, ["Face", "Distance Type", number]);
        }
    }

    #[test]
    fn a_fillets_face_has_no_offset_card() {
        let ws = running_offset(
            |s| {
                s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
                let body = s.doc.bodies[0].id.0;
                s.execute("fillet", &json!({"body": body, "edges": [0], "radius": 3})).unwrap();
            },
            its_wall,
        );
        assert!(offset_tool(&ws).fillet.is_some() && options_card(&ws).is_none());
    }

    #[test]
    fn the_running_cards_distance_and_type_are_the_canvass() {
        let mut ws = running_notched();
        assert_eq!(running_reads(&ws), (Some("Total"), 20.0));
        apply(&mut ws, Source::Options, "distance", json!(25.0));
        assert!(ws.is_live() && (offset_tool(&ws).distance - 5.0).abs() < 1e-9);
        assert!((top(&ws.session.doc) - 25.0).abs() < 1e-4);
        for (kind, name, reads) in [("offset", "Offset", 5.0), ("total", "Total", 25.0)] {
            apply(&mut ws, Source::Options, "distance_type", json!(kind));
            assert_eq!((running_reads(&ws), offset_tool(&ws).kind().label()), ((Some(name), reads), name));
        }
        super::super::offset_face::set_kind(&mut ws, OffsetKind::Offset);
        assert_eq!(running_reads(&ws), (Some("Offset"), 5.0));

        let mut ws = running_offset(a_cylinder, its_wall);
        // As if its wall had been clicked: the arrow points out of it there.
        ws.last_hit = Some(glam::DVec3::new(5.0, 0.0, 10.0));
        ws.tool = Tool::Idle;
        ws.start_tool(crate::workspace::ToolKind::OffsetFace);
        for (kind, name, reads) in [("offset", "Offset", 0.0), ("radius", "Radius", 5.0), ("diameter", "Diameter", 10.0)] {
            apply(&mut ws, Source::Options, "distance_type", json!(kind));
            assert_eq!((running_reads(&ws), offset_tool(&ws).kind().label()), ((Some(name), reads), name));
        }
        apply(&mut ws, Source::Options, "distance", json!(12.0));
        assert!(ws.is_live() && (offset_tool(&ws).distance - 1.0).abs() < 1e-6);
    }

    /// A click on the first body's flat face along `dir` at `at`, with the pointer, seen from below.
    fn click_from_below(ws: &mut Workspace, dir: glam::DVec3, at: f64) {
        use shapecraft_render::{Camera, StandardView};
        ws.camera = Camera::standard(StandardView::Bottom, glam::DVec3::new(0.0, 0.0, 10.0), 100.0);
        let ctx = egui::Context::default();
        let frame = |ws: &mut Workspace, events: Vec<egui::Event>| {
            let screen_rect = Some(egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1400.0, 900.0)));
            let mut out = ctx.run_ui(egui::RawInput { screen_rect, events, ..Default::default() }, |ui| ws.ui(ui, None));
            out.textures_delta.clear();
        };
        ws.options_menu = None;
        frame(ws, Vec::new());
        frame(ws, Vec::new());
        let face = flat_at(&ws.session, dir, at);
        let b = &ws.session.doc.bodies[0];
        let (_, center) = ws.session.kernel.measure(&b.shape, shapecraft_kernel::SubShape::Face(face)).unwrap();
        let pos = ws.to_screen(center).unwrap();
        frame(ws, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            let button = egui::PointerButton::Primary;
            frame(ws, vec![egui::Event::PointerButton { pos, button, pressed, modifiers: egui::Modifiers::NONE }]);
        }
    }

    #[test]
    fn an_opposite_face_is_taken_by_the_next_click() {
        for live in [false, true] {
            let mut ws = running_notched();
            let (low, high) = (flat_at(&ws.session, glam::DVec3::NEG_Z, 0.0), flat_at(&ws.session, glam::DVec3::NEG_Z, -5.0));
            // The lower one first, whichever was found by itself.
            pick_opposite(&mut ws, true);
            click_from_below(&mut ws, glam::DVec3::NEG_Z, 0.0);
            assert_eq!((offset_tool(&ws).opposite, running_reads(&ws).1), (Some(low), 20.0));
            if live {
                apply(&mut ws, Source::Options, "distance", json!(25.0));
            }
            let (z, reads, steps) = (top(&ws.session.doc), running_reads(&ws).1, ws.session.all_steps().len());
            pick_opposite(&mut ws, true);
            click_from_below(&mut ws, glam::DVec3::NEG_Z, -5.0);
            let t = offset_tool(&ws);
            assert_eq!((t.opposite, t.picking_opposite, ws.is_live()), (Some(high), false, live));
            assert_eq!((running_reads(&ws).1, top(&ws.session.doc)), (reads - 5.0, z));
            assert_eq!(ws.session.all_steps().len(), steps);
            if live {
                let p = step_params(&ws, steps - 1);
                assert_eq!((p["opposite"]["face"].as_u64(), p["distance"].as_f64().map(f64::round)), (Some(u64::from(high)), Some(20.0)));
            }
        }
    }

    #[test]
    fn a_face_that_cant_be_the_opposite_one_says_why() {
        for live in [false, true] {
            let mut ws = running_notched();
            if live {
                apply(&mut ws, Source::Options, "distance", json!(25.0));
            }
            let was = (offset_tool(&ws).opposite, running_reads(&ws));
            pick_opposite(&mut ws, true);
            let body = ws.session.doc.bodies[0].id;
            for dir in [glam::DVec3::Z, glam::DVec3::NEG_X] {
                ws.toasts.clear();
                let face = flat(&ws.session, dir);
                super::super::offset_face::take_opposite(&mut ws, Some(shapecraft_doc::Pick::Face { body, face }));
                assert_eq!((ws.toasts.len(), offset_tool(&ws).picking_opposite), (1, true));
            }
            // A click on nothing leaves it all.
            super::super::offset_face::take_opposite(&mut ws, None);
            assert_eq!((offset_tool(&ws).opposite, running_reads(&ws)), was);
            ws.escape();
            assert!(!offset_tool(&ws).picking_opposite && ws.is_live() == live, "Escape ends only the picking");
        }
    }

    #[test]
    fn offset_ends_picking_the_opposite_face() {
        let mut ws = running_notched();
        pick_opposite(&mut ws, true);
        apply(&mut ws, Source::Options, "distance_type", json!("offset"));
        assert!(!offset_tool(&ws).picking_opposite);
    }

    #[test]
    fn another_face_finds_its_own_opposite() {
        let mut ws = running_notched();
        pick_opposite(&mut ws, true);
        click_from_below(&mut ws, glam::DVec3::NEG_Z, -5.0);
        let top = flat(&ws.session, glam::DVec3::Z);
        click_from_below(&mut ws, glam::DVec3::NEG_Z, -5.0);
        let t = offset_tool(&ws);
        assert_eq!((t.opposite, t.thickness.map(f64::round), t.picking_opposite), (Some(top), Some(15.0), false));
    }

    #[test]
    fn the_faces_x_lets_them_go() {
        for live in [false, true] {
            let mut ws = running_notched();
            if live {
                apply(&mut ws, Source::Options, "distance", json!(25.0));
            }
            let steps = ws.session.all_steps().len();
            super::super::offset_face::let_go(&mut ws, 0);
            assert!(matches!(ws.tool, Tool::Await { kind: crate::workspace::ToolKind::OffsetFace, .. }), "{:?}", ws.tool);
            assert!(ws.session.selection.is_empty() && !ws.is_live());
            assert_eq!((ws.session.all_steps().len(), top(&ws.session.doc).round()), (steps, if live { 25.0 } else { 20.0 }));
        }
        // One of two leaves the other.
        let mut ws = running_offset(notched_box, |s| vec![flat(s, glam::DVec3::Z), flat(s, glam::DVec3::NEG_X)]);
        super::super::offset_face::let_go(&mut ws, 0);
        assert_eq!((offset_tool(&ws).faces.len(), offset_tool(&ws).dir.x.round()), (1, -1.0));
    }

    /// A shown sketch covering the lower face of [`notched_box`].
    fn sketched_below(s: &mut shapecraft_engine::Session) {
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [-10, -10], "opposite": [5, 10]})).unwrap();
        s.execute("exit_sketching", &json!({})).unwrap();
        s.selection.clear();
    }

    #[test]
    fn a_sketch_on_the_opposite_face_doesnt_hide_it() {
        let mut ws = running_offset(
            |s| {
                notched_box(s);
                sketched_below(s);
            },
            |s| vec![flat_at(s, glam::DVec3::Z, 20.0)],
        );
        let low = flat_at(&ws.session, glam::DVec3::NEG_Z, 0.0);
        let high = flat_at(&ws.session, glam::DVec3::NEG_Z, -5.0);
        pick_opposite(&mut ws, true);
        click_from_below(&mut ws, glam::DVec3::NEG_Z, -5.0);
        assert_eq!(offset_tool(&ws).opposite, Some(high));
        pick_opposite(&mut ws, true);
        click_from_below(&mut ws, glam::DVec3::NEG_Z, 0.0);
        assert_eq!((offset_tool(&ws).opposite, offset_tool(&ws).picking_opposite), (Some(low), false));

        // The same on a step.
        let (mut ws, step) = offset_on(|s| {
            notched_box(s);
            sketched_below(s);
            total_params(s, flat_at(s, glam::DVec3::Z, 20.0), flat_at(s, glam::DVec3::NEG_Z, -5.0), json!(17))
        });
        let slot = step_picks::step_slots(&ws.session.all_steps()[step])[1];
        ws.tool = Tool::Idle;
        step_picks::begin(&mut ws, step, slot, serde_json::Map::new());
        click_from_below(&mut ws, glam::DVec3::NEG_Z, 0.0);
        let body = ws.session.doc.bodies[0].id;
        assert_eq!(ws.pick_edit.as_ref().unwrap().picks, [shapecraft_doc::Pick::Face { body, face: low }]);
    }

    #[test]
    fn a_refused_number_leaves_the_running_card_as_it_was() {
        let mut ws = running_notched();
        apply(&mut ws, Source::Options, "distance", json!(25.0));
        apply(&mut ws, Source::Options, "distance", json!(0.0));
        assert_eq!((ws.toasts.len(), ws.is_live(), running_reads(&ws).1), (1, true, 25.0));
        assert!((top(&ws.session.doc) - 25.0).abs() < 1e-4);
        // Back to the face's own place there is no step left.
        apply(&mut ws, Source::Options, "distance", json!(20.0));
        assert_eq!((ws.is_live(), running_reads(&ws).1), (false, 20.0));
    }

    #[test]
    fn a_failed_total_step_offers_no_distance_type() {
        let (mut ws, step) = opened_offset(true);
        assert_eq!(labels(&ws, step).1, ["Face", "Distance Type", "Total Distance", "Opposite Face"]);
        ws.session.doc.history[step].error = Some("the opposite face is gone".into());
        assert_eq!(labels(&ws, step).1, ["Face", "Total Distance", "Opposite Face"]);
    }

    fn before(ws: &Workspace) -> &shapecraft_engine::Session {
        ws.card.tool_before.as_ref().unwrap()
    }

    /// A click on each of these faces of the first body, as it was before the opened step, while the step's Face is edited.
    fn edit_faces(ws: &mut Workspace, faces: &[u32]) {
        if offset_tool(ws).editing != Some(OffsetField::Faces) {
            offset_face::edit(ws, OffsetField::Faces);
        }
        let body = before(ws).doc.bodies[0].id;
        for &face in faces {
            offset_face::edit_click(ws, Some(Pick::Face { body, face }));
            step_tool(ws);
        }
    }

    fn face_count(ws: &Workspace, step: usize) -> usize {
        let (_, rows, _) = step_rows(ws, step).unwrap();
        rows.iter().find_map(|r| if let Row::Picks("Face", _, n) = r { Some(*n) } else { None }).unwrap()
    }

    /// The arrow, the card and the step have the same faces and the same number.
    fn agrees(ws: &Workspace, step: usize) {
        let faces = offset_face::step_faces(&ws.session.all_steps()[step]);
        let picks = offset_tool(ws).picks();
        assert!(picks.len() == faces.len() && picks.iter().all(|p| faces.contains(p)), "{picks:?}, the step {faces:?}");
        let reads = card_value(ws, step, "distance").unwrap();
        assert!((offset_shown(ws) - reads).abs() < 1e-6, "{} on the arrow, {reads} in the step", offset_shown(ws));
        assert_eq!(face_count(ws, step), faces.len());
        assert!(ws.arrow_handle().is_some() && ws.tool.takes_numbers());
    }

    /// The highest point of the first body along `dir`.
    fn reach(ws: &Workspace, dir: glam::DVec3) -> f64 {
        let points = &ws.session.doc.bodies[0].mesh.positions;
        points.iter().map(|p| glam::Vec3::from(*p).as_dvec3().dot(dir)).fold(f64::MIN, f64::max)
    }

    #[test]
    fn editing_face_keeps_the_arrow_and_follows_each_click() {
        let (mut ws, step) = opened_offset(true);
        let depth = ws.session.undo_depth();
        let (top, side) = (flat(before(&ws), glam::DVec3::Z), flat(before(&ws), glam::DVec3::X));
        ws.session.selection = vec![Pick::Body { body: ws.session.doc.bodies[0].id }];
        offset_face::edit(&mut ws, OffsetField::Faces);
        assert_eq!(offset_tool(&ws).editing, Some(OffsetField::Faces));
        assert!(ws.pick_edit.is_none() && ws.arrow_handle().is_some());
        assert!(ws.session.selection.is_empty() && ws.value_has_edge());
        edit_faces(&mut ws, &[side]);
        agrees(&ws, step);
        assert_eq!(offset_tool(&ws).picks().len(), 2);
        assert_eq!(offset_tool(&ws).kind(), OffsetKind::Offset, "two faces have no total");
        assert!((reach(&ws, glam::DVec3::Z) - 22.0).abs() < 1e-4 && (reach(&ws, glam::DVec3::X) - 22.0).abs() < 1e-4);
        edit_faces(&mut ws, &[top]);
        agrees(&ws, step);
        assert_eq!(offset_tool(&ws).faces, [side]);
        assert!((reach(&ws, glam::DVec3::Z) - 20.0).abs() < 1e-4 && (reach(&ws, glam::DVec3::X) - 22.0).abs() < 1e-4);
        assert_eq!(ws.session.undo_depth(), depth + 2);
        assert!((offset_tool(&ws).distance - 2.0).abs() < 1e-6 && offset_tool(&ws).editing.is_some());
        assert!(ws.session.selection.is_empty());
        // Done on the row ends it, the step staying open.
        offset_face::edit(&mut ws, OffsetField::Faces);
        step_tool(&mut ws);
        assert_eq!((offset_tool(&ws).editing, ws.history.open), (None, Some(step)));
        agrees(&ws, step);
    }

    #[test]
    fn a_total_finds_the_opposite_face_of_another_face() {
        let (mut ws, step) = opened_offset(true);
        let (top, side) = (flat(before(&ws), glam::DVec3::Z), flat(before(&ws), glam::DVec3::X));
        let far = flat(before(&ws), glam::DVec3::NEG_X);
        edit_faces(&mut ws, &[top, side]);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).kind(), offset_tool(&ws).opposite), (OffsetKind::Total, Some(far)));
        assert_eq!(step_params(&ws, step)["opposite"]["face"].as_u64(), Some(u64::from(far)));
        assert!((offset_tool(&ws).distance - 2.0).abs() < 1e-6);
    }

    #[test]
    fn with_no_face_picked_the_step_waits() {
        let (mut ws, step) = opened_offset(true);
        let (top, side) = (flat(before(&ws), glam::DVec3::Z), flat(before(&ws), glam::DVec3::X));
        let (was, depth) = (step_params(&ws, step), ws.session.undo_depth());
        let waits = |ws: &Workspace| {
            assert!(offset_tool(ws).picks().is_empty() && ws.arrow_handle().is_none() && !ws.tool.takes_numbers());
            assert_eq!(offset_tool(ws).editing, Some(OffsetField::Faces));
            assert_eq!((face_count(ws, step), step_params(ws, step), ws.session.undo_depth()), (0, was.clone(), depth));
        };
        edit_faces(&mut ws, &[top]);
        waits(&ws);
        // Typing does nothing, whichever way.
        let ctx = egui::Context::default();
        drawn(&ctx, &mut ws, 0.0, vec![]);
        drawn(&ctx, &mut ws, 0.01, vec![egui::Event::Text("7".into())]);
        assert_eq!(ws.numeric, None);
        waits(&ws);
        // Nor does a click on anything but a face.
        let body = before(&ws).doc.bodies[0].id;
        for hit in [None, Some(Pick::Edge { body, edge: 0 }), Some(Pick::Body { body })] {
            offset_face::edit_click(&mut ws, hit);
            step_tool(&mut ws);
            waits(&ws);
        }
        offset_face::edit_end(&mut ws);
        step_tool(&mut ws);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).editing, step_params(&ws, step)), (None, was.clone()));

        edit_faces(&mut ws, &[top]);
        waits(&ws);
        edit_faces(&mut ws, &[side]);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).faces, offset_tool(&ws).distance.round()), (vec![side], 2.0));
        assert!((reach(&ws, glam::DVec3::X) - 22.0).abs() < 1e-4 && (reach(&ws, glam::DVec3::Z) - 20.0).abs() < 1e-4);
        assert_eq!(ws.session.undo_depth(), depth + 1);
    }

    #[test]
    fn with_no_face_picked_the_step_waits_through_other_changes() {
        let (mut ws, step) = opened_offset_of(|s| json!({"body": s.doc.bodies[0].id.0, "faces": [flat(s, glam::DVec3::Z)], "distance": 2}));
        let (top, side) = (flat(before(&ws), glam::DVec3::Z), flat(before(&ws), glam::DVec3::X));
        let other = ws.session.doc.bodies[1].id.0;
        let change = |ws: &mut Workspace, id: &'static str, params: Value| {
            ws.run(id, params).unwrap();
            step_tool(ws);
        };
        edit_faces(&mut ws, &[top]);
        change(&mut ws, "show_hide", json!({"items": [other]}));
        assert!(offset_tool(&ws).picks().is_empty(), "another body hidden");
        change(&mut ws, "undo", json!({}));
        assert!(offset_tool(&ws).picks().is_empty(), "and shown again");
        assert_eq!(offset_tool(&ws).editing, Some(OffsetField::Faces));
        // Its Done without a face brings the step's own back.
        offset_face::edit_end(&mut ws);
        step_tool(&mut ws);
        agrees(&ws, step);
        assert_eq!(offset_tool(&ws).faces, [top]);

        edit_faces(&mut ws, &[top]);
        change(&mut ws, "show_hide", json!({"items": [other]}));
        edit_faces(&mut ws, &[side]);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).faces, &step_params(&ws, step)["faces"]), (vec![side], &json!([side])), "only the one clicked");
    }

    #[test]
    fn a_number_being_typed_goes_with_the_last_face() {
        let (mut ws, step) = opened_offset(false);
        let was = step_params(&ws, step);
        offset_face::edit(&mut ws, OffsetField::Faces);
        ws.numeric = Some("7".into());
        let top = flat(before(&ws), glam::DVec3::Z);
        edit_faces(&mut ws, &[top]);
        ws.press_done();
        assert_eq!((step_params(&ws, step), ws.history.open), (was, None));
    }

    #[test]
    fn the_same_face_picked_again_changes_nothing() {
        // Its opposite face isn't the one found by itself.
        for at in [0.0, -5.0] {
            let (mut ws, step) = notched(json!("20 + 2"));
            offset_face::edit(&mut ws, OffsetField::Opposite);
            let (body, opposite) = (before(&ws).doc.bodies[0].id, flat_at(before(&ws), glam::DVec3::NEG_Z, at));
            for _ in 0..2 {
                offset_face::edit_click(&mut ws, Some(Pick::Face { body, face: opposite }));
                step_tool(&mut ws);
            }
            if at == 0.0 {
                assert_eq!(step_params(&ws, step)["distance"], json!("20 + 2"), "it was the opposite face already");
            }
            let (was, depth) = (step_params(&ws, step), ws.session.undo_depth());
            let top = flat(before(&ws), glam::DVec3::Z);
            edit_faces(&mut ws, &[top, top]);
            agrees(&ws, step);
            assert_eq!((step_params(&ws, step), ws.session.undo_depth()), (was, depth));
            let t = offset_tool(&ws);
            assert_eq!((t.opposite, t.distance.round(), t.editing), (Some(opposite), 2.0, Some(OffsetField::Faces)));
        }
    }

    #[test]
    fn a_typed_offset_stays_when_the_face_changes() {
        let (mut ws, step) = opened_offset(false);
        apply(&mut ws, Source::Step(step), "distance", json!("4 + 3"));
        step_tool(&mut ws);
        let (top, side) = (flat(before(&ws), glam::DVec3::Z), flat(before(&ws), glam::DVec3::X));
        edit_faces(&mut ws, &[side, top]);
        let p = step_params(&ws, step);
        assert_eq!((p["distance"].as_str(), p.get("distance_type"), &p["faces"]), (Some("4 + 3"), None, &json!([side])));
        agrees(&ws, step);
        assert!((reach(&ws, glam::DVec3::X) - 27.0).abs() < 1e-4);
    }

    #[test]
    fn a_round_steps_faces_can_be_flat_ones() {
        let (mut ws, step) = opened_round(false, Some("diameter"), json!(12));
        let (wall, top) = (its_wall(before(&ws))[0], flat(before(&ws), glam::DVec3::Z));
        let kept = |ws: &Workspace| {
            let p = step_params(ws, step);
            (p["distance_type"].as_str().map(str::to_string), p["distance"].as_f64().map(|d| (d * 1e6).round() / 1e6))
        };
        edit_faces(&mut ws, &[wall, top]);
        agrees(&ws, step);
        assert_eq!(kept(&ws), (Some("offset".into()), Some(1.0)));
        assert!((reach(&ws, glam::DVec3::Z) - 21.0).abs() < 1e-4);
        edit_faces(&mut ws, &[wall, top]);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).faces, kept(&ws).1), (vec![wall], Some(1.0)));
        assert_eq!(wall_radius(&ws.session.doc, &ws), 6.0);
    }

    #[test]
    fn a_total_steps_face_can_be_a_round_one() {
        let (mut ws, step) = offset_on(|s| {
            a_cylinder(s);
            total_params(s, flat(s, glam::DVec3::Z), flat(s, glam::DVec3::NEG_Z), json!(22))
        });
        let (top, wall) = (flat(before(&ws), glam::DVec3::Z), its_wall(before(&ws))[0]);
        edit_faces(&mut ws, &[top, wall]);
        agrees(&ws, step);
        let p = step_params(&ws, step);
        assert_eq!((p["distance_type"].as_str(), p.get("opposite")), (Some("offset"), None), "a round face has no total");
        assert!((offset_tool(&ws).distance - 2.0).abs() < 1e-6);
        assert_eq!(wall_radius(&ws.session.doc, &ws), 7.0);
    }

    #[test]
    fn faces_an_offset_cant_take_go_back() {
        // The top can move 25 mm in, the sides can't.
        let (mut ws, step) = offset_on(|s| {
            s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 40})).unwrap();
            json!({"body": s.doc.bodies[0].id.0, "faces": [flat(s, glam::DVec3::Z)], "distance": -25})
        });
        let (top, side) = (flat(before(&ws), glam::DVec3::Z), flat(before(&ws), glam::DVec3::X));
        let (was, depth) = (step_params(&ws, step), ws.session.undo_depth());
        for clicks in [&[side][..], &[top, side]] {
            ws.toasts.clear();
            edit_faces(&mut ws, clicks);
            assert_eq!(ws.toasts.len(), 1, "says why");
            agrees(&ws, step);
            assert_eq!((step_params(&ws, step), ws.session.undo_depth()), (was.clone(), depth));
            assert_eq!((offset_tool(&ws).faces, offset_tool(&ws).editing), (vec![top], Some(OffsetField::Faces)));
        }
    }

    /// An opened offset with its side face picked too, still editing; the step as it was opened.
    fn edited_offset() -> (Workspace, usize, Value) {
        let (mut ws, step) = opened_offset(false);
        let was = step_params(&ws, step);
        let side = flat(before(&ws), glam::DVec3::X);
        edit_faces(&mut ws, &[side]);
        assert_ne!(step_params(&ws, step), was);
        (ws, step, was)
    }

    #[test]
    fn undo_while_face_is_edited_moves_the_arrow_or_closes_the_tool() {
        let undo = |ws: &mut Workspace| {
            ws.act(crate::workspace::toolbar::Action::Command("undo"), "undo");
            step_tool(ws);
        };
        let (mut ws, step, was) = edited_offset();
        undo(&mut ws);
        agrees(&ws, step);
        assert_eq!((step_params(&ws, step), offset_tool(&ws).editing), (was.clone(), Some(OffsetField::Faces)));
        // Back past the edit: the fillet after the step goes, then the step itself.
        undo(&mut ws);
        agrees(&ws, step);
        assert_eq!(ws.session.all_steps().len(), step + 1);
        undo(&mut ws);
        assert_eq!(ws.session.all_steps().len(), step);
        assert!(matches!(ws.tool, Tool::Idle), "{:?}", ws.tool);

        // With no face picked, the step's own come back.
        let (mut ws, step, was) = edited_offset();
        let faces = offset_tool(&ws).faces;
        edit_faces(&mut ws, &faces);
        assert!(offset_tool(&ws).faces.is_empty());
        for _ in faces {
            undo(&mut ws);
        }
        agrees(&ws, step);
        assert_eq!(offset_tool(&ws).editing, Some(OffsetField::Faces));
        assert!(ws.session.all_steps().len() == step + 1 || step_params(&ws, step) == was);
    }

    #[test]
    fn escape_cancel_and_done_leave_an_edited_offset_as_they_should() {
        let (mut ws, step, was) = edited_offset();
        let changed = step_params(&ws, step);
        ws.escape();
        step_tool(&mut ws);
        assert_eq!((offset_tool(&ws).editing, ws.history.open), (None, Some(step)), "only the editing ends");
        assert_eq!(step_params(&ws, step), changed);
        agrees(&ws, step);
        ws.escape();
        assert_eq!((step_params(&ws, step), ws.history.open), (was, None));

        for (how, keeps) in [("cancel", false), ("done", true)] {
            for waiting in [false, true] {
                let (mut ws, step, was) = edited_offset();
                let mut kept = step_params(&ws, step);
                if waiting {
                    for face in offset_tool(&ws).faces {
                        edit_faces(&mut ws, &[face]);
                    }
                    kept = step_params(&ws, step);
                    assert!(offset_tool(&ws).faces.is_empty());
                }
                if how == "cancel" {
                    ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel)
                } else {
                    ws.press_done()
                }
                assert!(matches!(ws.tool, Tool::Idle) && ws.history.open.is_none(), "{how}");
                assert_eq!(step_params(&ws, step), if keeps { kept } else { was }, "{how}, no face: {waiting}");
            }
        }
    }

    #[test]
    fn editing_the_opposite_face_keeps_the_shape() {
        let (mut ws, step) = notched(json!(22));
        let high = flat_at(before(&ws), glam::DVec3::NEG_Z, -5.0);
        let (side, moved) = (flat(before(&ws), glam::DVec3::NEG_X), flat(before(&ws), glam::DVec3::Z));
        let body = before(&ws).doc.bodies[0].id;
        offset_face::edit(&mut ws, OffsetField::Opposite);
        offset_face::edit_click(&mut ws, Some(Pick::Face { body, face: high }));
        step_tool(&mut ws);
        agrees(&ws, step);
        let p = step_params(&ws, step);
        assert_eq!((p["opposite"]["face"].as_u64(), offset_tool(&ws).opposite), (Some(u64::from(high)), Some(high)));
        assert!((p["distance"].as_f64().unwrap() - 17.0).abs() < 1e-6 && (top(&ws.session.doc) - 22.0).abs() < 1e-4);
        assert_eq!(offset_tool(&ws).editing, Some(OffsetField::Opposite));
        let depth = ws.session.undo_depth();
        for face in [side, moved] {
            ws.toasts.clear();
            offset_face::edit_click(&mut ws, Some(Pick::Face { body, face }));
            step_tool(&mut ws);
            assert_eq!(ws.toasts.iter().map(|t| t.text.as_str()).collect::<Vec<_>>(), [offset_face::NOT_OPPOSITE]);
            assert_eq!((step_params(&ws, step), ws.session.undo_depth()), (p.clone(), depth));
            agrees(&ws, step);
        }
        // Its Face next, and back with no face picked.
        edit_faces(&mut ws, &[moved]);
        assert!(offset_tool(&ws).faces.is_empty());
        offset_face::edit(&mut ws, OffsetField::Opposite);
        step_tool(&mut ws);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).editing, step_params(&ws, step)), (Some(OffsetField::Opposite), p));
    }

    #[test]
    fn a_type_picked_while_the_opposite_face_is_edited_ends_that() {
        let (mut ws, step) = opened_offset(true);
        offset_face::edit(&mut ws, OffsetField::Opposite);
        apply(&mut ws, Source::Step(step), "distance_type", json!("offset"));
        step_tool(&mut ws);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).editing, offset_shown(&ws)), (None, 2.0), "an offset has no opposite face");
        // Face goes on being edited.
        offset_face::edit(&mut ws, OffsetField::Faces);
        apply(&mut ws, Source::Step(step), "distance_type", json!("total"));
        step_tool(&mut ws);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).editing, offset_shown(&ws)), (Some(OffsetField::Faces), 22.0));
    }

    #[test]
    fn faces_of_several_bodies_stay_when_one_is_dropped() {
        let up = |s: &shapecraft_engine::Session, k: usize, dir: glam::DVec3| {
            let b = &s.doc.bodies[k];
            let looks = |f: &u32| s.kernel.face_plane(&b.shape, *f).unwrap().is_some_and(|p| p.normal.dot(dir) > 0.99);
            Pick::Face { body: b.id, face: (0..s.kernel.face_count(&b.shape).unwrap()).find(looks).unwrap() }
        };
        let (mut ws, step) = offset_on(|s| {
            for x in [0, 40, 80] {
                s.execute("primitive", &json!({"kind": "box", "at": [x, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
            }
            let [Pick::Face { body: a, face: fa }, Pick::Face { body: b, face: fb }] = [0, 1].map(|k| up(s, k, glam::DVec3::Z)) else {
                panic!("faces")
            };
            json!({"body": a.0, "faces": [fa], "more": [{"body": b.0, "faces": [fb]}], "distance": 2})
        });
        let [a, b, c] = [0, 1, 2].map(|k| up(before(&ws), k, glam::DVec3::Z));
        let side = up(before(&ws), 1, glam::DVec3::X);
        agrees(&ws, step);
        offset_face::edit(&mut ws, OffsetField::Faces);
        let mut click = |face: Pick| {
            offset_face::edit_click(&mut ws, Some(face));
            step_tool(&mut ws);
            agrees(&ws, step);
            (offset_tool(&ws).picks(), step_params(&ws, step))
        };
        assert_eq!(click(side).0, [a, b, side]);
        assert_eq!(click(b).0, [a, side]);
        let (picks, p) = click(a);
        assert_eq!((picks, p["body"].as_u64(), p.get("more")), (vec![side], side.body().map(|b| b.0), None));
        assert_eq!(click(a).0, [a], "none of its faces was picked");
        let (picks, p) = click(c);
        assert_eq!((picks, p["body"].as_u64(), p.get("more")), (vec![c], c.body().map(|b| b.0), None));
        // From two bodies at once to a third.
        for _ in 0..4 {
            ws.run("undo", json!({})).unwrap();
        }
        step_tool(&mut ws);
        assert_eq!(offset_tool(&ws).picks(), [a, b, side]);
        offset_face::edit_click(&mut ws, Some(c));
        step_tool(&mut ws);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).picks(), step_params(&ws, step).get("more")), (vec![c], None));
    }

    #[test]
    fn a_click_while_the_step_still_changes_is_left_out() {
        let (mut ws, step) = opened_offset(false);
        let (top, side, front) =
            (flat(before(&ws), glam::DVec3::Z), flat(before(&ws), glam::DVec3::X), flat(before(&ws), glam::DVec3::NEG_Y));
        ws.heavy_wait = std::time::Duration::ZERO;
        edit_faces(&mut ws, &[side]);
        assert!(ws.working.is_some(), "it goes on in the background");
        assert_eq!(offset_tool(&ws).faces, [top, side], "shown meanwhile");
        edit_faces(&mut ws, &[front]);
        assert_eq!(offset_tool(&ws).faces, [top, side]);
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while ws.poll_working(&egui::Context::default()) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        step_tool(&mut ws);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).faces, offset_tool(&ws).editing), (vec![top, side], Some(OffsetField::Faces)));
    }

    #[test]
    fn an_opposite_face_clicked_while_the_step_still_changes_is_left_out() {
        let (mut ws, step) = notched(json!(22));
        let (high, body) = (flat_at(before(&ws), glam::DVec3::NEG_Z, -5.0), before(&ws).doc.bodies[0].id);
        offset_face::edit(&mut ws, OffsetField::Opposite);
        let opposite = offset_tool(&ws).opposite;
        hold_offset(&mut ws, 5.0);
        ws.heavy_wait = std::time::Duration::ZERO;
        ws.tool = Tool::OffsetFace(super::super::tools::OffsetFaceTool { dragging: None, ..offset_tool(&ws) });
        ws.commit_tool();
        assert!(ws.working.is_some(), "it goes on in the background");
        offset_face::edit_click(&mut ws, Some(Pick::Face { body, face: high }));
        assert!((top(&ws.shown_doc()) - 25.0).abs() < 1e-4, "the pull still shows: {}", top(&ws.shown_doc()));
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while ws.poll_working(&egui::Context::default()) && std::time::Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        step_tool(&mut ws);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).opposite, offset_shown(&ws).round()), (opposite, 25.0));
    }

    #[test]
    fn the_offset_cards_rows_and_chips_edit_on_the_canvas() {
        let (mut ws, step) = notched(json!(22));
        let was = step_params(&ws, step);
        let side = flat(before(&ws), glam::DVec3::NEG_X);
        let editing = |ws: &Workspace| (offset_tool(ws).editing, ws.pick_edit.is_some());
        click_text(&mut ws, "Edit...", 0);
        assert_eq!(editing(&ws), (Some(OffsetField::Faces), false));
        // Face reads Done now, and Opposite Face has the only Edit...
        click_text(&mut ws, "Edit...", 0);
        assert_eq!(editing(&ws), (Some(OffsetField::Opposite), false));
        click_text(&mut ws, "Edit...", 0);
        assert_eq!(editing(&ws), (Some(OffsetField::Faces), false));
        edit_faces(&mut ws, &[side]);
        agrees(&ws, step);
        offset_face::edit_end(&mut ws);
        // One of two faces, then the last.
        click_text(&mut ws, "×", 0);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).faces, editing(&ws)), (vec![side], (None, false)));
        let one = step_params(&ws, step);
        click_text(&mut ws, "×", 0);
        assert!(offset_tool(&ws).faces.is_empty());
        assert_eq!((editing(&ws), step_params(&ws, step)), ((Some(OffsetField::Faces), false), one));
        ws.ui_action(crate::workspace::toolbar::UiAction::ToolCancel);
        assert_eq!(step_params(&ws, step), was);

        // Opposite Face's × has another one picked, also when it is being picked already.
        ws.open_history_step(step);
        step_tool(&mut ws);
        for _ in 0..2 {
            click_text(&mut ws, "×", 1);
            assert_eq!((editing(&ws), step_params(&ws, step)), ((Some(OffsetField::Opposite), false), was.clone()));
        }
    }

    #[test]
    fn clicks_in_the_view_pick_for_the_edited_offset_field() {
        let (mut ws, step) = notched(json!(22));
        let high = flat_at(before(&ws), glam::DVec3::NEG_Z, -5.0);
        offset_face::edit(&mut ws, OffsetField::Opposite);
        click_from_below(&mut ws, glam::DVec3::NEG_Z, -5.0);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).opposite, offset_tool(&ws).editing), (Some(high), Some(OffsetField::Opposite)));

        let (mut ws, step) = opened_offset(false);
        let [top, bottom] = [glam::DVec3::Z, glam::DVec3::NEG_Z].map(|dir| flat(before(&ws), dir));
        edit_faces(&mut ws, &[top]);
        click_from_below(&mut ws, glam::DVec3::NEG_Z, 0.0);
        agrees(&ws, step);
        assert_eq!((offset_tool(&ws).faces, offset_tool(&ws).editing), (vec![bottom], Some(OffsetField::Faces)));
        // A drag over nothing draws no box.
        assert!(!ws.area_open());
        offset_face::edit_end(&mut ws);
        assert!(ws.area_open());
    }

    #[test]
    fn the_type_pill_is_gone_with_the_last_face() {
        let (mut ws, _) = opened_offset(true);
        ws.card.hidden = true;
        let ctx = egui::Context::default();
        drawn(&ctx, &mut ws, 0.0, vec![]);
        let shapes = drawn(&ctx, &mut ws, 0.1, vec![]);
        let at = texts(&shapes).into_iter().find(|(t, _)| t.starts_with("Total")).unwrap().1;
        let top = flat(before(&ws), glam::DVec3::Z);
        edit_faces(&mut ws, &[top]);
        let button =
            |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
        for event in [egui::Event::PointerMoved(at), button(true), button(false)] {
            drawn(&ctx, &mut ws, 0.1, vec![event]);
        }
        assert!(ws.distance_menu.is_none());
    }

    #[test]
    fn the_pointer_finds_the_model_from_before_an_edited_offset() {
        let (mut ws, _) = opened_offset(false);
        let ctx = egui::Context::default();
        drawn(&ctx, &mut ws, 0.0, vec![]);
        let side = flat(before(&ws), glam::DVec3::X);
        let hover = Pick::Face { body: before(&ws).doc.bodies[0].id, face: side };
        let lit = |ws: &mut Workspace| {
            ws.hover = None;
            let without = ws.overlays().len();
            ws.hover = Some(hover);
            ws.overlays().len() > without
        };
        assert!(!lit(&mut ws), "the scene lights it");
        offset_face::edit(&mut ws, OffsetField::Faces);
        assert!(lit(&mut ws));
        assert_eq!(ws.scene_hover(), None, "its number is another face's now");
        // The menu's commands work on the model there is now, so it takes no pick.
        let at = (0..1400 * 9).map(|k| pos2((k % 140) as f32 * 10.0, (k / 140) as f32 * 10.0)).find(|p| ws.pick_at(*p).is_some()).unwrap();
        let button = |pressed| egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: Default::default(),
        };
        for event in [egui::Event::PointerMoved(at), button(true), button(false)] {
            drawn(&ctx, &mut ws, 0.01, vec![event]);
        }
        assert!(matches!(ws.context_menu, Some((_, None, _))), "{:?}", ws.context_menu);
    }

    #[test]
    fn a_total_keeps_its_own_opposite_face_of_two_in_one_plane() {
        // A slot along the bottom leaves two faces level with each other.
        for k in 0..2 {
            let (mut ws, step) = offset_on(|s| {
                s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
                s.execute(
                    "primitive",
                    &json!({"kind": "box", "at": [6, 0, 0], "length": 4, "width": 40, "height": 5, "result": "subtract"}),
                )
                .unwrap();
                let b = &s.doc.bodies[0].shape;
                let level = |f: &u32| s.kernel.face_plane(b, *f).unwrap().is_some_and(|p| p.normal.z < -0.99 && p.origin.z.abs() < 1e-6);
                let bottoms: Vec<u32> = (0..s.kernel.face_count(b).unwrap()).filter(level).collect();
                assert_eq!(bottoms.len(), 2);
                total_params(s, flat(s, glam::DVec3::Z), bottoms[k], json!(22))
            });
            let own = offset_tool(&ws).opposite;
            let top = flat(before(&ws), glam::DVec3::Z);
            edit_faces(&mut ws, &[top, top]);
            agrees(&ws, step);
            assert_eq!(offset_tool(&ws).opposite, own);
        }
    }

    #[test]
    fn what_is_hidden_now_cant_be_picked_for_an_offset() {
        let (mut ws, step) = opened_offset_of(|s| json!({"body": s.doc.bodies[0].id.0, "faces": [flat(s, glam::DVec3::Z)], "distance": 2}));
        offset_face::edit(&mut ws, OffsetField::Faces);
        assert!(ws.pick_doc().bodies[1].visible);
        let other = ws.session.doc.bodies[1].id.0;
        ws.run("show_hide", json!({"items": [other]})).unwrap();
        step_tool(&mut ws);
        assert!(!ws.pick_doc().bodies[1].visible);
        agrees(&ws, step);
        assert_eq!(offset_tool(&ws).editing, Some(OffsetField::Faces));
    }

    #[test]
    fn a_sketch_on_an_offsets_face_doesnt_hide_it() {
        // A 20 mm box with a shown sketch on its bottom, which the step moves 2 down.
        let (mut ws, step) = offset_on(|s| {
            s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
            s.execute("sketch", &json!({"plane": "xy"})).unwrap();
            s.execute("rectangle", &json!({"corner": [-8, -8], "opposite": [8, 8]})).unwrap();
            s.execute("exit_sketching", &json!({})).unwrap();
            s.selection.clear();
            json!({"body": s.doc.bodies[0].id.0, "faces": [flat(s, glam::DVec3::NEG_Z)], "distance": 2})
        });
        let (was, depth) = (step_params(&ws, step), ws.session.undo_depth());
        let bottom = Pick::Face { body: before(&ws).doc.bodies[0].id, face: flat(before(&ws), glam::DVec3::NEG_Z) };
        offset_face::edit(&mut ws, OffsetField::Faces);
        for picked in [vec![], vec![bottom]] {
            click_from_below(&mut ws, glam::DVec3::NEG_Z, 2.0);
            let at = ws.cursor.unwrap();
            assert!(matches!(ws.pick_at(at), Some((Pick::Region { .. }, _))), "the sketch is in front");
            assert_eq!(offset_tool(&ws).picks(), picked);
            assert_eq!(ws.hover, Some(bottom), "what a click takes lights up");
            let empty = ws.to_screen(glam::DVec3::new(0.0, 18.0, 0.0)).unwrap();
            assert!(ws.pick_at(empty).is_none());
            click_spot(&mut ws, empty);
            assert_eq!((offset_tool(&ws).picks(), ws.hover), (picked, None));
            assert_eq!((offset_tool(&ws).editing, ws.history.open), (Some(OffsetField::Faces), Some(step)));
        }
        agrees(&ws, step);
        assert_eq!((step_params(&ws, step), ws.session.undo_depth()), (was, depth));
        // An edge doesn't light up: a click takes no edge.
        let edge = ws.to_screen(glam::DVec3::new(10.0, 3.0, 0.0)).unwrap();
        assert!(matches!(ws.pick_at(edge), Some((Pick::Edge { .. }, _))));
        click_spot(&mut ws, edge);
        assert_eq!((offset_tool(&ws).picks(), ws.hover), (vec![bottom], None));
    }

    /// The triangles filled in the teal of a picked face, or fainter, as under the pointer.
    fn teal(ws: &Workspace, hovered: bool) -> Vec<[glam::DVec3; 3]> {
        use crate::workspace::viewport::scene::{ALIGN_TINT, BEFORE_HOVER_ALPHA};
        let tint = if hovered { ALIGN_TINT.with_alpha(BEFORE_HOVER_ALPHA) } else { ALIGN_TINT };
        let fill = |o| if let shapecraft_render::Overlay::Fill { tris, color } = o { (color == tint).then_some(tris) } else { None };
        ws.overlays().into_iter().filter_map(fill).flatten().collect()
    }

    fn area(tris: &[[glam::DVec3; 3]]) -> f64 {
        tris.iter().map(|[a, b, c]| (*b - *a).cross(*c - *a).length() / 2.0).sum()
    }

    /// The first body shows with the one from before the opened step, the larger of the two see-through.
    fn assert_see_through(ws: &Workspace) {
        let was = &before(ws).doc.bodies[0];
        let shown = ws.shown_doc();
        let stand_in = shown.body(Workspace::before_id(was.id)).expect("the body from before");
        assert!(stand_in.visible && Arc::ptr_eq(&stand_in.mesh, &was.mesh));
        let outer = if offset_tool(ws).distance < 0.0 { Workspace::before_id(was.id) } else { was.id };
        let tints: Vec<_> = ws.split_tints().into_iter().map(|(id, c)| (id, c.3)).collect();
        assert_eq!(tints, [(outer, 150)]);
        assert!(ws.scene_selection().is_empty());
    }

    fn hold_offset(ws: &mut Workspace, d: f64) {
        ws.tool =
            Tool::OffsetFace(super::super::tools::OffsetFaceTool { distance: d, dragging: Some((pos2(0.0, 0.0), 0.0)), ..offset_tool(ws) });
        settle(ws);
        assert!(ws.has_live_preview(), "no preview at {d}");
    }

    #[test]
    fn editing_face_looks_as_a_new_offset_let_go() {
        let pushed_in = || {
            offset_on(|s| {
                s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
                json!({"body": s.doc.bodies[0].id.0, "faces": [flat(s, glam::DVec3::Z)], "distance": -3})
            })
        };
        // How far the moved face reaches: a flat one up, a round one from its middle.
        let reaches = |round: bool, p: &glam::DVec3| if round { p.truncate().length() } else { p.z };
        let wall_area = std::f64::consts::PI * 10.0 * 20.0;
        for (name, (mut ws, step), round, old, new, old_area) in [
            ("pulled out", opened_offset(false), false, 20.0, 22.0, 400.0),
            ("pushed in", pushed_in(), false, 20.0, 17.0, 400.0),
            ("a rod", opened_round(false, Some("diameter"), json!(12)), true, 5.0, 6.0, wall_area),
            ("a hole", opened_round(true, Some("diameter"), json!(8)), true, 5.0, 4.0, wall_area),
        ] {
            let ctx = egui::Context::default();
            ws.show_history = true;
            let reach = |ws: &Workspace| {
                let shown = ws.shown_doc();
                if round { wall_radius(&shown, ws) } else { f64::from(top(&shown)) }
            };
            let green = |ws: &mut Workspace| {
                ws.refresh_step_look(&ctx);
                assert!(ws.shown_look().is_some_and(|(s, l)| s == step && !l.made.is_empty()), "{name}: green");
                assert!(ws.shown_doc().body(Workspace::before_id(ws.session.doc.bodies[0].id)).is_none(), "{name}");
                assert!(teal(ws, false).is_empty() && ws.split_tints().is_empty(), "{name}");
            };
            let old_face_teal = |ws: &Workspace| {
                let teal = teal(ws, false);
                assert!(teal.iter().flatten().all(|p| (reaches(round, p) - old).abs() < 1e-3), "{name}: only the old face");
                assert!((area(&teal) / old_area - 1.0).abs() < 0.02, "{name}: all of it once, {}", area(&teal));
            };
            green(&mut ws);
            offset_face::edit(&mut ws, OffsetField::Faces);
            ws.refresh_step_look(&ctx);
            assert!(ws.shown_look().is_none(), "{name}");
            assert_see_through(&ws);
            assert!((reach(&ws) - new).abs() < 1e-3, "{name}: {}", reach(&ws));
            old_face_teal(&ws);

            let further = offset_tool(&ws).distance * 1.5;
            hold_offset(&mut ws, further);
            assert_see_through(&ws);
            assert!((reach(&ws) - (old + (new - old) * 1.5)).abs() < 1e-3, "{name}, held: {}", reach(&ws));
            ws.hover = Some(offset_tool(&ws).picks()[0]);
            assert!(teal(&ws, false).is_empty() && teal(&ws, true).is_empty(), "{name}: nothing teal while held");
            ws.hover = None;
            pull_offset(&mut ws, further);
            ws.update_preview();
            assert!(!ws.has_live_preview());
            assert_see_through(&ws);
            assert!((reach(&ws) - (old + (new - old) * 1.5)).abs() < 1e-3, "{name}, let go: {}", reach(&ws));
            old_face_teal(&ws);

            offset_face::edit_end(&mut ws);
            step_tool(&mut ws);
            green(&mut ws);
        }
    }

    #[test]
    fn with_no_face_picked_the_body_before_is_plain() {
        let (mut ws, _) = opened_offset(false);
        let (body, side) = (before(&ws).doc.bodies[0].id, flat(before(&ws), glam::DVec3::X));
        let up = flat(before(&ws), glam::DVec3::Z);
        edit_faces(&mut ws, &[up]);
        ws.update_preview();
        assert!(offset_tool(&ws).picks().is_empty() && ws.arrow_handle().is_none());
        assert!((top(&ws.shown_doc()) - 20.0).abs() < 1e-4, "{}", top(&ws.shown_doc()));
        assert!(Arc::ptr_eq(&ws.shown_doc().bodies[0].mesh, &before(&ws).doc.bodies[0].mesh));
        assert!(ws.shown_doc().body(Workspace::before_id(body)).is_none());
        assert!(ws.growing().is_none() && ws.split_tints().is_empty() && ws.scene_selection().is_empty());
        assert!(teal(&ws, false).is_empty() && teal(&ws, true).is_empty());
        ws.hover = Some(Pick::Face { body, face: side });
        let lit = teal(&ws, true);
        assert!((area(&lit) - 400.0).abs() < 1e-3 && lit.iter().flatten().all(|p| (p.x - 20.0).abs() < 1e-4));
        assert!(teal(&ws, false).is_empty());
    }

    #[test]
    fn the_opposite_face_is_teal_while_it_is_edited() {
        let (mut ws, _) = opened_offset(true);
        offset_face::edit(&mut ws, OffsetField::Opposite);
        assert_see_through(&ws);
        let bottom_teal = |ws: &Workspace| {
            let teal = teal(ws, false);
            assert!((area(&teal) - 400.0).abs() < 1e-3 && teal.iter().flatten().all(|p| p.z.abs() < 1e-4));
        };
        bottom_teal(&ws);
        hold_offset(&mut ws, 5.0);
        assert_see_through(&ws);
        assert!(teal(&ws, false).is_empty());
        pull_offset(&mut ws, 5.0);
        assert_see_through(&ws);
        bottom_teal(&ws);
    }

    #[test]
    fn later_steps_and_hidden_bodies_stay_out_while_editing() {
        for just_opened in [false, true] {
            let (mut ws, step) = offset_on(|s| {
                for x in [0, 60] {
                    s.execute("primitive", &json!({"kind": "box", "at": [x, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
                }
                json!({"body": s.doc.bodies[0].id.0, "faces": [flat(s, glam::DVec3::Z)], "distance": 2})
            });
            let [body, other] = [0, 1].map(|k| ws.session.doc.bodies[k].id);
            let m = &ws.session.doc.bodies[0].mesh;
            let on_edge = |p: &[f32; 3]| (p[0] - 10.0).abs() < 1e-4 && (p[2] - 22.0).abs() < 1e-4;
            let edge = *m.edges.iter().zip(&m.edge_ids).find(|(l, _)| l.iter().all(on_edge)).unwrap().1;
            ws.session.execute("fillet", &json!({"body": body.0, "edges": [edge], "radius": 1})).unwrap();
            ws.session.execute("primitive", &json!({"kind": "box", "at": [0, 60, 0], "length": 5, "width": 5, "height": 5})).unwrap();
            let later = ws.session.doc.bodies[2].id;
            ws.session.execute("show_hide", &json!({"items": [other.0]})).unwrap();
            ws.session.selection.clear();
            if just_opened {
                let s = shapecraft_engine::Session::with_document(ws.session.kernel.clone(), ws.session.doc.clone(), None);
                ws = Workspace::new(s, crate::settings::Settings::default());
                ws.open_history_step(step);
            }
            step_tool(&mut ws);
            let has_corner = |ws: &Workspace, z: f64| {
                let corner = glam::DVec3::new(10.0, 10.0, z);
                let shown = ws.shown_doc();
                let points = &shown.body(body).unwrap().mesh.positions;
                points.iter().any(|p| glam::Vec3::from(*p).as_dvec3().distance(corner) < 1e-3)
            };
            let others_out = |ws: &Workspace| {
                for doc in [ws.shown_doc(), ws.pick_doc()] {
                    assert!(!doc.body(other).unwrap().visible, "hidden");
                    assert!(doc.body(later).is_none(), "made later");
                }
            };
            assert!(!has_corner(&ws, 22.0), "filleted");
            offset_face::edit(&mut ws, OffsetField::Faces);
            assert!(has_corner(&ws, 22.0), "as the step left it");
            assert_see_through(&ws);
            others_out(&ws);
            hold_offset(&mut ws, 5.0);
            assert!(has_corner(&ws, 25.0) && (top(&ws.shown_doc()) - 25.0).abs() < 1e-4);
            assert_see_through(&ws);
            others_out(&ws);
            pull_offset(&mut ws, 5.0);
            ws.update_preview();
            assert!(has_corner(&ws, 25.0));
            others_out(&ws);
            // With no face picked too.
            let up = flat(before(&ws), glam::DVec3::Z);
            edit_faces(&mut ws, &[up]);
            others_out(&ws);
            offset_face::edit_end(&mut ws);
            step_tool(&mut ws);
            assert!(!has_corner(&ws, 25.0), "the fillet is back");
            assert!(ws.shown_doc().body(later).is_some() && !ws.shown_doc().body(other).unwrap().visible);
        }
    }

    #[test]
    fn a_body_hidden_while_its_face_is_edited_leaves_nothing_behind() {
        for how in ["itself", "its folder", "isolation"] {
            let (mut ws, _) =
                opened_offset_of(|s| json!({"body": s.doc.bodies[0].id.0, "faces": [flat(s, glam::DVec3::Z)], "distance": 2}));
            let [body, other] = [0, 1].map(|k| ws.session.doc.bodies[k].id);
            if how == "its folder" {
                ws.run("new_folder", json!({"items": [body.0]})).unwrap();
                step_tool(&mut ws);
            }
            offset_face::edit(&mut ws, OffsetField::Faces);
            assert_see_through(&ws);
            assert!(!teal(&ws, false).is_empty());
            match how {
                "itself" => drop(ws.run("show_hide", json!({"items": [body.0]})).unwrap()),
                "its folder" => {
                    let folder = ws.session.doc.folders[0].id;
                    ws.run("show_hide", json!({"items": [folder.0]})).unwrap();
                }
                _ => {
                    ws.isolated_before = ws.session.doc.next_id();
                    ws.isolated = Some(vec![other]);
                }
            }
            step_tool(&mut ws);
            assert_eq!(offset_tool(&ws).editing, Some(OffsetField::Faces), "{how}");
            let shown = ws.shown_doc();
            let left: Vec<_> = shown.bodies.iter().map(|b| b.id).filter(|id| shown.item_shown(*id)).collect();
            assert_eq!(left, [other], "{how}");
            assert!(teal(&ws, false).is_empty(), "{how}");
        }
    }

    #[test]
    fn a_picture_hidden_now_is_hidden_in_the_model_before() {
        let image = |visible| shapecraft_doc::RefImage {
            id: ItemId(7),
            name: "Image 01".into(),
            plane: shapecraft_doc::SketchPlane::from_normal(glam::DVec3::ZERO, glam::DVec3::Z).unwrap(),
            size: glam::DVec2::ONE,
            opacity: 1.0,
            visible,
            ext: "png".into(),
            file: Arc::default(),
            pixels: Arc::default(),
        };
        let doc = |visible| {
            let mut d = shapecraft_doc::Document::default();
            d.images.push(image(visible));
            d
        };
        let mut before = doc(true);
        shown_as_now(&mut before, &doc(false));
        assert!(!before.images[0].visible);
    }

    /// What the view draws in a frame, up to where the opened step's card comes after it.
    fn view_frame(ctx: &egui::Context, ws: &mut Workspace) {
        let screen = Rect::from_min_size(egui::Pos2::ZERO, vec2(1400.0, 900.0));
        let input = egui::RawInput { screen_rect: Some(screen), time: Some(ws.now + 0.1), ..Default::default() };
        let mut out = ctx.run_ui(input, |ui| {
            ws.now += 0.1;
            ws.view_rect = screen;
            ws.poll_working(ctx);
            ws.update_preview();
            ws.viewport(ui, None);
        });
        out.textures_delta.clear();
    }

    #[test]
    fn a_slow_pull_shows_no_old_size_when_it_lands() {
        let (mut ws, _) = opened_offset(false);
        let ctx = egui::Context::default();
        offset_face::edit(&mut ws, OffsetField::Faces);
        hold_offset(&mut ws, 5.0);
        ws.heavy_wait = std::time::Duration::ZERO;
        ws.tool = Tool::OffsetFace(super::super::tools::OffsetFaceTool { dragging: None, ..offset_tool(&ws) });
        ws.commit_tool();
        assert!(ws.working.is_some(), "it goes on in the background");
        let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            view_frame(&ctx, &mut ws);
            assert!((top(&ws.shown_doc()) - 25.0).abs() < 1e-4, "{}, landed: {}", top(&ws.shown_doc()), ws.working.is_none());
            assert_see_through(&ws);
            if ws.working.is_none() {
                break;
            }
            assert!(std::time::Instant::now() < until);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        // An undo from outside the view.
        ws.heavy_wait = std::time::Duration::from_secs(20);
        ws.run("undo", json!({})).unwrap();
        assert!((top(&ws.shown_doc()) - 22.0).abs() < 1e-4, "not even before the tool follows: {}", top(&ws.shown_doc()));
        view_frame(&ctx, &mut ws);
        assert_eq!(ws.card.tool_after.as_ref().map(|(made_from, _)| *made_from), Some(ws.session.content_revision));
        assert!((top(&ws.shown_doc()) - 22.0).abs() < 1e-4, "{}", top(&ws.shown_doc()));
        assert_eq!(offset_tool(&ws).editing, Some(OffsetField::Faces));
    }

    #[test]
    fn faces_picked_again_show_once_the_step_has_them() {
        for from_none in [false, true] {
            let (mut ws, _) =
                opened_offset_of(|s| json!({"body": s.doc.bodies[0].id.0, "faces": [flat(s, glam::DVec3::Z)], "distance": 2}));
            let ctx = egui::Context::default();
            let [body, other] = [0, 1].map(|k| ws.session.doc.bodies[k].id);
            let up = flat(before(&ws), glam::DVec3::Z);
            offset_face::edit(&mut ws, OffsetField::Faces);
            if from_none {
                edit_faces(&mut ws, &[up]);
            }
            let cylinder = before(&ws).doc.body(other).unwrap().shape.clone();
            let its_top = (0..3).find(|&f| ws.session.kernel.face_plane(&cylinder, f).unwrap().is_some_and(|p| p.normal.z > 0.99)).unwrap();
            // The body that shows changed, the teal and the stand-in are those of one step.
            let shows = |ws: &Workspace, changed: ItemId, x: std::ops::Range<f64>| {
                let shown = ws.shown_doc();
                let high = |b: ItemId| shown.body(b).unwrap().mesh.positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
                for b in [body, other] {
                    assert_eq!(shown.body(Workspace::before_id(b)).is_some(), b == changed, "{b:?}");
                    assert!((high(b) - if b == changed { 22.0 } else { 20.0 }).abs() < 1e-4, "{b:?}: {}", high(b));
                }
                assert_eq!(ws.split_tints().iter().map(|t| t.0).collect::<Vec<_>>(), [changed]);
                let teal = teal(ws, false);
                assert!(!teal.is_empty() && teal.iter().flatten().all(|p| x.contains(&p.x)));
            };
            ws.heavy_wait = std::time::Duration::ZERO;
            offset_face::edit_click(&mut ws, Some(Pick::Face { body: other, face: its_top }));
            assert!(ws.working.is_some(), "it goes on in the background");
            let until = std::time::Instant::now() + std::time::Duration::from_secs(20);
            while ws.working.is_some() {
                shows(&ws, body, -11.0..11.0);
                assert!(std::time::Instant::now() < until);
                view_frame(&ctx, &mut ws);
            }
            shows(&ws, other, 49.0..71.0);
        }
    }

    #[test]
    fn paint_stays_while_an_offsets_faces_are_edited() {
        let (mut ws, step) = offset_on(|s| {
            for x in [0, 60] {
                s.execute("primitive", &json!({"kind": "box", "at": [x, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
            }
            json!({"body": s.doc.bodies[0].id.0, "faces": [flat(s, glam::DVec3::Z)], "distance": 2})
        });
        let [body, other] = [0, 1].map(|k| ws.session.doc.bodies[k].id);
        let run = |ws: &mut Workspace, id: &str, p: Value| ws.session.execute(id, &p).unwrap().value;
        // A later step cuts a corner off, which numbers the faces anew.
        run(&mut ws, "primitive", json!({"kind": "box", "at": [-10, 10, 0], "length": 6, "width": 6, "height": 40, "result": "subtract"}));
        let m = &ws.session.doc.bodies[0].mesh;
        let on_edge = |p: &[f32; 3]| (p[0] - 10.0).abs() < 1e-4 && (p[2] - 22.0).abs() < 1e-4;
        let edge = *m.edges.iter().zip(&m.edge_ids).find(|(l, _)| l.iter().all(on_edge)).unwrap().1;
        run(&mut ws, "fillet", json!({"body": body.0, "edges": [edge], "radius": 1}));

        let dir = std::env::temp_dir().join(format!("shapecraft-offset-paint-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let picture = dir.join("logo.png");
        std::fs::write(&picture, shapecraft_doc::RefImage::one_pixel([1.0, 0.0, 0.0]).unwrap()).unwrap();
        let wood = run(&mut ws, "import_material", json!({"path": picture}))["image"].clone();
        let logo = run(&mut ws, "import_decal", json!({"path": picture}))["image"].clone();
        run(
            &mut ws,
            "set_appearance",
            json!({"items": [body.0], "appearance": {"name": "Red", "color": [1, 0, 0], "metal": 0, "gloss": 0}}),
        );
        run(&mut ws, "set_appearance", json!({"items": [other.0], "custom": wood}));
        let (top, front) = (flat_at(&ws.session, glam::DVec3::Z, 22.0), flat_at(&ws.session, glam::DVec3::NEG_Y, 10.0));
        let (side, round) = (flat_at(&ws.session, glam::DVec3::X, 10.0), its_wall(&ws.session)[0]);
        let notch = flat_at(&ws.session, glam::DVec3::NEG_X, 7.0);
        // One of each on a face the later steps made.
        for (face, color) in [(top, [0.0, 1.0, 0.0]), (side, [0.0, 0.0, 1.0]), (round, [1.0, 1.0, 0.0]), (notch, [0.0, 1.0, 1.0])] {
            run(&mut ws, "set_face_color", json!({"body": body.0, "faces": [face], "color": color}));
        }
        for (face, point) in [(top, [0, 0, 22]), (front, [0, -10, 5]), (notch, [-7, 9, 5])] {
            run(&mut ws, "place_decal", json!({"image": logo, "body": body.0, "face": face, "point": point}));
        }
        run(&mut ws, "visual_settings", json!({"sunlight": 1.5}));
        ws.session.selection.clear();
        step_tool(&mut ws);

        let normal = |ws: &Workspace, b: &shapecraft_doc::Body, face: u32| {
            ws.session.kernel.face_plane(&b.shape, face).unwrap().map(|p| p.normal.round().as_ivec3().to_array())
        };
        let painted = |ws: &Workspace, b: &shapecraft_doc::Body| {
            let mut all: Vec<_> = b.face_colors.iter().map(|(f, c)| (normal(ws, b, *f), c.map(|c| c as i32))).collect();
            all.sort_unstable();
            all
        };
        let kept = [(Some([0, 0, 1]), [0, 1, 0]), (Some([1, 0, 0]), [0, 0, 1])];
        let check = |ws: &Workspace, name: &str| {
            let (shown, now) = (ws.shown_doc(), &ws.session.doc);
            for id in [body, other] {
                assert_eq!(shown.body(id).unwrap().appearance, now.body(id).unwrap().appearance, "{name}");
            }
            assert!(shown.body(other).unwrap().appearance.as_ref().unwrap().texture.is_some());
            assert!(shown.decal_images == now.decal_images && !shown.decal_images.is_empty(), "{name}: pictures");
            assert_eq!(shown.visual, now.visual, "{name}");
            let part = shown.body(body).unwrap();
            assert_eq!(painted(ws, part), kept, "{name}");
            let decals: Vec<_> = shown.decals.iter().map(|d| (normal(ws, part, d.face), d.center.round().as_ivec3().to_array())).collect();
            assert_eq!(decals, [(Some([0, 0, 1]), [0, 0, 22]), (Some([0, -1, 0]), [0, -10, 5])], "{name}: decals");
            if let Some(was) = shown.body(Workspace::before_id(body)) {
                assert_eq!(was.appearance, part.appearance, "{name}: before");
                assert_eq!(painted(ws, was), kept, "{name}: before");
            }
        };
        let was = (painted(&ws, &ws.session.doc.bodies[0]), ws.session.doc.decals.clone());
        assert_eq!((was.0.len(), was.1.len()), (4, 3));
        assert_ne!(top, flat(before(&ws), glam::DVec3::Z), "the later steps numbered the faces anew");
        let models = [&before(&ws).doc, &ws.card.tool_after.as_ref().unwrap().1];
        assert!(
            models.iter().all(|m| m.decals.is_empty() && m.bodies.iter().all(|b| b.face_colors.is_empty())),
            "nothing is carried before it shows"
        );
        offset_face::edit(&mut ws, OffsetField::Faces);
        assert_see_through(&ws);
        check(&ws, "edited");
        for d in [5.0, 45.0] {
            hold_offset(&mut ws, d);
            check(&ws, "held");
            pull_offset(&mut ws, d);
            ws.update_preview();
            assert!(!ws.has_live_preview());
            check(&ws, "let go");
        }
        let up = flat(before(&ws), glam::DVec3::Z);
        edit_faces(&mut ws, &[up]);
        assert!(offset_tool(&ws).picks().is_empty());
        check(&ws, "no face picked");
        offset_face::edit_end(&mut ws);
        step_tool(&mut ws);
        assert_eq!(ws.history.open, Some(step));
        assert_eq!(painted(&ws, &ws.shown_doc().bodies[0]), was.0);
        // The body is taller than the corner that was cut now, which numbers the faces anew: each decal is on its own.
        let shown = ws.shown_doc();
        let on = |d: &shapecraft_doc::Decal| normal(&ws, &shown.bodies[0], d.face);
        assert_eq!(shown.decals.iter().map(on).collect::<Vec<_>>(), [Some([0, 0, 1]), Some([0, -1, 0]), Some([-1, 0, 0])]);
        let but_face = |d: &shapecraft_doc::Decal| shapecraft_doc::Decal { face: 0, ..d.clone() };
        assert!(shown.decals.iter().map(but_face).eq(was.1.iter().map(but_face)));
        // (Rebuilding the History reads the material's picture again.)
        std::fs::remove_dir_all(&dir).unwrap();
    }
}

/// The model before an opened step comes from the background: what starts, what waits and what is dropped.
#[cfg(test)]
#[allow(clippy::unwrap_used)]
pub(in crate::workspace) mod background_tests {
    use super::*;
    use crate::workspace::history::Job;
    use shapecraft_engine::Session;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn session() -> Session {
        Session::new(Arc::new(shapecraft_kernel_occt::OcctKernel::new()), "Background")
    }

    /// A workspace whose job is over before it goes: the test process can end right after, and its exit handlers can't
    /// run while a thread is in the kernel.
    pub(in crate::workspace) struct Opened(Workspace);

    impl std::ops::Deref for Opened {
        type Target = Workspace;
        fn deref(&self) -> &Workspace {
            &self.0
        }
    }

    impl std::ops::DerefMut for Opened {
        fn deref_mut(&mut self) -> &mut Workspace {
            &mut self.0
        }
    }

    impl Drop for Opened {
        fn drop(&mut self) {
            self.session.stop_rebuilds();
            wait_for_job(self);
        }
    }

    /// The project saved and loaded again: no models are kept after its steps. `change` works on the loaded document.
    pub(in crate::workspace) fn just_opened(mut s: Session, change: impl FnOnce(&mut shapecraft_doc::Document)) -> Opened {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("shapecraft-just-opened-{}-{n}", std::process::id()));
        s.execute("save", &json!({"path": dir.to_string_lossy()})).unwrap();
        let mut doc = shapecraft_doc::project::load(s.kernel.as_ref(), &dir).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        change(&mut doc);
        let mut ws = Workspace::new(Session::with_document(s.kernel.clone(), doc, None), crate::settings::Settings::default());
        ws.show_history = true;
        ws.heavy_wait = Duration::ZERO;
        Opened(ws)
    }

    /// A 20 × 20 × 10 block with a rounded edge (step 2) and a small box beside it, repeated along X by the last step.
    pub(in crate::workspace) fn patterned() -> Session {
        let mut s = session();
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
        let sketch = s.active_sketch.unwrap().0;
        let block = s.execute("extrude", &json!({"sketch": sketch, "region": 0, "distance": 10})).unwrap().value["body"].clone();
        s.active_sketch = None;
        s.execute("fillet", &json!({"body": block, "radius": 2, "edges": [0]})).unwrap();
        s.execute("primitive", &json!({"kind": "box", "at": [0, 40, 0], "length": 4, "width": 4, "height": 4})).unwrap();
        let small = s.doc.bodies.last().unwrap().id.0;
        s.execute("pattern", &json!({"items": [small], "direction": [1, 0, 0], "spacing": 10, "count": 3})).unwrap();
        s.selection.clear();
        s
    }

    pub(in crate::workspace) fn patterned_opened() -> Opened {
        just_opened(patterned(), |_| {})
    }

    pub(in crate::workspace) fn last_step(ws: &Workspace) -> usize {
        ws.session.all_steps().len() - 1
    }

    /// The step card's part of a frame.
    pub(in crate::workspace) fn frame(ws: &mut Workspace) {
        step_tool(ws);
        sync_circular_step(ws);
        sync_linear_step(ws);
        sync_rotate_step(ws);
        say_no_model(ws);
    }

    /// A whole frame's work on the history, in the window's order: the view first, then the step's card.
    fn whole_frame(ws: &mut Workspace) {
        ws.refresh_step_look(&egui::Context::default());
        frame(ws);
    }

    pub(in crate::workspace) fn wait_for_job(ws: &mut Workspace) {
        let until = Instant::now() + Duration::from_secs(30);
        while ws.job_running().is_some() {
            assert!(Instant::now() < until, "the job never ended");
            std::thread::sleep(Duration::from_millis(2));
            ws.take_job(&egui::Context::default());
        }
    }

    fn job(ws: &Workspace) -> Option<Job> {
        ws.job_running().map(|(job, _)| *job)
    }

    #[test]
    fn opening_a_step_replays_nothing_on_this_thread() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        ws.open_history_step(step);
        let _ = shapecraft_engine::replay_steps_run();
        frame(&mut ws);
        assert_eq!(shapecraft_engine::replay_steps_run(), 0);
        assert_eq!(job(&ws), Some(Job::Before(step)));
        assert_eq!(ws.waiting_step().map(|(i, _)| i), Some(step));
        wait_for_job(&mut ws);
        frame(&mut ws);
        assert_eq!(shapecraft_engine::replay_steps_run(), 0);
        assert!(matches!(ws.tool, Tool::Pattern(_)), "the handles come when the model lands");
        assert!(ws.waiting_step().is_none());
    }

    /// Every kind of step whose tool works on the model before it gets it from the background.
    #[test]
    fn each_kind_that_needs_the_model_before_it_waits_for_it() {
        let block = |s: &mut Session| {
            s.execute("primitive", &json!({"kind": "box", "at": [20, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
            s.doc.bodies[0].id.0
        };
        for kind in ["fillet", "chamfer", "shell", "pattern", "pattern_circular", "rotate"] {
            let mut s = session();
            let body = block(&mut s);
            let params = match kind {
                "fillet" => json!({"body": body, "radius": 1, "edges": [0]}),
                "chamfer" => json!({"body": body, "distance": 1, "edges": [0]}),
                "shell" => json!({"body": body, "thickness": 1, "faces": [0]}),
                "pattern" => json!({"items": [body], "direction": [0, 1, 0], "spacing": 20, "count": 2}),
                "pattern_circular" => json!({"items": [body], "origin": [0, 0, 0], "axis": [0, 0, 1], "count": 4}),
                _ => json!({"items": [body], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 10, "tool": "axis"}),
            };
            s.execute(kind, &params).unwrap();
            s.selection.clear();
            let mut ws = just_opened(s, |_| {});
            let step = last_step(&ws);
            ws.open_history_step(step);
            ws.refresh_step_look(&egui::Context::default());
            assert_eq!(job(&ws), None, "{kind}: the look's rebuild doesn't go first");
            frame(&mut ws);
            assert_eq!(job(&ws), Some(Job::Before(step)), "{kind}");
            wait_for_job(&mut ws);
            frame(&mut ws);
            assert_eq!(ws.tool.opened_step().map(|(i, _)| i), Some(step), "{kind}");
        }
    }

    #[test]
    fn only_one_job_runs_at_a_time() {
        let mut ws = patterned_opened();
        assert!(ws.start_job(Job::Models));
        assert!(!ws.start_job(Job::Touches));
        assert!(!ws.start_job(Job::Before(2)));
        assert_eq!(job(&ws), Some(Job::Models));
    }

    /// A step opened while another job runs keeps waiting since it was opened, and gets its handles.
    #[test]
    fn a_step_opened_during_another_job_gets_its_handles() {
        for other in [Job::Models, Job::Touches, Job::Before(2)] {
            let mut ws = patterned_opened();
            let step = last_step(&ws);
            assert!(ws.start_job(other));
            ws.open_history_step(step);
            frame(&mut ws);
            let (waits, since) = ws.waiting_step().unwrap();
            assert_eq!((waits, job(&ws)), (step, Some(other)));
            wait_for_job(&mut ws);
            // Its own job, unless the one that ended left its model.
            frame(&mut ws);
            if let Some((_, now)) = ws.waiting_step() {
                assert_eq!(now, since, "{other:?}: one wait");
            }
            wait_for_job(&mut ws);
            frame(&mut ws);
            assert!(matches!(ws.tool, Tool::Pattern(_)), "{other:?}");
            assert!(ws.waiting_step().is_none(), "{other:?}");
        }
    }

    /// The model before the open step is made first; the models after every step go on from there.
    #[test]
    fn the_open_steps_model_comes_before_the_whole_history() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        ws.open_history_step(step);
        whole_frame(&mut ws);
        assert_eq!(job(&ws), Some(Job::Before(step)));
        wait_for_job(&mut ws);
        whole_frame(&mut ws);
        assert!(matches!(ws.tool, Tool::Pattern(_)));
        assert_eq!(job(&ws), Some(Job::Models));
        assert!(ws.session.model_before(step).is_some(), "it starts from the models kept on the way");
        wait_for_job(&mut ws);
        assert!(ws.session.step_result(step).is_some());
    }

    #[test]
    fn a_step_that_needs_no_earlier_model_doesnt_hold_the_rebuild_up() {
        let mut ws = patterned_opened();
        ws.open_history_step(1);
        assert_eq!(ws.session.all_steps()[1].kind, "extrude");
        whole_frame(&mut ws);
        assert_eq!(job(&ws), Some(Job::Models));
        assert!(matches!(ws.tool, Tool::Extrude(_)) && ws.waiting_step().is_none());
    }

    /// A model that can't be made is asked for once per revision, ends the wait and lets the other jobs run.
    #[test]
    fn a_step_whose_model_cant_be_made_waits_no_longer() {
        let mut ws = just_opened(patterned(), |doc| doc.history[0].entries.clear());
        let step = last_step(&ws);
        ws.open_history_step(step);
        whole_frame(&mut ws);
        assert_eq!(job(&ws), Some(Job::Before(step)));
        assert!(!ws.model_before_failed(step), "not known yet");
        wait_for_job(&mut ws);
        assert!(ws.model_before_failed(step) && ws.waiting_step().is_none());
        whole_frame(&mut ws);
        assert_eq!(job(&ws), Some(Job::Models), "the rebuild isn't held up");
        for _ in 0..4 {
            wait_for_job(&mut ws);
            whole_frame(&mut ws);
            assert_ne!(job(&ws), Some(Job::Before(step)), "not tried again at this revision");
        }
        assert_eq!(job(&ws), None, "nothing goes on starting");
        assert!(matches!(ws.tool, Tool::Idle) && ws.model_before_failed(step));
    }

    #[test]
    fn a_model_made_for_an_older_history_is_dropped() {
        let mut ws = patterned_opened();
        // (A project just opened has nothing to undo.)
        ws.session.execute("primitive", &json!({"kind": "box", "at": [0, 80, 0]})).unwrap();
        let step = last_step(&ws) - 1;
        ws.history.open = Some(step);
        assert!(ws.model_before_ready(step).is_none());
        assert!(ws.waiting_step().is_some());
        ws.session.execute("undo", &json!({})).unwrap();
        assert!(ws.waiting_step().is_none(), "the history changed");
        wait_for_job(&mut ws);
        assert!(!ws.model_before_failed(step));
        assert!(matches!(ws.tool, Tool::Idle));
    }

    /// The failure of a rebuild for an older history says nothing about this one.
    #[test]
    fn a_failure_for_an_older_history_is_dropped() {
        let mut ws = just_opened(patterned(), |doc| doc.history[0].entries.clear());
        let step = last_step(&ws);
        assert!(ws.model_before_ready(step).is_none());
        ws.session.execute("primitive", &json!({"kind": "box", "at": [0, 80, 0]})).unwrap();
        wait_for_job(&mut ws);
        assert!(!ws.model_before_failed(step));
    }

    /// A step added while the rebuild runs: what it made for the steps before is kept.
    #[test]
    fn a_rebuild_is_kept_when_a_step_is_added_meanwhile() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        assert!(ws.start_job(Job::Models));
        ws.session.execute("primitive", &json!({"kind": "box", "at": [0, 80, 0]})).unwrap();
        assert!(ws.session.model_before(step).is_none());
        wait_for_job(&mut ws);
        assert!(ws.session.model_before(step).is_some());
    }

    #[test]
    fn closing_the_step_ends_its_wait() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        ws.open_history_step(step);
        frame(&mut ws);
        let (_, first) = ws.waiting_step().unwrap();
        ws.history.open = None;
        assert!(ws.waiting_step().is_none());
        ws.take_job(&egui::Context::default());
        frame(&mut ws);
        ws.open_history_step(step);
        frame(&mut ws);
        // (Unless the model came in between.)
        assert!(ws.waiting_step().is_none_or(|(_, since)| since > first), "a new wait");
    }

    /// A sketch on a face saved without its plane, then an extrude, a fillet and a chamfer, just opened: the models made
    /// don't fit the history as saved.
    fn unfitting_opened() -> Opened {
        let mut s = session();
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 10})).unwrap();
        let body = s.doc.bodies[0].id;
        let shape = s.doc.bodies[0].shape.clone();
        let top = (0..s.kernel.face_count(&shape).unwrap())
            .find(|f| s.kernel.face_plane(&shape, *f).unwrap().is_some_and(|p| p.normal.z > 0.9))
            .unwrap();
        s.execute("sketch", &json!({"body": body.0, "face": top})).unwrap();
        s.execute("rectangle", &json!({"corner": [-4, -4], "opposite": [4, 4]})).unwrap();
        let sketch = s.active_sketch.unwrap().0;
        let block =
            s.execute("extrude", &json!({"sketch": sketch, "region": 0, "distance": 5, "result": "new"})).unwrap().value["body"].clone();
        s.active_sketch = None;
        s.execute("fillet", &json!({"body": body.0, "radius": 1, "edges": [0]})).unwrap();
        s.execute("chamfer", &json!({"body": block, "distance": 1, "edges": [0]})).unwrap();
        s.selection.clear();
        just_opened(s, |doc| {
            let e = doc.history[1].entries.first_mut().unwrap();
            assert!(e.command == "sketch" && e.params.get("body").is_some());
            e.params.as_object_mut().unwrap().remove("at");
        })
    }

    /// Models that don't fit the history as saved still hand over the one before the step, by its place, once.
    #[test]
    fn a_step_after_a_sketch_saved_without_its_plane_gets_its_handles() {
        let mut ws = unfitting_opened();
        let step = last_step(&ws);
        ws.open_history_step(step);
        frame(&mut ws);
        wait_for_job(&mut ws);
        frame(&mut ws);
        assert!(ws.tool.opened_step().is_some());
        assert!(ws.session.model_before(step).is_none(), "its models don't fit the history");
        for _ in 0..3 {
            assert!(ws.model_before_ready(step).is_some());
            assert_eq!(job(&ws), None, "handed over once, not made again");
        }
    }

    /// Models that don't fit the history give the open step no look however often they're made: once its earlier model is
    /// there they aren't made again, and a click waits for nothing.
    #[test]
    fn an_open_step_doesnt_wait_for_a_look_its_models_cant_give() {
        let mut ws = unfitting_opened();
        let step = last_step(&ws);
        ws.open_history_step(step);
        frame(&mut ws);
        assert_eq!(job(&ws), Some(Job::Before(step)));
        wait_for_job(&mut ws);
        for _ in 0..3 {
            frame(&mut ws);
            ws.refresh_step_look(&egui::Context::default());
            assert_ne!(job(&ws), Some(Job::Models));
        }
        assert!(ws.tool.opened_step().is_some());
        assert!(!ws.look_to_come(step));
    }

    /// The models a hovered row had made serve the steps opened after it, though they don't fit the history: it isn't
    /// replayed again.
    #[test]
    fn a_step_hovered_then_opened_replays_the_history_once() {
        let mut ws = unfitting_opened();
        let step = last_step(&ws);
        ws.history.hovered = Some((step, ws.now));
        ws.refresh_step_look(&egui::Context::default());
        assert_eq!(job(&ws), Some(Job::Models));
        ws.open_history_step(step);
        frame(&mut ws);
        assert_eq!(ws.waiting_step().map(|(i, _)| i), Some(step));
        wait_for_job(&mut ws);
        assert!(ws.session.model_before(step).is_none(), "its models don't fit the history");
        for step in [step, step - 1] {
            ws.open_history_step(step);
            // (The first frame puts the other step's tool away.)
            for _ in 0..2 {
                frame(&mut ws);
                assert_eq!(job(&ws), None, "nothing is made again");
            }
            assert_eq!(ws.tool.opened_step().map(|(i, _)| i), Some(step));
            assert!(ws.waiting_step().is_none());
        }
    }

    /// Models made for the history as it was before a change don't serve, whether they came before the change or after.
    #[test]
    fn models_that_dont_fit_go_when_the_history_changes() {
        for lands_first in [true, false] {
            let mut ws = unfitting_opened();
            let step = last_step(&ws);
            assert!(ws.start_job(Job::Models));
            if lands_first {
                wait_for_job(&mut ws);
                assert!(ws.model_before_made(step).is_some());
            }
            forget_models(&mut ws, |doc| doc.history[0].entries[0].params["height"] = json!(12));
            wait_for_job(&mut ws);
            assert!(ws.model_before_made(step).is_none());
            assert!(ws.model_before_ready(step).is_none());
            assert_eq!(job(&ws), Some(Job::Before(step)));
            wait_for_job(&mut ws);
            let doc = ws.model_before_ready(step).unwrap();
            let top = doc.bodies[0].mesh.positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
            assert!((top - 12.0).abs() < 1e-3, "{top}");
        }
    }

    /// Only the models after the first 256 steps are kept: the one before a later step is handed over on its own.
    #[test]
    fn a_step_past_the_models_kept_gets_its_handles() {
        let (ws, _) = chamfered_opened();
        let s = ws.session.fork();
        let mut ws = just_opened(s, |doc| {
            let mut idle = doc.history[1].clone();
            idle.suppressed = true;
            doc.history.splice(2..2, std::iter::repeat_n(idle, 256));
        });
        let step = last_step(&ws);
        ws.open_history_step(step);
        frame(&mut ws);
        wait_for_job(&mut ws);
        frame(&mut ws);
        assert_eq!(ws.tool.opened_step().map(|(i, _)| i), Some(step));
        assert!(ws.model_before_ready(step).is_some());
        assert_eq!(job(&ws), None, "handed over once, not made again");
    }

    /// Cancel while the model is made again after an edit takes the edit back, as Escape does once the handles are there.
    #[test]
    fn cancel_while_waiting_after_an_edit_takes_the_edit_back() {
        let (mut ws, step) = chamfered_opened();
        ws.open_history_step(step);
        frame(&mut ws);
        wait_for_job(&mut ws);
        frame(&mut ws);
        let (was, undo) = (params(&ws, step), ws.session.undo_depth());
        apply(&mut ws, Source::Step(step), "distance", json!(2.0));
        wait_for_edit(&mut ws);
        assert_eq!((params(&ws, step)["distance"].as_f64(), ws.session.undo_depth()), (Some(2.0), undo + 1));
        ws.cancel_opening();
        assert_eq!((params(&ws, step), ws.session.undo_depth(), ws.history.open), (was, undo, None));
    }

    /// The Print workspace has no step handles: a model that comes there waits for the way back.
    #[test]
    fn a_step_gets_its_handles_after_print_not_in_it() {
        let (mut ws, step) = chamfered_opened();
        ws.open_history_step(step);
        frame(&mut ws);
        ws.printing = true;
        wait_for_job(&mut ws);
        frame(&mut ws);
        assert!(matches!(ws.tool, Tool::Idle));
        ws.printing = false;
        frame(&mut ws);
        assert_eq!(ws.tool.opened_step().map(|(i, _)| i), Some(step));
    }

    /// A step from an older version later in the history doesn't keep an earlier one from opening.
    #[test]
    fn a_step_opens_though_a_later_one_cant_be_replayed() {
        let mut ws = just_opened(patterned(), |doc| {
            let last = doc.history.len() - 1;
            doc.history[last].entries.clear();
        });
        let step = ws.session.all_steps().iter().position(|h| h.kind == "fillet").unwrap();
        ws.open_history_step(step);
        frame(&mut ws);
        wait_for_job(&mut ws);
        frame(&mut ws);
        assert!(matches!(ws.tool, Tool::Fillet(_)));
    }

    /// An opened pattern whose model has to be made again: an undo rebuilds the tool when it comes, without
    /// touching the step meanwhile.
    #[test]
    fn an_open_steps_tool_is_built_again_when_its_model_comes() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        ws.open_history_step(step);
        frame(&mut ws);
        wait_for_job(&mut ws);
        frame(&mut ws);
        assert!(matches!(ws.tool, Tool::Pattern(_)));
        forget_models(&mut ws, |doc| doc.history[step].entries[0].params["count"] = json!(5));
        frame(&mut ws);
        assert_eq!(job(&ws), Some(Job::Before(step)));
        assert_eq!(ws.waiting_step().map(|(i, _)| i), Some(step));
        frame(&mut ws);
        wait_for_job(&mut ws);
        frame(&mut ws);
        assert!(matches!(&ws.tool, Tool::Pattern(t) if t.dirs.iter().any(|d| d.count == 5)), "built again from the step");
        assert_eq!(ws.session.undo_depth(), 0, "the step itself is left alone");
        assert!(ws.waiting_step().is_none());
    }

    /// The same history at a new revision, as `change` leaves it, with no models kept.
    pub(in crate::workspace) fn forget_models(ws: &mut Workspace, change: impl FnOnce(&mut shapecraft_doc::Document)) {
        let mut doc = ws.session.doc.clone();
        change(&mut doc);
        let mut fresh = Session::with_document(ws.session.kernel.clone(), doc, None);
        fresh.revision = ws.session.revision + 1;
        fresh.content_revision = ws.session.content_revision + 1;
        ws.session = fresh;
    }

    /// Two boxes, an edge of the first one chamfered by the last step, just opened.
    fn chamfered_opened() -> (Opened, usize) {
        let mut s = session();
        for x in [0, 40] {
            s.execute("primitive", &json!({"kind": "box", "at": [x, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
        }
        let body = s.doc.bodies[0].id.0;
        s.execute("chamfer", &json!({"body": body, "distance": 1, "edges": [0]})).unwrap();
        s.selection.clear();
        let ws = just_opened(s, |_| {});
        let step = last_step(&ws);
        (ws, step)
    }

    pub(in crate::workspace) fn params(ws: &Workspace, step: usize) -> Value {
        ws.session.all_steps()[step].entries[0].params.clone()
    }

    /// The Type a chamfer step's card shows.
    fn shown_type(ws: &Workspace, step: usize) -> &'static str {
        let (_, rows, _) = step_rows(ws, step).unwrap();
        rows.iter().find_map(|r| if let Row::Choice("Type", _, shown, _) = r { Some(*shown) } else { None }).unwrap()
    }

    /// Lets an edit that went to the background land.
    fn wait_for_edit(ws: &mut Workspace) {
        let until = Instant::now() + Duration::from_secs(30);
        while ws.poll_working(&egui::Context::default()) {
            assert!(Instant::now() < until, "the edit never ended");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Two-Distance needs the face its first distance runs along: until the model that has it comes, the step stays as
    /// it was, on its card too. Then it becomes Two-Distance by itself.
    #[test]
    fn a_chamfer_becomes_two_distance_only_with_its_face() {
        let (mut ws, step) = chamfered_opened();
        ws.open_history_step(step);
        let (was, undo) = (params(&ws, step), ws.session.undo_depth());
        apply(&mut ws, Source::Step(step), "type", json!("two"));
        wait_for_edit(&mut ws);
        assert_eq!((params(&ws, step), ws.session.undo_depth()), (was, undo));
        assert_eq!(shown_type(&ws, step), "Equal Distance");
        assert_eq!(ws.waiting_step().map(|(i, _)| i), Some(step));
        frame(&mut ws);
        wait_for_job(&mut ws);
        frame(&mut ws);
        wait_for_edit(&mut ws);
        let now = params(&ws, step);
        assert_eq!(now["distance2"], json!(1.0));
        assert!(now["face"].is_u64(), "{now}");
        assert_eq!((ws.session.undo_depth(), shown_type(&ws, step)), (undo + 1, "Two-Distance"));
        frame(&mut ws);
        wait_for_edit(&mut ws);
        assert_eq!(ws.session.undo_depth(), undo + 1, "made once");
    }

    /// Cancel, another choice of Type and a change of the history each drop the edit that waits for the model.
    #[test]
    fn an_edit_that_waits_for_the_model_is_dropped_with_its_reason() {
        let two = |ws: &mut Workspace, step| {
            ws.open_history_step(step);
            apply(ws, Source::Step(step), "type", json!("two"));
            assert_eq!(ws.waiting_step().map(|(i, _)| i), Some(step));
        };
        let settle = |ws: &mut Workspace| {
            for _ in 0..3 {
                wait_for_job(ws);
                frame(ws);
                wait_for_edit(ws);
            }
        };
        let (mut ws, step) = chamfered_opened();
        two(&mut ws, step);
        ws.cancel_opening();
        ws.open_history_step(step);
        settle(&mut ws);
        assert_eq!(shown_type(&ws, step), "Equal Distance", "canceled, then opened again");

        let (mut ws, step) = chamfered_opened();
        two(&mut ws, step);
        apply(&mut ws, Source::Step(step), "type", json!("equal"));
        settle(&mut ws);
        assert_eq!(shown_type(&ws, step), "Equal Distance", "Equal Distance picked after it");

        let (mut ws, step) = chamfered_opened();
        two(&mut ws, step);
        forget_models(&mut ws, |_| {});
        settle(&mut ws);
        assert_eq!(shown_type(&ws, step), "Equal Distance", "the history changed");
    }

    /// Behind the breakpoint there is no model before the step to wait for: the edit goes through without the face.
    #[test]
    fn a_chamfer_whose_model_cant_be_made_still_becomes_two_distance() {
        let (mut ws, step) = chamfered_opened();
        ws.session.execute("set_breakpoint", &json!({"before": step})).unwrap();
        // (The breakpoint takes a row of its own.)
        let step = step + 1;
        assert!(ws.model_before_ready(step).is_none());
        wait_for_job(&mut ws);
        assert!(ws.model_before_failed(step));
        apply(&mut ws, Source::Step(step), "type", json!("two"));
        wait_for_edit(&mut ws);
        let now = params(&ws, step);
        assert_eq!(now["distance2"], json!(1.0));
        assert!(now.get("face").is_none(), "{now}");
    }

    /// The × on a circular pattern's body waits for the model too, and is made once it is there.
    #[test]
    fn a_circular_patterns_body_is_let_go_of_only_with_its_model() {
        let mut s = session();
        for x in [20, 40] {
            s.execute("primitive", &json!({"kind": "box", "at": [x, 0, 0], "length": 4, "width": 4, "height": 4})).unwrap();
        }
        let items: Vec<u64> = s.doc.bodies.iter().map(|b| b.id.0).collect();
        s.execute("pattern_circular", &json!({"items": items, "origin": [0, 0, 0], "axis": [0, 0, 1], "count": 3})).unwrap();
        s.selection.clear();
        let mut ws = just_opened(s, |_| {});
        let step = last_step(&ws);
        ws.open_history_step(step);
        frame(&mut ws);
        wait_for_job(&mut ws);
        frame(&mut ws);
        let held = |ws: &Workspace| if let Tool::CircularPattern(t) = &ws.tool { t.items.len() } else { 0 };
        assert_eq!(held(&ws), 2);
        forget_models(&mut ws, |_| {});
        let (was, undo) = (params(&ws, step), ws.session.undo_depth());
        circular_drop(&mut ws, 0, 1);
        assert_eq!(ws.waiting_step().map(|(i, _)| i), Some(step));
        frame(&mut ws);
        wait_for_edit(&mut ws);
        assert_eq!((held(&ws), params(&ws, step), ws.session.undo_depth()), (2, was, undo));
        wait_for_job(&mut ws);
        frame(&mut ws);
        wait_for_edit(&mut ws);
        assert_eq!((params(&ws, step)["items"].clone(), ws.session.undo_depth()), (json!([items[0]]), undo + 1));
        for _ in 0..2 {
            wait_for_job(&mut ws);
            frame(&mut ws);
        }
        assert_eq!((held(&ws), ws.session.undo_depth()), (1, undo + 1), "made once, on the canvas too");
    }

    /// An edit on an open step that finds the slot busy still ends its wait, though the step's tool is up.
    #[test]
    fn a_wait_ends_with_the_steps_tool_up() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        ws.open_history_step(step);
        ws.tool = Tool::PickPlane { hovered: None };
        assert!(ws.start_job(Job::Before(1)));
        assert!(ws.model_before_ready(step).is_none());
        for _ in 0..2 {
            wait_for_job(&mut ws);
            frame(&mut ws);
        }
        assert!(ws.waiting_step().is_none());
        assert!(ws.model_before_ready(step).is_some());
    }

    /// The handles let go stay away when a later job ends.
    #[test]
    fn a_job_that_ends_doesnt_bring_let_go_handles_back() {
        let mut ws = patterned_opened();
        let step = last_step(&ws);
        ws.open_history_step(step);
        frame(&mut ws);
        wait_for_job(&mut ws);
        whole_frame(&mut ws);
        assert_eq!(job(&ws), Some(Job::Models));
        ws.tool = Tool::Idle;
        wait_for_job(&mut ws);
        frame(&mut ws);
        assert!(matches!(ws.tool, Tool::Idle));
    }

    /// Quitting waits for the rebuild: it counts as kernel work while it runs.
    #[test]
    fn a_running_job_counts_as_kernel_work() {
        let mut ws = patterned_opened();
        let until = Instant::now() + Duration::from_secs(30);
        let mut seen = 0;
        // (A job can be over before the first look at it: then another is started.)
        while seen == 0 && Instant::now() < until {
            assert!(ws.start_job(Job::Models));
            loop {
                let idle = shapecraft_kernels::wait_idle(Duration::ZERO);
                ws.take_job(&egui::Context::default());
                // (Only a job still running after the count was read says anything.)
                if ws.job_running().is_none() {
                    break;
                }
                assert!(!idle);
                seen += 1;
            }
        }
        assert!(seen > 0, "it was seen running");
    }

    /// The source without its `#[cfg(test)]` items, wherever they stand: each ends at the first line that closes it at
    /// its own indentation (the source is formatted).
    fn without_tests(src: &str) -> String {
        let indent = |l: &str| l.len() - l.trim_start().len();
        let mut out = String::new();
        let mut lines = src.lines();
        while let Some(line) = lines.next() {
            if line.trim() != "#[cfg(test)]" {
                out.push_str(line);
                out.push('\n');
                continue;
            }
            let depth = indent(line);
            let over = |l: &str| indent(l) == depth && !l.trim().starts_with(['#', '/']) && l.ends_with([';', ',', '}']);
            for skipped in lines.by_ref() {
                if over(skipped) {
                    break;
                }
            }
        }
        out
    }

    fn sources(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                sources(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    #[test]
    fn only_test_items_are_left_out_of_the_source() {
        let src = "a();\n#[cfg(test)]\nmod x;\nb();\n#[cfg(test)]\n#[allow(y)]\nmod t {\n    fn f() {\n    }\n}\nimpl Z {\n    #[cfg(test)]\n    fn g() {\n        h();\n    }\n    fn c() {}\n}\n";
        assert_eq!(without_tests(src), "a();\nb();\nimpl Z {\n    fn c() {}\n}\n");
    }

    #[test]
    fn the_window_code_never_replays_the_history_itself() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/workspace");
        let mut files = Vec::new();
        sources(&root, &mut files);
        assert!(files.iter().any(|f| f.ends_with("viewport/clicks.rs")), "subfolders too");
        for f in files {
            let code = without_tests(&std::fs::read_to_string(&f).unwrap());
            let name = f.strip_prefix(&root).unwrap().display();
            assert!(!code.contains("model_before_rebuilt("), "{name} calls model_before_rebuilt outside its tests");
            // history.rs asks for these on the background's fork, once each.
            for call in [".before_rebuilt(", ".models_rebuilt(", ".step_touches(", ".related_steps("] {
                let allowed = usize::from(f.ends_with("workspace/history.rs") && call != ".related_steps(");
                assert_eq!(code.matches(call).count(), allowed, "{name}: {call}");
            }
        }
    }
}
