//! Which step made each face and edge of a body, traced through its history.

use glam::DVec3;
use serde_json::{Value, json};
use shapecraft_doc::{Constraint, Origin, Pick};
use shapecraft_kernel::SubShape;

use super::session;
use crate::Session;
use crate::origins::{Origins, number_steps, unlike_born};

/// A 400 × 200 × 20 board standing on the ground, its middle over the origin.
fn board() -> Value {
    json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})
}

/// A square hole right through the board.
fn cut(at: [f64; 2], l: f64, w: f64) -> Value {
    json!({"kind": "box", "at": [at[0], at[1], -10], "length": l, "width": w, "height": 40, "result": "subtract"})
}

/// The first body's edge whose middle is nearest `at`.
fn edge_at(s: &Session, at: [f64; 3]) -> u32 {
    let shape = &s.doc.bodies[0].shape;
    let d = |e: &u32| s.kernel.measure(shape, SubShape::Edge(*e)).unwrap().1.distance(DVec3::from(at));
    (0..s.kernel.edge_count(shape).unwrap()).min_by(|a, b| d(a).total_cmp(&d(b))).unwrap()
}

/// The first body's face whose middle is nearest `at`.
fn face_at(s: &Session, at: [f64; 3]) -> u32 {
    let shape = &s.doc.bodies[0].shape;
    let d = |f: &u32| s.kernel.measure(shape, SubShape::Face(*f)).unwrap().1.distance(DVec3::from(at));
    (0..s.kernel.face_count(shape).unwrap()).min_by(|a, b| d(a).total_cmp(&d(b))).unwrap()
}

/// The origins in the model as it is, from the models after each step; the first step is number 1.
fn traced(s: &Session) -> Origins {
    let steps = s.doc.history.len();
    (1..=steps).fold(Origins::default(), |origins, k| {
        let after = if k == steps { s.doc.clone() } else { s.model_before(k).unwrap() };
        origins.after(s.kernel.as_ref(), &after.bodies, u32::try_from(k).unwrap())
    })
}

/// The origin of the first body's edge nearest `at`.
fn edge_origin(s: &Session, origins: &Origins, at: [f64; 3]) -> Origin {
    origins.of(&s.doc.bodies[0], true, edge_at(s, at)).unwrap().clone()
}

/// The origin of the first body's face nearest `at`.
fn face_origin(s: &Session, origins: &Origins, at: [f64; 3]) -> Origin {
    origins.of(&s.doc.bodies[0], false, face_at(s, at)).unwrap().clone()
}

const CORNERS: [[f64; 3]; 4] = [[200.0, 100.0, 10.0], [-200.0, 100.0, 10.0], [-200.0, -100.0, 10.0], [200.0, -100.0, 10.0]];

#[test]
fn a_cut_makes_its_own_edges() {
    let mut s = session();
    s.execute("primitive", &board()).unwrap();
    s.execute("primitive", &cut([80.0, 0.0], 30.0, 30.0)).unwrap();
    let origins = traced(&s);
    assert!(origins.knows(&s.doc.bodies[0]) && !origins.knows(&s.model_before(1).unwrap().bodies[0]), "only the body as it is");
    for (x, y) in [(95.0, 15.0), (65.0, 15.0), (65.0, -15.0), (95.0, -15.0)] {
        assert_eq!(edge_origin(&s, &origins, [x, y, 10.0]).step, 2, "the hole's edge at {x}, {y}");
    }
    for at in CORNERS {
        assert_eq!(edge_origin(&s, &origins, at).step, 1, "the board's corner at {at:?}");
    }
}

#[test]
fn a_trimmed_edge_keeps_its_origin() {
    let mut s = session();
    s.execute("primitive", &board()).unwrap();
    let whole = edge_origin(&s, &traced(&s), CORNERS[0]);
    let notch = json!({"kind": "box", "at": [200, 100, 12], "length": 30, "width": 30, "height": 20, "result": "subtract"});
    s.execute("primitive", &notch).unwrap();
    let origins = traced(&s);
    let rest = edge_origin(&s, &origins, [200.0, 100.0, 6.0]);
    assert_eq!(rest.step, 1);
    assert_eq!(rest, whole);
    assert_eq!(edge_origin(&s, &origins, [185.0, 85.0, 16.0]).step, 2, "the notch's own edge");
}

#[test]
fn a_turned_square_box_keeps_its_edges_apart() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 100, "width": 100, "height": 20})).unwrap();
    let all = |s: &Session| -> Vec<Origin> {
        let (origins, body) = (traced(s), &s.doc.bodies[0]);
        (0..s.kernel.edge_count(&body.shape).unwrap()).map(|e| origins.of(body, true, e).unwrap().clone()).collect()
    };
    let before = all(&s);
    assert_eq!(before.len(), 12);
    s.execute("rotate", &json!({"items": [1], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 90})).unwrap();
    assert_eq!(all(&s), before);
}

#[test]
fn a_pushed_wall_keeps_its_edges() {
    let mut s = session();
    s.execute("primitive", &board()).unwrap();
    s.execute("primitive", &cut([80.0, 0.0], 30.0, 30.0)).unwrap();
    let look = |s: &Session, x: f64| {
        let origins = traced(s);
        let [a, b] = [15.0, -15.0].map(|y| edge_origin(s, &origins, [x, y, 10.0]));
        [face_origin(s, &origins, [x, 0.0, 10.0]), a, b]
    };
    let before = look(&s, 95.0);
    s.execute("offset_face", &json!({"body": 1, "faces": [face_at(&s, [95.0, 0.0, 10.0])], "distance": -5})).unwrap();
    let wall = s.kernel.measure(&s.doc.bodies[0].shape, SubShape::Face(face_at(&s, [100.0, 0.0, 10.0]))).unwrap().1;
    assert!((wall.x - 100.0).abs() < 1e-6, "the wall moved: {wall}");
    let after = look(&s, 100.0);
    for (was, now) in before.iter().zip(&after) {
        assert_eq!((now.step, now.rel), (2, was.rel));
    }
}

#[test]
fn a_joined_body_brings_its_origins() {
    let mut s = session();
    s.execute("primitive", &board()).unwrap();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 60, 20], "length": 40, "width": 40, "height": 30})).unwrap();
    assert_eq!(s.doc.bodies.len(), 2);
    s.execute("union", &json!({"target": 1, "tools": [2]})).unwrap();
    assert_eq!(s.doc.bodies.len(), 1);
    let origins = traced(&s);
    assert_eq!(face_origin(&s, &origins, [0.0, 60.0, 50.0]).step, 2);
    assert_eq!(edge_origin(&s, &origins, CORNERS[0]).step, 1);
}

/// The origins of all faces, then all edges, of the body at `k`.
fn all_origins(s: &Session, k: usize) -> Vec<Origin> {
    let (origins, body) = (traced(s), &s.doc.bodies[k]);
    let faces = (0..s.kernel.face_count(&body.shape).unwrap()).map(|f| (false, f));
    let edges = (0..s.kernel.edge_count(&body.shape).unwrap()).map(|e| (true, e));
    faces.chain(edges).map(|(edge, n)| origins.of(body, edge, n).unwrap().clone()).collect()
}

#[test]
fn a_scaled_body_keeps_its_edges_apart() {
    let fillet = |s: &Session, at: [f64; 3]| ("fillet", json!({"body": 1, "edges": [edge_at(s, at)], "radius": 5}));
    // A round end sets the outline: its middle isn't where the outline ends.
    let round_end = json!({"kind": "cylinder", "at": [200, 0, 0], "diameter": 200, "height": 20, "result": "union"});
    type Rounded<'a> = &'a dyn Fn(&Session) -> (&'static str, Value);
    let shapes: [(&str, Option<Rounded>); 4] = [
        ("sharp", None),
        ("a rounded corner", Some(&|s| fillet(s, CORNERS[0]))),
        ("a rounded edge in a hole", Some(&|s| fillet(s, [95.0, 15.0, 10.0]))),
        ("a round end", Some(&|_| ("primitive", round_end.clone()))),
    ];
    let mut wrong = Vec::new();
    for (name, rounded) in shapes {
        for factors in [[2.0, 2.0, 2.0], [0.4, 0.4, 0.4], [3.0, 1.0, 0.5], [0.3, 1.0, 1.0]] {
            let mut s = session();
            s.execute("primitive", &board()).unwrap();
            s.execute("primitive", &cut([-80.0, 0.0], 30.0, 30.0)).unwrap();
            s.execute("primitive", &cut([80.0, 0.0], 30.0, 30.0)).unwrap();
            if let Some((command, params)) = rounded.map(|f| f(&s)) {
                s.execute(command, &params).unwrap();
            }
            let before = all_origins(&s, 0);
            s.execute("scale", &json!({"items": [1], "factors": factors, "center": [-200, 0, 0]})).unwrap();
            let after = all_origins(&s, 0);
            assert_eq!(after.len(), before.len(), "{name}");
            let other = before.iter().zip(&after).filter(|(a, b)| a != b).count();
            if other > 0 {
                wrong.push(format!("{name}, scaled by {factors:?}: {other} of {} have another origin", before.len()));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn walls_pushed_together_dont_swap_origins() {
    // Two slots side by side, 10 wide and 30 apart; the walls on the side they're pushed to go 16 that way.
    let mut wrong = Vec::new();
    for push in [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]] {
        let (l, w) = if push[0] == 0.0 { (30.0, 10.0) } else { (10.0, 30.0) };
        let slots = [-15.0, 15.0].map(|c: f64| push.map(|p: f64| c * p.abs()));
        let wall = |[x, y]: [f64; 2], out: f64| [x + push[0] * out, y + push[1] * out, 10.0];
        let mut s = session();
        s.execute("primitive", &board()).unwrap();
        for at in slots {
            s.execute("primitive", &cut(at, l, w)).unwrap();
        }
        let faces = slots.map(|at| face_at(&s, wall(at, 5.0)));
        s.execute("offset_face", &json!({"body": 1, "faces": faces, "distance": -16})).unwrap();
        let origins = traced(&s);
        let steps = slots.map(|at| face_origin(&s, &origins, wall(at, 21.0)).step);
        if steps != [2, 3] {
            wrong.push((push, steps));
        }
    }
    assert!(wrong.is_empty(), "{wrong:?}");
}

#[test]
fn a_subtracted_body_brings_its_walls() {
    let mut s = session();
    s.execute("primitive", &board()).unwrap();
    s.execute("primitive", &json!({"kind": "box", "at": [80, 0, -10], "length": 30, "width": 30, "height": 40})).unwrap();
    s.execute("subtract", &json!({"target": 1, "tools": [2]})).unwrap();
    assert_eq!(s.doc.bodies.len(), 1);
    let origins = traced(&s);
    let walls = [[95.0, 0.0], [65.0, 0.0], [80.0, 15.0], [80.0, -15.0]].map(|[x, y]| face_origin(&s, &origins, [x, y, 10.0]).step);
    assert_eq!(walls, [2; 4]);
    assert_eq!(edge_origin(&s, &origins, [95.0, 15.0, 10.0]).step, 2);
    assert_eq!(face_origin(&s, &origins, [200.0, 0.0, 10.0]).step, 1);
}

/// The board (step 1) and two square boxes as bodies of their own (steps 2 and 3), `[x, width, bottom, top]`, then
/// `command` on the board with both, in either order (step 4). `want`: the step of the face nearest each place.
fn two_tools(command: &str, boxes: [[f64; 4]; 2], want: &[([f64; 3], u32)]) {
    for tools in [[2, 3], [3, 2]] {
        let mut s = session();
        s.execute("primitive", &board()).unwrap();
        for [x, width, bottom, top] in boxes {
            let params = json!({"kind": "box", "at": [x, 0, bottom], "length": width, "width": width, "height": top - bottom});
            s.execute("primitive", &params).unwrap();
        }
        s.execute(command, &json!({"target": 1, "tools": tools})).unwrap();
        assert_eq!(s.doc.bodies.len(), 1);
        let origins = traced(&s);
        for (at, step) in want {
            assert_eq!(face_origin(&s, &origins, *at).step, *step, "{command} {boxes:?} as {tools:?}: the face at {at:?}");
        }
    }
}

#[test]
fn a_stepped_hole_is_told_apart_by_its_tools() {
    for x in [0.0, 12.0] {
        let lower = [([x + 10.0, 0.0, 5.0], 3), ([x - 10.0, 0.0, 5.0], 3), ([x, 10.0, 5.0], 3), ([x, -10.0, 5.0], 3)];
        let upper = [([0.0, 0.0, 10.0], 2), ([30.0, 0.0, 15.0], 2), ([0.0, -30.0, 15.0], 2)];
        two_tools("subtract", [[0.0, 60.0, 10.0, 40.0], [x, 20.0, -10.0, 10.0]], &[lower.as_slice(), &upper].concat());
    }
}

#[test]
fn a_wall_that_two_tools_cut_is_new() {
    let same = [0.0, 30.0, -10.0, 30.0];
    two_tools("subtract", [same, same], &[([15.0, 0.0, 10.0], 4), ([0.0, -15.0, 10.0], 4), ([200.0, 0.0, 10.0], 1)]);
}

#[test]
fn joined_tools_on_each_other_keep_their_faces() {
    let walls =
        |half: f64, z: f64, step: u32| [([half, 0.0, z], step), ([-half, 0.0, z], step), ([0.0, half, z], step), ([0.0, -half, z], step)];
    let narrower = [walls(30.0, 30.0, 2), walls(10.0, 50.0, 3)].concat();
    // The step between them is the lower one's top.
    let tops = [([0.0, 0.0, 40.0], 2), ([0.0, 0.0, 60.0], 3), ([0.0, 0.0, 20.0], 1)];
    two_tools("union", [[0.0, 60.0, 20.0, 40.0], [0.0, 20.0, 40.0, 60.0]], &[narrower.as_slice(), &tops].concat());
    let wider = [walls(10.0, 30.0, 2), walls(30.0, 50.0, 3)].concat();
    // Now it's the upper one's bottom.
    let tops = [([0.0, 0.0, 40.0], 3), ([0.0, 0.0, 60.0], 3), ([0.0, 0.0, 20.0], 1)];
    two_tools("union", [[0.0, 20.0, 20.0, 40.0], [0.0, 60.0, 40.0, 60.0]], &[wider.as_slice(), &tops].concat());
}

#[test]
fn an_untouched_neighbor_gives_no_origins() {
    let mut s = session();
    s.execute("primitive", &board()).unwrap();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 20], "length": 400, "width": 200, "height": 30})).unwrap();
    assert_eq!(s.doc.bodies.len(), 2);
    let steps: Vec<u32> = all_origins(&s, 1).iter().map(|o| o.step).collect();
    assert_eq!(steps, [2; 18]);
}

#[test]
fn siblings_are_told_apart_at_birth() {
    let mut s = session();
    s.execute("primitive", &board()).unwrap();
    let origins = traced(&s);
    let corners = CORNERS.map(|at| edge_origin(&s, &origins, at));
    for (i, a) in corners.iter().enumerate() {
        for (j, b) in corners.iter().enumerate() {
            let unlike = unlike_born(a, b);
            assert!(if i == j { unlike.is_some_and(|d| d < 1e-9) } else { unlike.is_none() }, "corners {i} and {j}: {unlike:?}");
        }
    }
}

#[test]
fn numbers_are_never_given_twice() {
    let mut s = session();
    s.execute("primitive", &board()).unwrap();
    s.execute("fillet", &json!({"body": 1, "edges": [edge_at(&s, CORNERS[0])], "radius": 2})).unwrap();
    s.execute("primitive", &cut([80.0, 0.0], 30.0, 30.0)).unwrap();
    number_steps(&mut s.doc);
    let numbers = |s: &Session| s.doc.history.iter().map(|h| h.number).collect::<Vec<_>>();
    assert_eq!(numbers(&s), [Some(1), Some(2), Some(3)]);
    s.execute("delete_step", &json!({"step": 2})).unwrap();
    let gone = Origin { step: 3, kind: "line".into(), dirs: [[0.0; 3]; 3], rel: [0.0; 3] };
    s.doc.history[1].entries[0].refs[0].origin = Some(Box::new(gone));
    s.execute("primitive", &cut([-80.0, 0.0], 60.0, 60.0)).unwrap();
    number_steps(&mut s.doc);
    assert_eq!(numbers(&s), [Some(1), Some(2), Some(4)]);
}

#[test]
fn damaged_origins_are_not_usable() {
    let good = Origin { step: 1, kind: "line".into(), dirs: [[0.0, 0.0, 1.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]], rel: [0.0, 1.0, 0.5] };
    assert!(good.usable());
    assert!(!Origin { step: 0, ..good.clone() }.usable());
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let (mut dirs, mut rel) = (good.clone(), good.clone());
        dirs.dirs[2][1] = bad;
        rel.rel[0] = bad;
        assert!(!dirs.usable() && !rel.usable(), "{bad}");
        assert_eq!((unlike_born(&good, &dirs), unlike_born(&rel, &good)), (None, None), "{bad}");
    }
}

type Cmd = (&'static str, Value);

fn run(s: &mut Session, (id, params): &Cmd) {
    s.execute(id, params).unwrap_or_else(|e| panic!("{id} {params}: {e}"));
}

/// The board (step 0) with a 60 mm hole left of the middle (step 1) and a 30 mm one right of it (step 2).
fn two_holes() -> Vec<Cmd> {
    vec![("primitive", board()), ("primitive", cut([-80.0, 0.0], 60.0, 60.0)), ("primitive", cut([80.0, 0.0], 30.0, 30.0))]
}

fn out(step: usize) -> Cmd {
    ("suppress_step", json!({"step": step, "suppressed": true}))
}

fn back(step: usize) -> Cmd {
    ("suppress_step", json!({"step": step, "suppressed": false}))
}

fn delete(step: usize) -> Cmd {
    ("delete_step", json!({"step": step}))
}

fn edit(step: usize, params: Value) -> Cmd {
    ("edit_step", json!({"step": step, "params": params}))
}

fn built(steps: &[Cmd]) -> Session {
    let mut s = session();
    steps.iter().for_each(|c| run(&mut s, c));
    s
}

/// A feature on the edge nearest `at`.
fn rounded(s: &Session, kind: &'static str, at: [f64; 3]) -> Cmd {
    let size = if kind == "fillet" { "radius" } else { "distance" };
    (kind, json!({"body": s.doc.bodies[0].id.0, "edges": [edge_at(s, at)], size: 2}))
}

/// The middle of what the last step of this kind works on; `None` when it failed.
fn works_on(s: &Session, kind: &str) -> Option<[f64; 3]> {
    let step = s.doc.history.iter().rev().find(|h| h.kind == kind).unwrap();
    step.error.is_none().then(|| step.entries[0].refs[0].center)
}

/// Edits, and the middle of the picked edge or face after each (`None`: the step fails).
type Then = Vec<(Cmd, Option<[f64; 3]>)>;

/// What went wrong when `feature` ran and the edits followed.
fn wrong_after(name: &str, s: &mut Session, feature: Cmd, then: &Then) -> Vec<String> {
    run(s, &feature);
    let mut wrong = Vec::new();
    for (k, (edit, want)) in then.iter().enumerate() {
        // (An edit that's refused changes nothing.)
        let refused = s.execute(edit.0, &edit.1).err();
        let at = works_on(s, feature.0);
        let right = match (at, want) {
            (Some(a), Some(w)) => DVec3::from(a).distance(DVec3::from(*w)) < 0.05,
            (a, w) => a.is_none() && w.is_none(),
        };
        if !right {
            wrong.push(format!("{} {name}, edit {k} ({} {}): {at:.1?}, not {want:?} {refused:?}", feature.0, edit.0, edit.1));
        }
    }
    wrong
}

/// Steps, the picked edge, and what follows.
type Case = (&'static str, Vec<Cmd>, [f64; 3], Then);

fn cases() -> Vec<Case> {
    const GONE: Option<[f64; 3]> = None;
    let c2 = [95.0, 15.0, 10.0];
    let c1 = [-50.0, 30.0, 10.0];
    let corner = CORNERS[0];
    let two = two_holes;
    let more = |cmd: Cmd| [two_holes(), vec![cmd]].concat();
    let on_board = |cmds: &[Cmd]| [&[("primitive", board())], cmds].concat();
    let fill: Cmd = ("primitive", json!({"kind": "box", "at": [80, 0, 0], "length": 30, "width": 30, "height": 20, "result": "union"}));
    let moved: Cmd = ("translate", json!({"items": [1], "by": [50, 0, 0]}));
    let m2 = [145.0, 15.0, 10.0];
    let turned: Cmd = ("rotate", json!({"items": [1], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 90}));
    let t2 = [-15.0, 95.0, 10.0];
    let notch: Cmd =
        ("primitive", json!({"kind": "box", "at": [200, 100, 12], "length": 30, "width": 30, "height": 20, "result": "subtract"}));
    let low = [200.0, 100.0, 6.0];
    let corner_off: Cmd = ("primitive", cut([200.0, 100.0], 30.0, 30.0));
    let boss: Cmd = ("primitive", json!({"kind": "box", "at": [0, 60, 20], "length": 40, "width": 40, "height": 30, "result": "union"}));
    let bossed = on_board(&[("primitive", cut([80.0, 0.0], 30.0, 30.0)), boss]);
    let flush: Cmd =
        ("primitive", json!({"kind": "box", "at": [150, 80, 20], "length": 100, "width": 40, "height": 30, "result": "union"}));
    let round = |x: f64| -> Cmd {
        ("primitive", json!({"kind": "cylinder", "at": [x, 0, -10], "diameter": 30, "height": 40, "result": "subtract"}))
    };
    let rim = [80.0, 0.0, 20.0];
    vec![
        ("own hole out and back", two(), c2, vec![(out(2), GONE), (back(2), Some(c2))]),
        ("1, 2 out, 1, 2 back", two(), c2, vec![(out(1), Some(c2)), (out(2), GONE), (back(1), GONE), (back(2), Some(c2))]),
        ("1, 2 out, 2, 1 back", two(), c2, vec![(out(1), Some(c2)), (out(2), GONE), (back(2), Some(c2)), (back(1), Some(c2))]),
        ("2, 1 out, 1, 2 back", two(), c2, vec![(out(2), GONE), (out(1), GONE), (back(1), GONE), (back(2), Some(c2))]),
        ("hole 1's edge, 2, 1 out, 2, 1 back", two(), c1, vec![(out(2), Some(c1)), (out(1), GONE), (back(2), GONE), (back(1), Some(c1))]),
        ("own hole deleted", two(), c2, vec![(delete(2), GONE)]),
        (
            "own hole deleted, undone, redone",
            two(),
            c2,
            vec![(delete(2), GONE), (("undo", json!({})), Some(c2)), (("redo", json!({})), GONE)],
        ),
        ("hole filled by a later box", [more(fill), vec![out(3)]].concat(), c2, vec![(back(3), GONE), (out(3), Some(c2))]),
        (
            "hole moved off the board (refused)",
            two(),
            c2,
            vec![(edit(2, json!({"at": [500, 0, -10]})), Some(c2)), (edit(2, json!({"at": [80, 0, -10]})), Some(c2))],
        ),
        (
            "hole out, moved, back",
            two(),
            c2,
            vec![(out(2), GONE), (edit(2, json!({"at": [100, 0, -10]})), GONE), (back(2), Some([115.0, 15.0, 10.0]))],
        ),
        (
            "both out, 2 resized, 1, 2 back",
            two(),
            c2,
            vec![
                (out(1), Some(c2)),
                (out(2), GONE),
                (edit(2, json!({"length": 40})), GONE),
                (back(1), GONE),
                (back(2), Some([100.0, 15.0, 10.0])),
            ],
        ),
        ("board longer", two(), c2, vec![(edit(0, json!({"length": 600})), Some(c2)), (edit(0, json!({"length": 300})), Some(c2))]),
        (
            "board thicker",
            two(),
            c2,
            vec![(edit(0, json!({"height": 28})), Some([95.0, 15.0, 14.0])), (edit(0, json!({"height": 5})), Some([95.0, 15.0, 2.5]))],
        ),
        (
            "corner, board longer",
            two(),
            corner,
            vec![
                (edit(0, json!({"length": 600})), Some([300.0, 100.0, 10.0])),
                (edit(0, json!({"length": 220})), Some([110.0, 100.0, 10.0])),
            ],
        ),
        (
            "corner, holes out",
            two(),
            corner,
            vec![(out(1), Some(corner)), (out(2), Some(corner)), (back(1), Some(corner)), (back(2), Some(corner))],
        ),
        ("hole moved a little", two(), c2, vec![(edit(2, json!({"at": [90, 5, -10]})), Some([105.0, 20.0, 10.0]))]),
        ("hole moved far", two(), c2, vec![(edit(2, json!({"at": [150, 60, -10]})), Some([165.0, 75.0, 10.0]))]),
        ("hole moved past the other", two(), c2, vec![(edit(2, json!({"at": [-150, 0, -10]})), Some([-135.0, 15.0, 10.0]))]),
        ("hole resized", two(), c2, vec![(edit(2, json!({"length": 80, "width": 60})), Some([120.0, 30.0, 10.0]))]),
        ("other hole moved next to it", two(), c2, vec![(edit(1, json!({"at": [150, 0, -10]})), Some(c2))]),
        (
            "holes swap places",
            two(),
            c2,
            vec![(edit(1, json!({"at": [0, 60, -10]})), Some(c2)), (edit(2, json!({"at": [-80, 0, -10]})), Some([-65.0, 15.0, 10.0]))],
        ),
        (
            "moved body, move out and back",
            more(moved.clone()),
            m2,
            vec![(out(3), Some(c2)), (back(3), Some(m2)), (edit(3, json!({"by": [0, 70, 0]})), Some([95.0, 85.0, 10.0]))],
        ),
        ("moved body, move deleted", more(moved.clone()), m2, vec![(delete(3), Some(c2))]),
        ("moved body, hole out and back", more(moved), m2, vec![(out(2), GONE), (back(2), Some(m2))]),
        ("turned body, turn out and back", more(turned), t2, vec![(out(3), Some(c2)), (back(3), Some(t2))]),
        ("trimmed corner, notch out and back", on_board(&[notch]), low, vec![(out(1), Some(corner)), (back(1), Some(low))]),
        ("corner cut off and back", on_board(&[corner_off, out(1)]), corner, vec![(back(1), GONE), (out(1), Some(corner))]),
        (
            "boss taller",
            bossed.clone(),
            [20.0, 80.0, 35.0],
            vec![(edit(2, json!({"height": 60})), Some([20.0, 80.0, 50.0])), (out(1), Some([20.0, 80.0, 50.0]))],
        ),
        ("boss out and back", bossed.clone(), [20.0, 80.0, 35.0], vec![(out(2), GONE), (back(2), Some([20.0, 80.0, 35.0]))]),
        ("boss's top edge out and back", bossed, [20.0, 60.0, 50.0], vec![(out(2), GONE), (back(2), Some([20.0, 60.0, 50.0]))]),
        (
            "board's top edge, a boss flush over it",
            on_board(&[flush, out(1)]),
            [200.0, 0.0, 20.0],
            vec![(back(1), Some([200.0, -20.0, 20.0])), (out(1), Some([200.0, 0.0, 20.0]))],
        ),
        (
            "round hole wider and moved",
            on_board(&[("primitive", cut([-80.0, 0.0], 60.0, 60.0)), round(80.0)]),
            rim,
            vec![
                (edit(2, json!({"diameter": 44})), Some(rim)),
                (edit(2, json!({"at": [100, 20, -10]})), Some([100.0, 20.0, 20.0])),
                (out(2), GONE),
                (back(2), Some([100.0, 20.0, 20.0])),
            ],
        ),
        (
            "round holes 1, 2 out, 1, 2 back",
            on_board(&[round(-80.0), round(80.0)]),
            rim,
            vec![(out(1), Some(rim)), (out(2), GONE), (back(1), GONE), (back(2), Some(rim))],
        ),
        (
            "reordered holes",
            two(),
            c2,
            vec![(("move_step", json!({"step": 2, "before": 1})), Some(c2)), (out(1), GONE), (back(1), Some(c2))],
        ),
    ]
}

fn stays_on_its_edge(kind: &'static str) {
    let mut wrong = Vec::new();
    for (name, steps, pick, then) in cases() {
        let mut s = built(&steps);
        let feature = rounded(&s, kind, pick);
        wrong.extend(wrong_after(name, &mut s, feature, &then));
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn fillets_stay_on_their_edge() {
    stays_on_its_edge("fillet");
}

#[test]
fn chamfers_stay_on_their_edge() {
    stays_on_its_edge("chamfer");
}

/// A line on the board's top, from the second hole's corner. The sketch is step 3.
fn linked_line(s: &mut Session) {
    let top = super::face_facing(s, DVec3::Z);
    run(s, &("sketch", json!({"body": 1, "face": top})));
    let plane = s.active_sketch().unwrap().plane;
    let [a, b] = [[95.0, 15.0, 20.0], [130.0, 70.0, 20.0]].map(|p| plane.to_local(DVec3::from(p)));
    run(s, &("line", json!({"a": [a.x, a.y], "b": [b.x, b.y], "hold": true})));
    run(s, &("exit_sketching", json!({})));
}

/// Where the line's linked end is; `None` when it was let go.
fn linked_end(s: &Session) -> Option<DVec3> {
    let sk = &s.doc.sketches[0];
    let end = sk.plane.to_world(shapecraft_doc::constraints::points(&sk.entities[0])[0]);
    sk.constraints.iter().any(|c| c.on_body()).then_some(end)
}

#[test]
fn line_ends_stay_on_their_corner() {
    const LET_GO: Option<[f64; 3]> = None;
    let corner = Some([95.0, 15.0, 20.0]);
    let wider = Some([100.0, 15.0, 20.0]);
    let resized = || edit(2, json!({"length": 40}));
    let sequences: [(&str, Then); 7] = [
        ("1, 2 out, 1, 2 back", vec![(out(1), corner), (out(2), LET_GO), (back(1), LET_GO), (back(2), corner)]),
        ("1, 2 out, 2, 1 back", vec![(out(1), corner), (out(2), LET_GO), (back(2), corner), (back(1), corner)]),
        ("2, 1 out, 1, 2 back", vec![(out(2), LET_GO), (out(1), LET_GO), (back(1), LET_GO), (back(2), corner)]),
        // Resized while it was away: nothing says that's the same edge.
        (
            "1, 2 out, 2 resized, 1, 2 back",
            vec![(out(1), corner), (out(2), LET_GO), (resized(), LET_GO), (back(1), LET_GO), (back(2), LET_GO)],
        ),
        ("2 resized", vec![(resized(), wider)]),
        ("1 out, 2 deleted, 1 back", vec![(out(1), corner), (delete(2), LET_GO), (back(1), LET_GO)]),
        ("board longer", vec![(edit(0, json!({"length": 600})), corner)]),
    ];
    let mut wrong = Vec::new();
    for (name, then) in sequences {
        let mut s = built(&two_holes());
        linked_line(&mut s);
        assert_eq!(linked_end(&s).map(|e| e.round()), corner.map(DVec3::from), "{name}");
        for (k, (edit, want)) in then.iter().enumerate() {
            run(&mut s, edit);
            let end = linked_end(&s);
            let right = match (end, want) {
                (Some(e), Some(w)) => e.distance(DVec3::from(*w)) < 0.01,
                (e, w) => e.is_none() && w.is_none(),
            };
            if !right {
                wrong.push(format!("{name}, edit {k}: {end:.2?}, not {want:?}"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn a_shell_an_offset_and_a_target_stay() {
    let mut wrong = Vec::new();

    let boss = json!({"kind": "box", "at": [-100, 0, 20], "length": 60, "width": 60, "height": 30, "result": "union"});
    let mut s = built(&[("primitive", board()), ("primitive", cut([80.0, 0.0], 30.0, 30.0)), ("primitive", boss)]);
    let shell = ("shell", json!({"body": 1, "faces": [face_at(&s, [-100.0, 0.0, 50.0])], "thickness": 3}));
    let top = Some([-100.0, 0.0, 60.0]);
    let then = vec![(edit(2, json!({"height": 40})), top), (out(1), top), (out(2), None), (back(2), top), (back(1), top)];
    wrong.extend(wrong_after("open at a boss's top", &mut s, shell, &then));

    let wall = [95.0, 0.0, 10.0];
    let there_and_back = vec![(out(1), Some(wall)), (out(2), None), (back(1), None), (back(2), Some(wall))];
    let mut s = built(&two_holes());
    let offset = ("offset_face", json!({"body": 1, "faces": [face_at(&s, wall)], "distance": -5}));
    wrong.extend(wrong_after("of a hole's wall", &mut s, offset, &there_and_back));

    // From the left, over the board's end, up to the hole's wall.
    let mut s = built(&two_holes());
    run(&mut s, &("sketch", json!({"origin": [-300, 0, 60], "normal": [1, 0, 0]})));
    run(&mut s, &("rectangle", json!({"center": [0, 0], "size": [10, 10]})));
    let sketch = s.active_sketch.unwrap().0;
    let to = json!({"body": 1, "face": face_at(&s, wall)});
    let extrude = ("extrude", json!({"sketch": sketch, "region": 0, "distance": 1, "extent": "to_object", "to": to, "result": "new"}));
    wrong.extend(wrong_after("up to a hole's wall", &mut s, extrude, &there_and_back));

    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn edges_of_drawn_patterned_and_pushed_shapes_stay() {
    let mut wrong = Vec::new();
    let closed = |s: &mut Session, points: &[[f64; 2]]| {
        run(s, &("sketch", json!({"plane": "xy"})));
        for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
            run(s, &("line", json!({"a": a, "b": b})));
        }
        let sketch = s.active_sketch.unwrap().0;
        run(s, &("extrude", json!({"sketch": sketch, "region": 0, "distance": 20})));
    };
    let l = [[0.0, 0.0], [100.0, 0.0], [100.0, 40.0], [40.0, 40.0], [40.0, 100.0], [0.0, 100.0]];

    let mut s = session();
    closed(&mut s, &l);
    let feature = rounded(&s, "fillet", [100.0, 40.0, 10.0]);
    let up = Some([100.0, 40.0, 25.0]);
    wrong.extend(wrong_after(
        "L pulled further",
        &mut s,
        feature,
        &vec![(edit(1, json!({"distance": 50})), up), (out(1), None), (back(1), up)],
    ));

    // The L's right side moved out, or slanted.
    for (low, high) in [(160.0, 160.0), (100.0, 120.0)] {
        let mut s = session();
        closed(&mut s, &l);
        let feature = rounded(&s, "fillet", [100.0, 40.0, 10.0]);
        run(&mut s, &feature);
        let sketch = s.doc.sketches[0].id.0;
        run(&mut s, &("edit_sketch_step", json!({"step": 0})));
        let sides = [([0.0, 0.0], [low, 0.0]), ([low, 0.0], [high, 40.0]), ([high, 40.0], [40.0, 40.0])];
        for (entity, (a, b)) in sides.iter().enumerate() {
            run(&mut s, &("set_entity", json!({"sketch": sketch, "entity": entity, "value": {"type": "line", "a": a, "b": b}})));
        }
        run(&mut s, &("exit_sketching", json!({})));
        let at = works_on(&s, "fillet");
        if at.is_none_or(|a| DVec3::from(a).distance(DVec3::new(high, 40.0, 10.0)) > 0.05) {
            wrong.push(format!("L with its side from {low} to {high}: {at:?}"));
        }
    }

    let hole = json!({"kind": "box", "at": [-150, 0, -10], "length": 20, "width": 20, "height": 40});
    let pattern = json!({"items": [2], "direction": [1, 0, 0], "spacing": 60, "count": 4, "result": "subtract", "from": [1]});
    let mut s = built(&[("primitive", board()), ("primitive", hole), ("pattern", pattern)]);
    let third = Some([-20.0, 10.0, 10.0]);
    let feature = rounded(&s, "fillet", [-20.0, 10.0, 10.0]);
    let then = vec![(edit(2, json!({"count": 5})), third), (edit(2, json!({"count": 3})), third)];
    wrong.extend(wrong_after("hole of a pattern", &mut s, feature, &then));

    let mut s = built(&two_holes());
    let push = json!({"body": 1, "faces": [face_at(&s, [95.0, 0.0, 10.0])], "distance": -5});
    run(&mut s, &("offset_face", push));
    let pushed = Some([100.0, 15.0, 10.0]);
    let feature = rounded(&s, "fillet", [100.0, 15.0, 10.0]);
    let then = vec![(out(3), Some([95.0, 15.0, 10.0])), (back(3), pushed), (out(2), None), (back(2), pushed)];
    wrong.extend(wrong_after("edge of a pushed wall", &mut s, feature, &then));

    // Its two rims look alike but for the faces beside them.
    let mut s = built(&[("primitive", json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 50, "height": 30}))]);
    let feature = ("fillet", json!({"body": 1, "edges": [edge_at(&s, [0.0, 0.0, 30.0])], "radius": 1}));
    let then = vec![
        (edit(0, json!({"height": 3})), Some([0.0, 0.0, 3.0])),
        (edit(0, json!({"height": 300})), Some([0.0, 0.0, 300.0])),
        (edit(0, json!({"diameter": 20})), Some([0.0, 0.0, 300.0])),
    ];
    wrong.extend(wrong_after("cylinder's top rim", &mut s, feature, &then));

    assert!(wrong.is_empty(), "{wrong:#?}");
}

const HOLE_2: [f64; 3] = [95.0, 15.0, 10.0];

/// The board with two holes and a fillet (step 3) on the second one's edge.
fn filleted() -> Session {
    let mut s = built(&two_holes());
    let feature = rounded(&s, "fillet", HOLE_2);
    run(&mut s, &feature);
    s
}

fn on_hole_2(s: &Session) -> bool {
    works_on(s, "fillet").is_some_and(|at| DVec3::from(at).distance(DVec3::from(HOLE_2)) < 1e-6)
}

/// Whether the fillet fails while its hole is out, and is on it again once it's back.
fn follows_hole_2(s: &mut Session) {
    run(s, &out(2));
    assert_eq!(works_on(s, "fillet"), None);
    run(s, &back(2));
    assert!(on_hole_2(s), "{:?}", works_on(s, "fillet"));
}

fn fillet_origin(s: &Session) -> Origin {
    let step = s.doc.history.iter().find(|h| h.kind == "fillet").unwrap();
    step.entries[0].refs[0].origin.as_deref().unwrap().clone()
}

#[test]
fn another_step_in_the_same_place_is_borrowed() {
    let mut s = filleted();
    let volume = super::volume(&mut s);
    run(&mut s, &out(2));
    assert_eq!(works_on(&s, "fillet"), None);
    let own = s.doc.history[2].number;
    run(&mut s, &("primitive", cut([80.0, 0.0], 30.0, 30.0)));
    run(&mut s, &("move_step", json!({"step": 4, "before": 3})));
    assert!(on_hole_2(&s), "{:?}", s.doc.history[4].error);
    assert!((super::volume(&mut s) - volume).abs() < 1e-6);
    assert_eq!(Some(fillet_origin(&s).step), own);
    run(&mut s, &back(2));
    run(&mut s, &out(3));
    assert!(on_hole_2(&s));
    assert_eq!(Some(fillet_origin(&s).step), own);
    run(&mut s, &edit(2, json!({"length": 40})));
    assert_eq!(works_on(&s, "fillet").map(|a| a.map(f64::round)), Some([100.0, 15.0, 10.0]));
}

#[test]
fn undo_and_redo_keep_origins() {
    let mut s = filleted();
    run(&mut s, &out(2));
    let failed = works_on(&s, "fillet");
    run(&mut s, &("undo", json!({})));
    assert!(on_hole_2(&s));
    run(&mut s, &("redo", json!({})));
    assert_eq!((failed, works_on(&s, "fillet")), (None, None));
    run(&mut s, &back(2));
    assert!(on_hole_2(&s));
    // A step made in place of one that was undone.
    run(&mut s, &("primitive", cut([0.0, 0.0], 10.0, 10.0)));
    let fifth = rounded(&s, "fillet", [5.0, 5.0, 10.0]);
    run(&mut s, &fifth);
    run(&mut s, &edit(0, json!({"length": 420})));
    for _ in 0..3 {
        run(&mut s, &("undo", json!({})));
    }
    run(&mut s, &("primitive", cut([0.0, 60.0], 10.0, 10.0)));
    run(&mut s, &edit(0, json!({"length": 420})));
    let numbers: Vec<u32> = s.doc.history.iter().map(|h| h.number.unwrap()).collect();
    let records = s.doc.history.iter().flat_map(|h| &h.entries).flat_map(|e| &e.refs).filter_map(|r| r.origin.as_ref());
    assert!(records.map(|o| o.step).all(|n| n != numbers[4]), "{numbers:?}");
    assert_eq!(numbers.iter().collect::<std::collections::BTreeSet<_>>().len(), numbers.len(), "{numbers:?}");
    follows_hole_2(&mut s);
}

/// The project saved and opened again, its file changed by `change` in between.
fn reopened(s: &mut Session, name: &str, change: impl FnOnce(&mut Value)) -> Session {
    let dir = std::env::temp_dir().join(format!("shapecraft-origins-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    run(s, &("save", json!({"path": dir.to_string_lossy()})));
    let file = dir.join("project.json");
    let mut saved: Value = serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    change(&mut saved);
    std::fs::write(&file, saved.to_string()).unwrap();
    let kernel = super::kernel();
    let doc = shapecraft_doc::project::load(kernel.as_ref(), &dir).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    Session::with_document(kernel, doc, None)
}

/// Takes every `key` out, wherever it is.
fn strip(v: &mut Value, keys: &[&str]) {
    match v {
        Value::Object(m) => {
            m.retain(|k, _| !keys.contains(&k.as_str()));
            m.values_mut().for_each(|v| strip(v, keys));
        }
        Value::Array(a) => a.iter_mut().for_each(|v| strip(v, keys)),
        _ => {}
    }
}

/// As a version that knew no origins saved it.
fn older(saved: &mut Value) {
    strip(&mut saved["history"], &["number", "origin"]);
}

#[test]
fn a_project_saved_while_a_hole_is_out_comes_back_right() {
    let mut s = filleted();
    run(&mut s, &out(2));
    let mut s = reopened(&mut s, "out", |_| {});
    run(&mut s, &back(1));
    assert_eq!(works_on(&s, "fillet"), None);
    run(&mut s, &back(2));
    assert!(on_hole_2(&s));
}

#[test]
fn an_older_project_opens_unchanged_and_follows() {
    let mut s = filleted();
    run(&mut s, &out(1));
    run(&mut s, &back(1));
    let mut in_file = Value::Null;
    let mut s = reopened(&mut s, "older", |saved| {
        older(saved);
        in_file = saved["history"].clone();
    });
    assert!(in_file.as_array().is_some_and(|h| h.len() == 4));
    assert_eq!(serde_json::to_value(&s.doc.history).unwrap(), in_file);
    run(&mut s, &out(1));
    assert!(on_hole_2(&s));
    run(&mut s, &out(2));
    assert_eq!(works_on(&s, "fillet"), None);
    run(&mut s, &back(1));
    assert_eq!(works_on(&s, "fillet"), None);
    run(&mut s, &back(2));
    assert!(on_hole_2(&s));
}

#[test]
fn an_older_project_follows_from_the_first_change_on() {
    let mut s = reopened(&mut filleted(), "first-change", older);
    follows_hole_2(&mut s);
}

#[test]
fn models_made_before_a_pick_has_its_origin_still_fit() {
    let mut s = filleted();
    run(&mut s, &out(1));
    run(&mut s, &back(1));
    // Its numbers are saved, but this one's origin isn't.
    let corner = rounded(&s, "chamfer", CORNERS[0]);
    run(&mut s, &corner);
    run(&mut s, &("primitive", cut([0.0, 0.0], 10.0, 10.0)));
    let mut s = reopened(&mut s, "fit", |saved| strip(&mut saved["history"][4], &["origin"]));
    assert!(s.doc.history[4].entries[0].refs[0].origin.is_none());
    let models = s.models_rebuilt().unwrap();
    assert!(s.keep_models(models));
    assert!(s.model_before(5).is_some() && s.step_result(5).is_some());
}

#[test]
fn an_older_project_saved_while_suppressed_still_works() {
    let mut s = filleted();
    run(&mut s, &out(3));
    let mut s = reopened(&mut s, "suppressed", older);
    run(&mut s, &back(3));
    assert!(on_hole_2(&s), "{:?}", s.doc.history[3].error);
    follows_hole_2(&mut s);
}

#[test]
fn damaged_origins_do_no_harm() {
    let origin = |step: u32, dirs: f64| json!({"step": step, "kind": "line", "dirs": [[dirs, dirs, dirs], [dirs, dirs, dirs], [dirs, dirs, dirs]], "rel": [0, 1e308, -1e308]});
    for (name, step, dirs) in [("zero", 0, 1.0), ("last", u32::MAX, 1.0), ("huge", 3, 1e308)] {
        for numbers in [[0, 0, 0, 0], [1, 1, 1, 1], [u32::MAX; 4], [3, 2, 3, u32::MAX]] {
            let mut s = reopened(&mut filleted(), "damaged", |saved| {
                for (k, n) in numbers.iter().enumerate() {
                    saved["history"][k]["number"] = json!(n);
                }
                saved["history"][3]["entries"][0]["refs"][0]["origin"] = origin(step, dirs);
            });
            run(&mut s, &out(1));
            run(&mut s, &back(1));
            run(&mut s, &out(2));
            run(&mut s, &back(2));
            let now: Vec<u32> = s.doc.history.iter().map(|h| h.number.unwrap()).collect();
            let set: std::collections::BTreeSet<u32> = now.iter().copied().collect();
            assert!(set.len() == 4 && !set.contains(&0), "{name} {numbers:?}: {now:?}");
            assert_eq!(s.doc.history[..3].iter().find_map(|h| h.error.as_ref()), None, "{name} {numbers:?}");
        }
    }
}

#[test]
#[ignore = "timing"]
fn speed_of_sixty_holes() {
    let mut s = session();
    s.execute("primitive", &board()).unwrap();
    for k in 0..60 {
        let at = [-185.0 + 25.0 * f64::from(k % 15), -75.0 + 45.0 * f64::from(k / 15)];
        s.execute("primitive", &cut(at, 10.0, 10.0)).unwrap();
    }
    let e = edge_at(&s, [-180.0, -70.0, 10.0]);
    s.execute("fillet", &json!({"body": 1, "edges": [e], "radius": 1})).unwrap();
    for suppressed in [true, false, true] {
        let started = std::time::Instant::now();
        s.execute("suppress_step", &json!({"step": 5, "suppressed": suppressed})).unwrap();
        println!("suppressed: {suppressed}, {} ms", started.elapsed().as_millis());
    }
}

fn failed(s: &Session, step: usize) -> bool {
    s.doc.history[step].error.is_some()
}

#[test]
fn an_edge_that_was_only_selected_doesnt_count() {
    let picked = |s: &Session| vec![Pick::Edge { body: s.doc.bodies[0].id, edge: edge_at(s, HOLE_2) }];

    let mut s = built(&two_holes());
    s.selection = picked(&s);
    run(&mut s, &("primitive", cut([0.0, 60.0], 10.0, 10.0)));
    run(&mut s, &out(2));
    assert!(!failed(&s, 3), "a cut elsewhere: {:?}", s.doc.history[3].error);
    let saved = &s.doc.history[3].entries[0].selection;
    assert!(matches!(saved[..], [Pick::Edge { .. }]), "the step keeps its pick: {saved:?}");
    run(&mut s, &back(2));
    assert_eq!(s.doc.history[3].entries[0].selection, picked(&built(&two_holes())));

    let mut s = built(&two_holes());
    run(&mut s, &("sketch", json!({"plane": "xy"})));
    run(&mut s, &("rectangle", json!({"center": [0, 60], "size": [10, 10]})));
    let sketch = s.active_sketch.unwrap().0;
    run(&mut s, &("exit_sketching", json!({})));
    s.selection = picked(&s);
    run(&mut s, &("extrude", json!({"sketch": sketch, "region": 0, "distance": 50, "result": "new"})));
    run(&mut s, &out(2));
    assert!(!failed(&s, 4), "an area given by its number: {:?}", s.doc.history[4].error);
    assert_eq!(s.doc.bodies.len(), 2);

    // The body a gone edge was picked on is still the one to move.
    let mut s = built(&two_holes());
    s.selection = picked(&s);
    run(&mut s, &("translate", json!({"by": [50, 0, 0]})));
    run(&mut s, &out(2));
    assert!(!failed(&s, 3), "a body picked by its edge: {:?}", s.doc.history[3].error);
    assert_eq!(s.kernel.bounds(&s.doc.bodies[0].shape).unwrap().max.x.round(), 250.0);
}

#[test]
fn a_selected_face_counts_beside_a_target() {
    let boss = json!({"kind": "box", "at": [-100, 0, 20], "length": 60, "width": 60, "height": 30, "result": "union"});
    let mut s = built(&[("primitive", board()), ("primitive", boss), ("offset_plane", json!({"from": "xy", "distance": 90}))]);
    let plane = s.doc.planes[0].id.0;
    s.selection = vec![Pick::Face { body: s.doc.bodies[0].id, face: face_at(&s, [-100.0, 0.0, 50.0]) }];
    let to = json!({"distance": 1, "extent": "to_object", "to": {"plane": plane}, "result": "union"});
    run(&mut s, &("extrude", to));
    let high = |s: &Session| s.kernel.bounds(&s.doc.bodies[0].shape).unwrap().max.z.round();
    assert_eq!(high(&s), 90.0);
    run(&mut s, &out(1));
    assert_eq!((s.doc.history[3].error.as_deref(), high(&s)), (Some(crate::refs::GONE), 20.0));
    run(&mut s, &back(1));
    assert_eq!((s.doc.history[3].error.as_deref(), high(&s)), (None, 90.0));
}

/// The board with two holes, then many steps that change no shape: more than a rebuild keeps the models after.
fn long_history() -> Session {
    let mut s = built(&two_holes());
    for k in 0..260 {
        run(&mut s, &("rename", json!({"item": 1, "name": format!("Board {k}")})));
    }
    s
}

#[test]
fn a_step_gets_its_number_and_origins_when_its_made() {
    let made_whole = |s: &Session, what: &str| {
        let step = s.doc.history.last().unwrap();
        let origin = step.entries[0].refs[0].origin.as_ref();
        assert!(step.number.is_some() && origin.is_some_and(|o| Some(o.step) == s.doc.history[2].number), "{what}: {step:?}");
    };
    for (name, mut s) in [("short", built(&two_holes())), ("long", long_history())] {
        let feature = rounded(&s, "fillet", HOLE_2);
        run(&mut s, &feature);
        made_whole(&s, name);
        run(&mut s, &("undo", json!({})));
        run(&mut s, &feature);
        made_whole(&s, &format!("{name}, after undo"));
        s.amend("fillet", &json!({"body": 1, "edges": [edge_at(&built(&two_holes()), HOLE_2)], "radius": 3})).unwrap();
        made_whole(&s, &format!("{name}, pulled again"));
        run(&mut s, &("undo", json!({})));
        run(&mut s, &edit(1, json!({"length": 50})));
        let feature = rounded(&s, "fillet", HOLE_2);
        run(&mut s, &feature);
        made_whole(&s, &format!("{name}, after a rebuild"));
    }
}

#[test]
fn a_fillet_stays_on_its_edge_past_the_models_kept() {
    let mut s = long_history();
    let feature = rounded(&s, "fillet", HOLE_2);
    run(&mut s, &feature);
    follows_hole_2(&mut s);
    run(&mut s, &out(1));
    follows_hole_2(&mut s);
    let mut s = reopened(&mut s, "long", older);
    follows_hole_2(&mut s);
}

#[test]
fn a_preview_before_the_first_rebuild_shows_what_the_edit_makes() {
    for change in [out(2), out(1), edit(1, json!({"length": 40}))] {
        let mut s = reopened(&mut filleted(), "preview", older);
        let before = s.doc.history.clone();
        let shown = s.fork_for_preview().preview(change.0, &change.1).unwrap();
        assert!(s.fills.last.lock().unwrap().is_some(), "the next preview needn't look for the origins again");
        let again = s.preview(change.0, &change.1).unwrap();
        assert!(s.doc.history == before);
        run(&mut s, &change);
        let volume = |b: &shapecraft_doc::Body| s.kernel.mass_props(&b.shape).unwrap().volume;
        for doc in [shown, again] {
            assert!(doc.history == s.doc.history, "{change:?}");
            assert!((volume(&doc.bodies[0]) - volume(&s.doc.bodies[0])).abs() < 1e-6, "{change:?}");
        }
    }
}

#[test]
fn nothing_is_filled_in_where_nothing_is_rebuilt() {
    let mut s = reopened(&mut filleted(), "exit", older);
    run(&mut s, &("sketch", json!({"plane": "xy"})));
    run(&mut s, &("circle", json!({"center": [0, 0], "radius": 5})));
    let before = s.doc.history.clone();
    run(&mut s, &("exit_sketching", json!({})));
    assert!(s.doc.history == before, "leaving a new sketch");
    s.execute("edit_step", &json!({"step": 3, "params": {"radius": 1000}})).unwrap_err();
    assert!(s.doc.history == before, "an edit that's refused");
    // (This runs the steps again, but not twice.)
    run(&mut s, &("set_variable", json!({"name": "wide", "value": "50"})));
    assert!(s.fills.last.lock().unwrap().is_none(), "a variable that no step uses");
    run(&mut s, &edit(1, json!({"length": "wide"})));
    run(&mut s, &("set_variable", json!({"name": "wide", "value": "40"})));
    assert!(on_hole_2(&s));
    follows_hole_2(&mut s);
}

#[test]
fn an_edit_goes_on_when_filling_in_origins_fails_inside() {
    let mut s = reopened(&mut filleted(), "inside", older);
    crate::origins::FAIL_INSIDE.set(true);
    let shown = s.fork_for_preview().preview("edit_step", &json!({"step": 1, "params": {"length": 40}})).is_ok();
    let edited = s.execute("edit_step", &json!({"step": 1, "params": {"length": 40}})).is_ok();
    crate::origins::FAIL_INSIDE.set(false);
    assert!(shown && edited && on_hole_2(&s), "{:?}", works_on(&s, "fillet"));
    follows_hole_2(&mut s);
}

/// Two holes, a third one with its wall pushed out, a row of cuts and a rounded corner, as saved without origins.
fn older_with_a_pushed_wall(name: &str) -> Session {
    let mut s = built(&two_holes());
    run(&mut s, &("primitive", json!({"kind": "cylinder", "at": [0, 60, -10], "diameter": 20, "height": 40, "result": "subtract"})));
    let shape = s.doc.bodies[0].shape.clone();
    let faces = 0..s.kernel.face_count(&shape).unwrap();
    let wall = faces.into_iter().find(|f| s.kernel.face_plane(&shape, *f).unwrap().is_none()).unwrap();
    run(&mut s, &("offset_face", json!({"body": 1, "faces": [wall], "distance": -3})));
    run(&mut s, &("primitive", json!({"kind": "box", "at": [-150, -70, -10], "length": 10, "width": 10, "height": 40})));
    let hole = s.doc.bodies.last().unwrap().id.0;
    let row = json!({"items": [hole], "direction": [1, 0, 0], "spacing": 30, "count": 8, "result": "subtract", "from": [1]});
    run(&mut s, &("pattern", row));
    let corner = edge_at(&s, CORNERS[0]);
    run(&mut s, &("fillet", json!({"body": 1, "edges": [corner], "radius": 2})));
    reopened(&mut s, name, older)
}

/// The size of the model and what each step came out as.
fn outcome(s: &mut Session) -> (f64, Vec<Option<String>>) {
    (super::volume(s), s.doc.history.iter().map(|h| h.error.clone()).collect())
}

/// Runs `stopped` on a copy of the session, then makes the edit it was stopped in: it comes out as if nothing had been.
fn leaves_nothing_behind(name: &str, stopped: impl FnOnce(Session) + Send + 'static) {
    let mut s = older_with_a_pushed_wall(name);
    let mut other = older_with_a_pushed_wall(&format!("{name}-other"));
    let fork = s.fork();
    std::thread::spawn(move || stopped(fork)).join().unwrap();
    for edit in [out(6), back(6)] {
        run(&mut s, &edit);
        run(&mut other, &edit);
        let (got, want) = (outcome(&mut s), outcome(&mut other));
        assert!(want.1.iter().all(Option::is_none), "{:?}", want.1);
        assert_eq!(got.1, want.1);
        assert!((got.0 - want.0).abs() < 1.0, "{} instead of {}", got.0, want.0);
        assert!(s.doc.history == other.doc.history, "the picks have the same origins");
    }
}

#[test]
fn a_canceled_edit_leaves_nothing_of_its_rebuild_behind() {
    leaves_nothing_behind("canceled-edit", |mut fork| {
        fork.kernel.cancellable(true);
        fork.kernel.cancel(true);
        let (id, params) = out(6);
        fork.execute(id, &params).unwrap();
        assert!(fork.doc.history[4].error.is_some(), "it was stopped");
        fork.kernel.cancel(false);
    });
}

#[test]
fn a_preview_out_of_time_leaves_nothing_of_its_rebuild_behind() {
    leaves_nothing_behind("preview-out-of-time", |mut fork| {
        fork.kernel.time_limit(Some(1e-9));
        std::thread::sleep(std::time::Duration::from_millis(5));
        let (id, params) = out(6);
        let doc = fork.preview(id, &params).unwrap();
        assert!(doc.history[4].error.is_some(), "it was stopped");
    });
}

#[test]
fn an_edit_frees_what_was_worked_out_for_its_previews() {
    let mut s = older_with_a_pushed_wall("fills-freed");
    let (id, params) = out(6);
    s.fork_for_preview().preview(id, &params).unwrap();
    assert!(s.fills.last.lock().unwrap().is_some());
    run(&mut s, &out(6));
    assert!(s.fills.last.lock().unwrap().is_none());
}

#[test]
fn a_fillet_only_needs_the_edges_of_the_first_body_picked() {
    for whole_first in [false, true] {
        let mut s = built(&two_holes());
        run(&mut s, &("primitive", json!({"kind": "box", "at": [0, 400, 0], "length": 50, "width": 50, "height": 20, "result": "new"})));
        let hole = json!({"kind": "box", "at": [0, 400, -10], "length": 10, "width": 10, "height": 40, "result": "subtract"});
        run(&mut s, &("primitive", hole));
        let (a, b) = (s.doc.bodies[0].id, s.doc.bodies[1].clone());
        let far = |e: &u32| s.kernel.measure(&b.shape, SubShape::Edge(*e)).unwrap().1.distance(DVec3::new(5.0, 405.0, 10.0));
        let in_hole = (0..s.kernel.edge_count(&b.shape).unwrap()).min_by(|x, y| far(x).total_cmp(&far(y))).unwrap();
        let corner = edge_at(&s, CORNERS[0]);
        s.selection = vec![Pick::Edge { body: a, edge: corner }, Pick::Edge { body: b.id, edge: in_hole }];
        if whole_first {
            s.selection.insert(0, Pick::Body { body: a });
            s.selection.swap(1, 2);
        }
        run(&mut s, &("fillet", json!({"radius": 2})));
        assert!(!failed(&s, 5));
        run(&mut s, &out(4));
        assert!(!failed(&s, 5), "whole body first: {whole_first}");
    }
}

/// Whether a step failed or is marked, and with what.
fn state(s: &Session, step: usize) -> (Option<&str>, Option<&str>) {
    let h = &s.doc.history[step];
    (h.error.as_deref(), h.missing.as_deref())
}

const FINE: (Option<&str>, Option<&str>) = (None, None);
const MARKED: (Option<&str>, Option<&str>) = (None, Some(crate::refs::GONE));
const FAILED: (Option<&str>, Option<&str>) = (Some(crate::refs::GONE), None);

/// The board with two holes and a fillet (step 3) on its corner and on the second hole's edge.
fn filleted_twice() -> Session {
    let mut s = built(&two_holes());
    let edges = [edge_at(&s, CORNERS[0]), edge_at(&s, HOLE_2)];
    run(&mut s, &("fillet", json!({"body": 1, "edges": edges, "radius": 2})));
    s
}

/// The size of the board without the second hole, with only its corner rounded.
fn only_the_corner() -> f64 {
    let mut s = built(&two_holes()[..2]);
    let feature = rounded(&s, "fillet", CORNERS[0]);
    run(&mut s, &feature);
    super::volume(&mut s)
}

fn assert_volume(s: &mut Session, want: f64) {
    let got = super::volume(s);
    assert!((got - want).abs() < 1e-6, "{got} instead of {want}");
}

#[test]
fn the_rest_of_a_fillet_stays() {
    let mut s = filleted_twice();
    let (whole, saved) = (super::volume(&mut s), s.doc.history[3].entries[0].params.clone());
    run(&mut s, &out(2));
    assert_eq!(state(&s, 3), MARKED);
    assert_volume(&mut s, only_the_corner());
    let kept = &s.doc.history[3].entries[0].params["edges"];
    assert_eq!(kept.as_array().unwrap().len(), 2, "the step keeps its picks: {kept}");
    run(&mut s, &back(2));
    assert_eq!(state(&s, 3), FINE);
    assert_volume(&mut s, whole);
    assert_eq!(s.doc.history[3].entries[0].params, saved);

    // The same with the edges selected.
    let mut s = built(&two_holes());
    let body = s.doc.bodies[0].id;
    s.selection = [HOLE_2, CORNERS[0]].map(|at| Pick::Edge { body, edge: edge_at(&s, at) }).to_vec();
    run(&mut s, &("fillet", json!({"radius": 2})));
    run(&mut s, &out(2));
    assert_eq!(state(&s, 3), MARKED);
    assert_volume(&mut s, only_the_corner());
    assert_eq!(s.doc.history[3].entries[0].selection.len(), 2);
    run(&mut s, &back(2));
    assert_eq!(state(&s, 3), FINE);
    assert_volume(&mut s, whole);
}

#[test]
fn a_fillet_with_nothing_left_fails() {
    let mut s = filleted();
    run(&mut s, &out(2));
    assert_eq!(state(&s, 3), FAILED);
}

#[test]
fn a_step_that_needs_one_of_them_fails() {
    let wall = [95.0, 0.0, 10.0];
    let to = |s: &Session| json!({"body": 1, "face": face_at(s, wall)});

    let mut s = built(&two_holes());
    run(&mut s, &("sketch", json!({"origin": [-300, 0, 60], "normal": [1, 0, 0]})));
    run(&mut s, &("rectangle", json!({"center": [0, 0], "size": [10, 10]})));
    let sketch = s.active_sketch.unwrap().0;
    let extrude = json!({"sketch": sketch, "region": 0, "distance": 1, "extent": "to_object", "to": to(&s), "result": "new"});
    run(&mut s, &("extrude", extrude));
    run(&mut s, &out(2));
    assert_eq!(state(&s, 4), FAILED, "up to a face");

    let mut s = built(&two_holes());
    let about = json!({"body": 1, "edge": edge_at(&s, HOLE_2)});
    run(&mut s, &("rotate", json!({"items": [1], "about": about, "angle": 30})));
    run(&mut s, &out(2));
    assert_eq!(state(&s, 3), FAILED, "about an edge");

    let mut s = built(&two_holes());
    let faces = [face_at(&s, wall)];
    run(&mut s, &("offset_face", json!({"body": 1, "faces": faces, "distance": -5})));
    run(&mut s, &out(2));
    assert_eq!(state(&s, 3), FAILED, "the only face");

    // Each of the two planes is needed.
    let mut s = built(&two_holes());
    let body = s.doc.bodies[0].id;
    s.selection = [[200.0, 0.0, 10.0], wall].map(|at| Pick::Face { body, face: face_at(&s, at) }).to_vec();
    run(&mut s, &("midplane", json!({})));
    run(&mut s, &out(2));
    assert_eq!(state(&s, 3), FAILED, "between two faces");
}

#[test]
fn a_step_without_what_is_gone() {
    use crate::refs::Gone;
    let body = shapecraft_doc::ItemId(1);
    let gone = [Gone::Face(body, 90), Gone::Edge(body, 91)].into();
    let (face, edge) = (|face| Pick::Face { body, face }, |edge| Pick::Edge { body, edge });
    let left = |command: &str, params: Value, selection: Vec<Pick>| {
        let e = shapecraft_doc::LogEntry {
            command: command.into(),
            params,
            selection,
            active_sketch: None,
            refs: Vec::new(),
            areas: Vec::new(),
        };
        crate::refs::without(&e, &gone).map(|e| e.params)
    };
    let cases = [
        ("numbers", json!({"body": 1, "edges": [91, 2]}), Some(json!({"body": 1, "edges": [2]}))),
        ("a face's number isn't an edge's", json!({"body": 1, "edges": [90]}), Some(json!({"body": 1, "edges": [90]}))),
        ("another body's", json!({"body": 2, "faces": [90]}), Some(json!({"body": 2, "faces": [90]}))),
        ("an empty list", json!({"body": 1, "faces": []}), Some(json!({"body": 1, "faces": []}))),
        ("the only number", json!({"body": 1, "faces": [90]}), None),
        (
            "objects",
            json!({"items": [{"body": 1, "face": 90}, {"body": 1, "edge": 2}, {"body": 1, "edge": 91}]}),
            Some(json!({"items": [{"body": 1, "edge": 2}]})),
        ),
        ("the only object", json!({"edges": [{"body": 1, "edge": 91}]}), None),
        (
            "the only object beside a body",
            json!({"items": [1], "edges": [{"body": 1, "edge": 91}]}),
            Some(json!({"items": [1], "edges": []})),
        ),
        (
            "all of a further body's",
            json!({"body": 2, "faces": [2], "more": [{"body": 1, "faces": [90]}]}),
            Some(json!({"body": 2, "faces": [2], "more": []})),
        ),
        (
            "all of the first body's",
            json!({"body": 1, "faces": [90], "more": [{"body": 2, "faces": [90]}]}),
            Some(json!({"body": 1, "faces": [], "more": [{"body": 2, "faces": [90]}]})),
        ),
        ("all of every body's", json!({"body": 1, "faces": [90], "more": [{"body": 1, "faces": [90]}]}), None),
        (
            "an object with nothing left",
            json!({"faces": [{"body": 1, "faces": [90]}, {"body": 1, "faces": [90, 2]}]}),
            Some(json!({"faces": [{"body": 1, "faces": [2]}]})),
        ),
        ("the only object with nothing left", json!({"faces": [{"body": 1, "faces": [90]}]}), None),
        ("a list that is needed by itself", json!({"profiles": [{"body": 1, "face": 90}], "items": [1]}), None),
        ("a single one", json!({"body": 1, "edges": [2], "face": 90}), None),
        ("a target", json!({"body": 1, "faces": [2], "to": {"body": 1, "face": 90}}), None),
        ("an object in one that's in a list", json!({"list": [{"to": {"body": 1, "face": 90}}, {"to": {"body": 1, "face": 2}}]}), None),
    ];
    for (name, params, want) in cases {
        assert_eq!(left("any", params, Vec::new()), want, "{name}");
    }
    let along = json!({"path": {"body": 1, "edge": 2}});
    for (command, params, selection, runs) in [
        ("sweep", json!({}), vec![face(90), edge(2)], false),
        ("sweep", json!({}), vec![face(2), edge(91)], false),
        ("sweep", json!({}), vec![face(2), edge(91), edge(3)], true),
        ("sweep", along, vec![face(2), edge(91)], true),
        ("axis_2planes", json!({}), vec![face(2), face(90)], false),
        ("loft", json!({}), vec![face(2), face(90), face(3)], true),
        ("primitive", json!({}), vec![edge(91)], true),
    ] {
        assert_eq!(left(command, params, selection.clone()).is_some(), runs, "{command} {selection:?}");
    }
}

#[test]
fn a_step_whose_rest_fails_has_no_mark() {
    let block = |z: f64| ("primitive", json!({"kind": "box", "at": [0, 0, z], "length": 20, "width": 20, "height": 10, "result": "new"}));
    let mut s = built(&[block(0.0), block(60.0)]);
    let face = |s: &Session, k: usize, z: f64| {
        let b = &s.doc.bodies[k];
        let at = |f: &u32| (s.kernel.measure(&b.shape, SubShape::Face(*f)).unwrap().1.z - z).abs() < 1e-6;
        json!({"body": b.id.0, "face": (0..6).find(at).unwrap()})
    };
    let profiles = [face(&s, 0, 10.0), face(&s, 1, 60.0)];
    run(&mut s, &("loft", json!({"profiles": profiles, "result": "new"})));
    assert_eq!(state(&s, 2), FINE);
    run(&mut s, &out(1));
    let (error, missing) = state(&s, 2);
    assert!(error.is_some() && missing.is_none(), "{error:?} {missing:?}");
    run(&mut s, &back(1));
    assert_eq!(state(&s, 2), FINE);
}

#[test]
fn a_fillet_never_goes_on_to_another_body() {
    let other = |s: &mut Session| {
        run(s, &("primitive", json!({"kind": "box", "at": [0, 400, 0], "length": 50, "width": 50, "height": 20, "result": "new"})));
    };
    // Each time on an edge of the hole first, then on one of the other body: alone, or before another one of the board.
    for (more, want) in [(false, FAILED), (true, MARKED)] {
        let mut s = built(&two_holes());
        other(&mut s);
        let (a, b) = (s.doc.bodies[0].id, s.doc.bodies[1].id);
        s.selection = vec![Pick::Edge { body: a, edge: edge_at(&s, HOLE_2) }, Pick::Edge { body: b, edge: 0 }, Pick::Body { body: b }];
        if more {
            s.selection.push(Pick::Edge { body: a, edge: edge_at(&s, CORNERS[0]) });
        }
        run(&mut s, &("fillet", json!({"radius": 2})));
        run(&mut s, &out(2));
        assert_eq!(state(&s, 4), want);
        assert_eq!(s.kernel.edge_count(&s.doc.bodies[1].shape).unwrap(), 12, "the other body is as it was");
        assert_volume(&mut s, 50.0 * 50.0 * 20.0 + if more { only_the_corner() } else { 400.0 * 200.0 * 20.0 - 60.0 * 60.0 * 20.0 });
    }
}

#[test]
fn a_number_taken_over_is_used_once() {
    // An edge of the hole whose number goes to another edge of the board once the hole is out.
    let edges = |s: &Session| -> Vec<DVec3> {
        let shape = &s.doc.bodies[0].shape;
        (0..s.kernel.edge_count(shape).unwrap()).map(|e| s.kernel.measure(shape, SubShape::Edge(e)).unwrap().1).collect()
    };
    let with = edges(&built(&two_holes()));
    let without = edges(&built(&two_holes()[..2]));
    let in_hole = |at: &DVec3| (at.x - 80.0).abs() < 15.1 && at.y.abs() < 15.1;
    let (lost, found) = with
        .iter()
        .enumerate()
        .filter(|(_, at)| in_hole(at))
        .find_map(|(n, _)| {
            let now = without.get(n).filter(|at| (at.z - 10.0).abs() < 1e-6)?;
            Some((n, with.iter().position(|at| at.distance(*now) < 1e-6)?))
        })
        .expect("a number that is taken over");
    assert_ne!(lost, found);
    let mut s = built(&two_holes());
    run(&mut s, &("fillet", json!({"body": 1, "edges": [lost, found], "radius": 2})));
    run(&mut s, &out(2));
    assert_eq!(state(&s, 3), MARKED);
    let mut one = built(&two_holes()[..2]);
    let feature = rounded(&one, "fillet", without[lost].to_array());
    run(&mut one, &feature);
    let want = super::volume(&mut one);
    assert_volume(&mut s, want);
}

#[test]
fn scripts_see_the_marked_steps() {
    let mut s = filleted_twice();
    let listed = |s: &mut Session| {
        let v = s.execute("inspect", &json!({})).unwrap().value;
        (v["failed_steps"].clone(), v.get("marked_steps").cloned())
    };
    assert_eq!(listed(&mut s), (json!([]), None));
    run(&mut s, &out(2));
    assert_eq!(listed(&mut s), (json!([]), Some(json!([s.doc.history[3].label]))));
    run(&mut s, &back(2));
    assert_eq!(listed(&mut s), (json!([]), None));
}

#[test]
fn the_mark_is_kept() {
    let mut s = filleted_twice();
    run(&mut s, &out(2));
    run(&mut s, &("primitive", json!({"kind": "box", "at": [0, 400, 0], "length": 50, "width": 50, "height": 20, "result": "new"})));
    assert_eq!(state(&s, 3), MARKED);
    // (The fillet's own model is taken from the last rebuild.)
    run(&mut s, &edit(4, json!({"length": 60})));
    assert_eq!(state(&s, 3), MARKED);
    run(&mut s, &("undo", json!({})));
    assert_eq!(state(&s, 3), MARKED);
    run(&mut s, &("redo", json!({})));
    assert_eq!(state(&s, 3), MARKED);
    let mut s = reopened(&mut s, "marked", |saved| assert_eq!(saved["history"][3]["missing"], crate::refs::GONE));
    assert_eq!(state(&s, 3), MARKED);
    run(&mut s, &edit(4, json!({"length": 70})));
    assert_eq!(state(&s, 3), MARKED);
    run(&mut s, &back(2));
    assert_eq!(state(&s, 3), FINE);
    run(&mut s, &("undo", json!({})));
    assert_eq!(state(&s, 3), MARKED);
    let saved = reopened(&mut s, "unmarked", |_| {});
    assert_eq!(state(&saved, 3), MARKED);
    run(&mut s, &out(3));
    assert_eq!(state(&s, 3), FINE, "a suppressed step");
}

#[test]
fn a_marked_sketch_stays_marked_as_it_grows() {
    let mut s = built(&two_holes());
    let wall = face_at(&s, [95.0, 0.0, 10.0]);
    run(&mut s, &("sketch", json!({"body": 1, "face": wall})));
    run(&mut s, &("line", json!({"a": [0, 5], "b": [5, 5]})));
    run(&mut s, &("exit_sketching", json!({})));
    run(&mut s, &out(2));
    assert_eq!(state(&s, 3), MARKED);
    run(&mut s, &("edit_sketch_step", json!({"step": 3})));
    run(&mut s, &("line", json!({"a": [0, 0], "b": [5, 5]})));
    assert_eq!(state(&s, 3), MARKED);
    run(&mut s, &("exit_sketching", json!({})));
    run(&mut s, &("primitive", json!({"kind": "box", "at": [0, 400, 0], "length": 50, "width": 50, "height": 20, "result": "new"})));
    run(&mut s, &edit(4, json!({"length": 60})));
    assert_eq!(state(&s, 3), MARKED);
}

#[test]
fn a_marked_step_does_not_refuse_an_edit() {
    let mut s = filleted_twice();
    // Over the board's end: the corner that was picked is no more.
    run(&mut s, &edit(2, json!({"at": [205, 0, -10]})));
    assert_eq!(state(&s, 3), MARKED);
    assert_volume(&mut s, only_the_corner() - 10.0 * 30.0 * 20.0);
}

#[test]
fn a_changed_variable_can_mark_a_step() {
    let mut s = built(&two_holes()[..2]);
    run(&mut s, &("set_variable", json!({"name": "long", "value": 20})));
    let hole = json!({"kind": "box", "at": [185, 0, -10], "length": "long", "width": 30, "height": 40, "result": "subtract"});
    run(&mut s, &("primitive", hole));
    let edges = [edge_at(&s, CORNERS[0]), edge_at(&s, [195.0, 15.0, 10.0])];
    run(&mut s, &("fillet", json!({"body": 1, "edges": edges, "radius": 2})));
    assert_eq!(state(&s, 3), FINE);
    // Over the board's end. (A step that newly fails would refuse it.)
    run(&mut s, &("set_variable", json!({"name": "long", "value": 40})));
    assert_eq!(state(&s, 3), MARKED);
    assert_volume(&mut s, only_the_corner() - 35.0 * 30.0 * 20.0);
}

#[test]
fn selected_edges_that_the_command_did_not_use_do_not_count() {
    let mut s = built(&two_holes());
    s.selection = vec![Pick::Edge { body: s.doc.bodies[0].id, edge: edge_at(&s, HOLE_2) }];
    run(&mut s, &("translate", json!({"items": [1], "by": [50, 0, 0]})));
    run(&mut s, &out(2));
    assert_eq!(state(&s, 3), FINE);
}

#[test]
fn a_painted_face_that_is_gone_is_left_out() {
    let mut s = built(&two_holes());
    let walls = [[95.0, 0.0, 10.0], [-50.0, 0.0, 10.0]].map(|at| face_at(&s, at));
    run(&mut s, &("set_face_color", json!({"body": 1, "faces": [walls[0]], "color": [1, 0, 0]})));
    run(&mut s, &("set_face_color", json!({"body": 1, "faces": walls, "color": [0, 1, 0]})));
    run(&mut s, &out(2));
    assert_eq!((state(&s, 3), state(&s, 4)), (FINE, FINE));
    let painted: Vec<u32> = s.doc.bodies[0].face_colors.iter().map(|(f, _)| *f).collect();
    assert_eq!(painted, [face_at(&s, [-50.0, 0.0, 10.0])]);
    run(&mut s, &back(2));
    assert_eq!(s.doc.bodies[0].face_colors.len(), 2);
}

#[test]
fn a_dimension_to_a_gone_edge_leaves_no_mark() {
    let mut s = built(&two_holes());
    let top = super::face_facing(&s, DVec3::Z);
    run(&mut s, &("sketch", json!({"body": 1, "face": top})));
    let plane = s.active_sketch().unwrap().plane;
    let [a, b] = [[140.0, -30.0, 20.0], [140.0, 30.0, 20.0]].map(|p| plane.to_local(DVec3::from(p)));
    run(&mut s, &("line", json!({"a": [a.x, a.y], "b": [b.x, b.y]})));
    let edge = json!({"kind": "body_edge", "body": 1, "edge": edge_at(&s, [95.0, 0.0, 20.0]), "shape": {"line": [0, 0, 1, 1]}});
    let elements = json!([{"kind": "segment", "entity": 0, "index": 0}, edge]);
    for value in [40, 50] {
        run(&mut s, &("constrain", json!({"kind": "point_distance", "elements": elements, "value": value})));
    }
    let linked = |s: &Session| s.doc.sketches[0].constraints.iter().find(|c| c.on_body()).cloned();
    let placed = linked(&s).unwrap().elements();
    run(&mut s, &("place_dimension", json!({"kind": "point_distance", "elements": placed, "along": 0.25, "out": -8})));
    run(&mut s, &("exit_sketching", json!({})));
    let was = linked(&s);
    assert!(matches!(was, Some(Constraint::PointDistance { value: 50.0, spot: Some(_), .. })), "{was:?}");
    run(&mut s, &out(2));
    assert_eq!(state(&s, 3), FINE);
    assert!(s.doc.sketches[0].constraints.iter().all(|c| !c.on_body()));
    run(&mut s, &back(2));
    assert_eq!((state(&s, 3), linked(&s)), (FINE, was));
}

/// The first body's edges whose middles these are.
fn edges_at(s: &Session, at: &[[f64; 3]]) -> Vec<u32> {
    at.iter().map(|at| edge_at(s, *at)).collect()
}

/// How many edges the fillet's step has a record of, and how many of those have no origin.
fn records(s: &Session) -> (usize, usize) {
    let refs = &s.doc.history.iter().find(|h| h.kind == "fillet").unwrap().entries[0].refs;
    (refs.len(), refs.iter().filter(|r| r.origin.is_none()).count())
}

#[test]
fn an_edge_picked_again_is_followed() {
    const HOLE_1: [f64; 3] = [-50.0, 30.0, 10.0];
    let mut s = built(&two_holes());
    let feature = rounded(&s, "fillet", HOLE_1);
    run(&mut s, &feature);
    // (The board as it was before the fillet has the number.)
    let again = edge_at(&built(&two_holes()), HOLE_2);
    run(&mut s, &edit(3, json!({"edges": [again]})));
    assert!(on_hole_2(&s), "{:?}", works_on(&s, "fillet"));
    assert_eq!(records(&s), (1, 0));
    assert_eq!(Some(fillet_origin(&s).step), s.doc.history[2].number);
    follows_hole_2(&mut s);
}

#[test]
fn a_marked_step_is_put_right_by_picking_again() {
    let mut s = filleted_twice();
    run(&mut s, &out(2));
    assert_eq!(state(&s, 3), MARKED);
    let corner = edge_at(&built(&two_holes()[..2]), CORNERS[0]);
    run(&mut s, &edit(3, json!({"edges": [corner]})));
    assert_eq!((state(&s, 3), records(&s)), (FINE, (1, 0)));
    assert_volume(&mut s, only_the_corner());
    run(&mut s, &back(2));
    assert_eq!((state(&s, 3), records(&s)), (FINE, (1, 0)));
    assert_volume(&mut s, only_the_corner() - 30.0 * 30.0 * 20.0);
}

#[test]
fn a_lost_picks_number_can_be_picked_again() {
    // The board with one hole, and its edges by number without it.
    let board = built(&two_holes()[..1]);
    let holed = built(&two_holes()[..2]);
    let middle = |s: &Session, e: u32| s.kernel.measure(&s.doc.bodies[0].shape, SubShape::Edge(e)).unwrap().1;
    let count = |s: &Session| s.kernel.edge_count(&s.doc.bodies[0].shape).unwrap();
    let in_hole = |e: &u32| middle(&holed, *e).x.abs() < 150.0 && middle(&holed, *e).y.abs() < 50.0;
    let lost = (0..count(&board)).find(in_hole).unwrap();
    let at = middle(&board, lost);

    let mut s = built(&two_holes()[..2]);
    run(&mut s, &("fillet", json!({"body": 1, "edges": [lost], "radius": 2})));
    run(&mut s, &out(1));
    assert_eq!(state(&s, 2), FAILED);
    run(&mut s, &edit(2, json!({"edges": [lost]})));
    for change in [None, Some(back(1))] {
        change.iter().for_each(|c| run(&mut s, c));
        assert_eq!((state(&s, 2), records(&s)), (FINE, (1, 0)));
        assert!(works_on(&s, "fillet").is_some_and(|now| DVec3::from(now).distance(at) < 1e-6));
    }
}

/// [`face_at`] on the body at `k`.
fn face_on(s: &Session, k: usize, at: [f64; 3]) -> u32 {
    let shape = &s.doc.bodies[k].shape;
    let d = |f: &u32| s.kernel.measure(shape, SubShape::Face(*f)).unwrap().1.distance(DVec3::from(at));
    (0..s.kernel.face_count(shape).unwrap()).min_by(|a, b| d(a).total_cmp(&d(b))).unwrap()
}

/// The board with two holes, and a block (step 3) with a 20 mm hole (step 4).
fn board_and_block() -> Session {
    let mut s = built(&two_holes());
    run(&mut s, &("primitive", json!({"kind": "box", "at": [0, 400, 0], "length": 50, "width": 50, "height": 20, "result": "new"})));
    run(&mut s, &("primitive", cut([0.0, 400.0], 20.0, 20.0)));
    assert_eq!(s.doc.bodies.len(), 2);
    s
}

#[test]
fn an_offset_on_two_bodies_does_the_rest() {
    let mut s = board_and_block();
    let plain = super::volume(&mut s);
    let walls = [(0, [95.0, 0.0, 10.0]), (1, [10.0, 400.0, 10.0])].map(|(k, at)| (s.doc.bodies[k].id, face_on(&s, k, at)));
    let [(a, wall_a), (b, wall_b)] = walls;
    let named = |(a, wall_a): (shapecraft_doc::ItemId, u32), (b, wall_b): (shapecraft_doc::ItemId, u32)| json!({"body": a.0, "faces": [wall_a], "more": [{"body": b.0, "faces": [wall_b]}], "distance": -5});
    let picked = walls.map(|(body, face)| Pick::Face { body, face }).to_vec();
    let ways = [(named(walls[0], walls[1]), vec![]), (named((b, wall_b), (a, wall_a)), vec![]), (json!({"distance": -5}), picked)];
    for (params, selection) in ways {
        let mut s = board_and_block();
        s.selection = selection;
        run(&mut s, &("offset_face", params));
        let offset = plain - 30.0 * 5.0 * 20.0 - 20.0 * 5.0 * 20.0;
        assert_volume(&mut s, offset);
        run(&mut s, &out(2));
        assert_eq!(state(&s, 5), MARKED);
        assert_volume(&mut s, plain + 30.0 * 30.0 * 20.0 - 20.0 * 5.0 * 20.0);
        run(&mut s, &out(4));
        assert_eq!(state(&s, 5), FAILED);
        assert_volume(&mut s, plain + 30.0 * 30.0 * 20.0 + 20.0 * 20.0 * 20.0);
        run(&mut s, &back(2));
        assert_eq!(state(&s, 5), MARKED);
        run(&mut s, &back(4));
        assert_eq!(state(&s, 5), FINE);
        assert_volume(&mut s, offset);
    }
}

#[test]
fn a_rotate_of_bodies_and_a_gone_face_does_the_rest() {
    let mut s = board_and_block();
    let [board, block] = [0, 1].map(|k| s.doc.bodies[k].id.0);
    let turn = |more: Value| {
        let mut params = json!({"items": [block], "origin": [95, 0, 0], "axis": [0, 0, 1], "angle": 5});
        params.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        ("rotate", params)
    };
    let wall = face_at(&s, [95.0, 0.0, 10.0]);
    run(&mut s, &turn(json!({"faces": [{"body": board, "faces": [wall]}]})));
    assert_eq!(state(&s, 5), FINE);
    run(&mut s, &out(2));
    assert_eq!(state(&s, 5), MARKED);
    let mut alone = board_and_block();
    run(&mut alone, &turn(json!({})));
    let low = |s: &Session| s.kernel.bounds(&s.doc.bodies[1].shape).unwrap().min;
    assert!(low(&s).distance(low(&alone)) < 1e-6, "{} instead of {}", low(&s), low(&alone));
}

#[test]
fn history_shows_a_marked_mirrors_own_holes() {
    let holes = [[-150.0, -50.0], [-100.0, -50.0]];
    // (The third one isn't mirrored, and looks much like the first.)
    let mut s = built(&[("primitive", board())]);
    for at in [holes[0], holes[1], [-150.0, -10.0]] {
        run(&mut s, &("primitive", cut(at, 20.0, 20.0)));
    }
    let walls: Vec<u32> = holes
        .iter()
        .flat_map(|[x, y]| [[x + 10.0, *y, 10.0], [x - 10.0, *y, 10.0], [*x, y + 10.0, 10.0], [*x, y - 10.0, 10.0]])
        .map(|at| face_at(&s, at))
        .collect();
    let faces = json!([{"body": 1, "faces": walls}]);
    run(&mut s, &("mirror", json!({"origin": [0, 0, 0], "normal": [1, 0, 0], "faces": faces, "copy": false})));
    assert_eq!(state(&s, 4), FINE);
    run(&mut s, &out(1));
    assert_eq!(state(&s, 4), MARKED);
    let shown = s.step_mirrored(4).expect("models kept");
    let span = |all: &[std::sync::Arc<shapecraft_kernel::Mesh>]| {
        let x = all.iter().flat_map(|m| &m.positions).map(|p| p[0]);
        [x.clone().fold(f32::MAX, f32::min), x.fold(f32::MIN, f32::max)].map(f32::round)
    };
    assert_eq!((span(&shown.made), span(&shown.was)), ([90.0, 110.0], [-110.0, -90.0]));
}

/// Where the edges of the first body are, by number.
fn middles(s: &Session) -> Vec<DVec3> {
    let shape = &s.doc.bodies[0].shape;
    (0..s.kernel.edge_count(shape).unwrap()).map(|e| s.kernel.measure(shape, SubShape::Edge(e)).unwrap().1).collect()
}

#[test]
fn an_edge_picked_again_on_a_suppressed_step_is_followed() {
    // An edge of the first hole whose number one of the second hole has once the first is out.
    let steps = two_holes();
    let (with, without) = (middles(&built(&steps)), middles(&built(&[steps[0].clone(), steps[2].clone()])));
    let around = |at: &DVec3, x: f64, half: f64| (at.x - x).abs() < half + 0.1 && at.y.abs() < half + 0.1;
    let both = with.iter().zip(&without).position(|(was, now)| around(was, -80.0, 30.0) && around(now, 80.0, 15.0));
    let n = both.expect("a number that both have");
    // Out of the model by itself, and behind a breakpoint.
    let held = [out(3), ("set_breakpoint", json!({"before": 3}))];
    let runs = [back(3), ("set_breakpoint", json!({}))];
    for (hold, go_on) in held.iter().zip(&runs) {
        let mut s = built(&steps);
        run(&mut s, &("fillet", json!({"body": 1, "edges": [n], "radius": 2})));
        run(&mut s, hold);
        run(&mut s, &out(1));
        let step = s.all_steps().iter().position(|h| h.kind == "fillet").unwrap();
        run(&mut s, &edit(step, json!({"edges": [n]})));
        run(&mut s, go_on);
        for change in [None, Some(back(1))] {
            change.iter().for_each(|c| run(&mut s, c));
            assert_eq!((state(&s, 3), records(&s)), (FINE, (1, 0)), "{}", hold.0);
            let at = works_on(&s, "fillet").map(DVec3::from).unwrap();
            assert!(at.distance(without[n]) < 1e-6, "{}: {at} instead of {}", hold.0, without[n]);
        }
    }
}

#[test]
fn a_lost_number_another_edge_has_is_not_used() {
    let (with, without) = (middles(&built(&two_holes())), middles(&built(&two_holes()[..2])));
    let in_hole = |at: &DVec3| (at.x - 80.0).abs() < 15.1 && at.y.abs() < 15.1;
    let lost = with.iter().zip(&without).position(|(was, _)| in_hole(was)).expect("a number that is taken over");
    let mut s = built(&two_holes());
    let edges = [edge_at(&s, CORNERS[0]), u32::try_from(lost).unwrap()];
    run(&mut s, &("fillet", json!({"body": 1, "edges": edges, "radius": 2})));
    let whole = super::volume(&mut s);
    run(&mut s, &out(2));
    assert_eq!(state(&s, 3), MARKED);
    assert_volume(&mut s, only_the_corner());
    run(&mut s, &back(2));
    assert_eq!(state(&s, 3), FINE);
    assert_volume(&mut s, whole);
}

#[test]
fn a_changed_radius_keeps_the_picks() {
    let mut s = filleted_twice();
    run(&mut s, &out(2));
    run(&mut s, &edit(3, json!({"radius": 3})));
    assert_eq!((state(&s, 3), records(&s)), (MARKED, (2, 0)));
    run(&mut s, &back(2));
    assert_eq!((state(&s, 3), records(&s)), (FINE, (2, 0)));
    let mut both = built(&two_holes());
    let edges = edges_at(&both, &[CORNERS[0], HOLE_2]);
    run(&mut both, &("fillet", json!({"body": 1, "edges": edges, "radius": 3})));
    assert_volume(&mut s, super::volume(&mut both));
}

/// The board with 20 holes (steps 1 to 20) and a fillet on all their upright edges.
fn eighty_edges() -> Session {
    let mut s = built(&[("primitive", board())]);
    let mut corners = Vec::new();
    for k in 0..20 {
        let [x, y] = [-180.0 + 40.0 * f64::from(k % 10), -50.0 + 100.0 * f64::from(k / 10)];
        run(&mut s, &("primitive", cut([x, y], 20.0, 20.0)));
        corners.extend([[-10.0, -10.0], [10.0, -10.0], [10.0, 10.0], [-10.0, 10.0]].map(|[u, v]| [x + u, y + v, 10.0]));
    }
    let edges = edges_at(&s, &corners);
    run(&mut s, &("fillet", json!({"body": 1, "edges": edges, "radius": 2})));
    s
}

#[test]
fn eighty_edges_are_followed() {
    let mut s = eighty_edges();
    // What a fillet takes from each hole's corner.
    let corner = (4.0 - std::f64::consts::PI) * 20.0;
    let holes = |n: f64, edges: f64| 400.0 * 200.0 * 20.0 - n * 20.0 * 20.0 * 20.0 + edges * corner;
    assert_eq!(records(&s), (80, 0));
    assert_volume(&mut s, holes(20.0, 80.0));
    run(&mut s, &out(7));
    assert_eq!(state(&s, 21), MARKED);
    assert_volume(&mut s, holes(19.0, 76.0));
    run(&mut s, &back(7));
    assert_eq!((state(&s, 21), records(&s)), (FINE, (80, 0)));
    assert_volume(&mut s, holes(20.0, 80.0));
}

#[test]
#[ignore = "timing"]
fn speed_of_many_picks() {
    let timed = |s: &mut Session, name: &str, last: usize| {
        for (what, cmd) in [("out", out(1)), ("back", back(1)), ("out", out(1)), ("back", back(1))] {
            let started = std::time::Instant::now();
            let done = s.execute(cmd.0, &cmd.1).err();
            println!("{name}: hole {what}, {} ms, {done:?} {:?}", started.elapsed().as_millis(), state(s, last));
        }
    };
    let mut s = eighty_edges();
    timed(&mut s, "80 edges", 21);

    // A hole of its own (step 1), 250 smaller ones cut at once, and a fillet on the upright edges of those.
    let mut s = built(&[("primitive", board()), ("primitive", cut([-195.0, 95.0], 4.0, 4.0))]);
    let small = json!({"kind": "box", "at": [-187.0, -90, -10], "length": 6, "width": 6, "height": 40, "result": "new"});
    run(&mut s, &("primitive", small));
    for (direction, spacing, count) in [([1, 0, 0], 15, 25), ([0, 1, 0], 18, 10)] {
        let items: Vec<u64> = s.doc.bodies[1..].iter().map(|b| b.id.0).collect();
        run(&mut s, &("pattern", json!({"items": items, "direction": direction, "spacing": spacing, "count": count})));
    }
    let tools: Vec<u64> = s.doc.bodies[1..].iter().map(|b| b.id.0).collect();
    assert_eq!(tools.len(), 250);
    run(&mut s, &("subtract", json!({"target": 1, "tools": tools})));
    let shape = &s.doc.bodies[0].shape;
    let upright = |e: &u32| {
        let at = s.kernel.measure(shape, SubShape::Edge(*e)).unwrap().1;
        (at.z - 10.0).abs() < 1e-6 && at.x.abs() < 191.0
    };
    let edges: Vec<u32> = (0..s.kernel.edge_count(shape).unwrap()).filter(upright).collect();
    println!("{} edges", edges.len());
    let started = std::time::Instant::now();
    run(&mut s, &("fillet", json!({"body": 1, "edges": edges, "radius": 1})));
    println!("the fillet: {} ms, records {:?}", started.elapsed().as_millis(), records(&s));
    let last = s.doc.history.len() - 1;
    timed(&mut s, "1000 edges", last);
}

const LINE_LOST: (Option<&str>, Option<&str>) = (None, Some(crate::refs::LINE_GONE));

/// A corner of the pocket's board, on its top.
type Corner = [f64; 2];
/// What part A of the pocket adds to the line projected from the hole's edge.
const PART_A: [Corner; 4] = [[2.5, 2.5], [-2.0, 2.5], [-2.0, -2.5], [2.5, -2.5]];
const PART_B: [Corner; 5] = [[-8.0, -6.0], [-5.0, -6.0], [-5.0, -3.5], [-8.0, -3.5], [-8.0, -6.0]];
const LARGE_B: [Corner; 5] = [[-9.0, 3.0], [0.0, 3.0], [0.0, 7.5], [-9.0, 7.5], [-9.0, 3.0]];
/// The pocket's board with its hole.
const HOLED: f64 = 20.0 * 16.0 * 5.0 - 5.0 * 5.0 * 5.0;

/// Draws lines from corner to corner in the open sketch.
fn draw(s: &mut Session, corners: &[Corner]) {
    let plane = s.active_sketch().unwrap().plane;
    for w in corners.windows(2) {
        let [a, b] = [w[0], w[1]].map(|[x, y]| plane.to_local(DVec3::new(x, y, plane.origin.z)).to_array());
        run(s, &("line", json!({"a": a, "b": b})));
    }
}

/// The number of the first sketch's area of this size.
fn area(s: &Session, size: f64) -> u32 {
    s.doc.sketches[0].regions().iter().find(|r| (r.area - size).abs() < 1e-6).expect("an area of that size").index
}

/// A board with a square hole (step 1) and a sketch (step 2) on its top: the rectangle `b`, then the line projected from
/// the hole's left edge (`LINE`) with three more that close part A. The sketch is still open.
fn pocket_sketch(b: &[Corner; 5]) -> Session {
    let mut s = built(&[
        ("primitive", json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 16, "height": 5})),
        ("primitive", cut([5.0, 0.0], 5.0, 5.0)),
    ]);
    let top = super::face_facing(&s, DVec3::Z);
    run(&mut s, &("sketch", json!({"body": 1, "face": top})));
    draw(&mut s, b);
    let edge = edge_at(&s, [2.5, 0.0, 5.0]);
    run(&mut s, &("project", json!({"edges": [{"body": 1, "edge": edge}]})));
    draw(&mut s, &PART_A);
    s
}

const LINE: u32 = 4;
const PART_A_SIZE: f64 = 4.5 * 5.0;

/// [`pocket_sketch`] with 2 mm cut into part A (step 3) and the rectangle (step 4).
fn pocket(b: &[Corner; 5], b_size: f64) -> Session {
    let mut s = pocket_sketch(b);
    run(&mut s, &("exit_sketching", json!({})));
    for size in [PART_A_SIZE, b_size] {
        let region = area(&s, size);
        let sketch = sketch_id(&s);
        run(&mut s, &("extrude", json!({"sketch": sketch, "region": region, "distance": -2, "result": "subtract"})));
    }
    assert_volume(&mut s, HOLED - 2.0 * (PART_A_SIZE + b_size));
    s
}

fn sketch_id(s: &Session) -> u64 {
    s.doc.sketches[0].id.0
}

fn lost(s: &Session) -> Vec<u32> {
    s.doc.sketches[0].lost.iter().copied().collect()
}

fn only_part_a_goes(b: &[Corner; 5], b_size: f64) {
    let mut s = pocket(b, b_size);
    let was = s.doc.sketches[0].clone();
    run(&mut s, &out(1));
    assert_eq!((state(&s, 2), lost(&s)), (LINE_LOST, vec![LINE]));
    assert_eq!((state(&s, 3), state(&s, 4)), (FAILED, FINE));
    assert_volume(&mut s, 20.0 * 16.0 * 5.0 - 2.0 * b_size);
    let now = &s.doc.sketches[0];
    assert_eq!((&now.entities, &now.constraints), (&was.entities, &was.constraints));
    run(&mut s, &back(1));
    assert!((2..5).all(|step| state(&s, step) == FINE) && lost(&s).is_empty());
    assert_volume(&mut s, HOLED - 2.0 * (PART_A_SIZE + b_size));
}

#[test]
fn only_what_the_lost_line_closed_goes() {
    only_part_a_goes(&PART_B, 7.5);
}

#[test]
fn areas_keep_their_numbers() {
    only_part_a_goes(&LARGE_B, 40.5);
}

#[test]
fn a_lost_area_counts_however_it_was_named() {
    let whole = 20.0 * 16.0 * 5.0;
    for way in ["regions", "selection", "neither"] {
        let mut s = pocket_sketch(&PART_B);
        run(&mut s, &("exit_sketching", json!({})));
        let (a, id) = (area(&s, PART_A_SIZE), sketch_id(&s));
        let mut params = json!({"distance": -2, "result": "subtract"});
        match way {
            "selection" => s.selection = vec![Pick::Region { sketch: s.doc.sketches[0].id, region: a }],
            _ => params["sketch"] = json!(id),
        }
        if way == "regions" {
            params["regions"] = json!([a]);
        }
        run(&mut s, &("extrude", params));
        assert_volume(&mut s, HOLED - 2.0 * PART_A_SIZE);
        run(&mut s, &out(1));
        assert_eq!(state(&s, 3), FAILED, "{way}");
        assert_volume(&mut s, whole);
        run(&mut s, &back(1));
        assert_eq!(state(&s, 3), FINE, "{way}");
        assert_volume(&mut s, HOLED - 2.0 * PART_A_SIZE);
    }
    // Both at once: the other one is still cut.
    for selected in [false, true] {
        let mut s = pocket_sketch(&PART_B);
        run(&mut s, &("exit_sketching", json!({})));
        let both = [area(&s, PART_A_SIZE), area(&s, 7.5)];
        let mut params = json!({"distance": -2, "result": "subtract"});
        if selected {
            s.selection = both.map(|region| Pick::Region { sketch: s.doc.sketches[0].id, region }).to_vec();
        } else {
            params["sketch"] = json!(sketch_id(&s));
            params["regions"] = json!(both);
        }
        run(&mut s, &("extrude", params));
        run(&mut s, &out(1));
        assert_eq!(state(&s, 3), MARKED, "selected: {selected}");
        assert_volume(&mut s, whole - 2.0 * 7.5);
        run(&mut s, &back(1));
        assert_volume(&mut s, HOLED - 2.0 * (PART_A_SIZE + 7.5));
    }
}

#[test]
fn a_feature_made_while_a_line_is_lost_stays() {
    let mut s = pocket(&PART_B, 7.5);
    run(&mut s, &out(1));
    run(&mut s, &("edit_sketch_step", json!({"step": 2})));
    draw(&mut s, &[[6.0, 4.0], [8.0, 4.0], [8.0, 6.0], [6.0, 6.0], [6.0, 4.0]]);
    run(&mut s, &("exit_sketching", json!({})));
    assert_eq!((state(&s, 2), lost(&s)), (LINE_LOST, vec![LINE]));
    let region = area(&s, 4.0);
    let sketch = sketch_id(&s);
    run(&mut s, &("extrude", json!({"sketch": sketch, "region": region, "distance": -2, "result": "subtract"})));
    assert_volume(&mut s, 20.0 * 16.0 * 5.0 - 2.0 * (7.5 + 4.0));
    run(&mut s, &back(1));
    assert_eq!(area(&s, 4.0), region);
    assert!((2..6).all(|step| state(&s, step) == FINE));
    assert_volume(&mut s, HOLED - 2.0 * (PART_A_SIZE + 7.5 + 4.0));
}

#[test]
fn own_lines_do_not_move() {
    let mut s = pocket_sketch(&PART_B);
    let point = |entity: u32, index: u32| json!({"kind": "point", "entity": entity, "index": index});
    // The three lines hang on the projected one, and on each other.
    let ends = shapecraft_doc::constraints::points(&s.doc.sketches[0].entities[LINE as usize]);
    let first = shapecraft_doc::constraints::points(&s.doc.sketches[0].entities[LINE as usize + 1])[0];
    let near = u32::from(ends[1].distance(first) < ends[0].distance(first));
    for elements in
        [[point(LINE + 1, 0), point(LINE, near)], [point(LINE + 1, 1), point(LINE + 2, 0)], [point(LINE + 3, 1), point(LINE, 1 - near)]]
    {
        run(&mut s, &("constrain", json!({"kind": "coincident", "elements": elements})));
    }
    run(&mut s, &("exit_sketching", json!({})));
    let was = s.doc.sketches[0].clone();
    assert!(was.constraints.len() >= 3);
    for change in [out(1), back(1)] {
        run(&mut s, &change);
        let now = &s.doc.sketches[0];
        assert_eq!((&now.entities, &now.constraints), (&was.entities, &was.constraints));
    }
}

#[test]
fn lines_drawn_later_keep_their_numbers() {
    let mut s = pocket_sketch(&PART_B);
    let id = s.doc.sketches[0].id;
    // The last line is moved, then one of the rectangle's is deleted: both by number.
    s.selection = vec![Pick::SketchEntity { sketch: id, entity: LINE + 3 }];
    run(&mut s, &("translate", json!({"by": [0, -1, 0]})));
    s.selection = vec![Pick::SketchEntity { sketch: id, entity: 1 }];
    run(&mut s, &("delete", json!({})));
    run(&mut s, &("exit_sketching", json!({})));
    let was = s.doc.sketches[0].entities.clone();
    run(&mut s, &out(1));
    assert_eq!((state(&s, 2), &s.doc.sketches[0].entities, lost(&s)), (LINE_LOST, &was, vec![LINE - 1]));
    run(&mut s, &back(1));
    assert_eq!((state(&s, 2), &s.doc.sketches[0].entities), (FINE, &was));
}

#[test]
fn deleting_the_lost_line_clears_the_mark() {
    let mut s = pocket_sketch(&PART_B);
    run(&mut s, &("exit_sketching", json!({})));
    run(&mut s, &out(1));
    run(&mut s, &("primitive", json!({"kind": "box", "at": [0, 400, 0], "length": 50, "width": 50, "height": 20, "result": "new"})));
    // In the past, and as the latest step.
    for later in [true, false] {
        if !later {
            run(&mut s, &delete(3));
        }
        run(&mut s, &("edit_sketch_step", json!({"step": 2})));
        assert_eq!((state(&s, 2), lost(&s)), (LINE_LOST, vec![LINE]));
        s.selection = vec![Pick::SketchEntity { sketch: s.doc.sketches[0].id, entity: LINE }];
        run(&mut s, &("delete", json!({})));
        assert_eq!((state(&s, 2), lost(&s)), (FINE, vec![]), "still open, a step after it: {later}");
        run(&mut s, &("undo", json!({})));
        assert_eq!((state(&s, 2), lost(&s)), (LINE_LOST, vec![LINE]));
        run(&mut s, &("redo", json!({})));
        run(&mut s, &("exit_sketching", json!({})));
        assert_eq!((state(&s, 2), lost(&s)), (FINE, vec![]), "closed, a step after it: {later}");
        // (Rebuilt from the start of the sketch.)
        run(&mut s, &edit(0, json!({"height": if later { 6 } else { 7 }})));
        assert_eq!((state(&s, 2), lost(&s)), (FINE, vec![]), "rebuilt, a step after it: {later}");
        while !lost(&s).contains(&LINE) {
            run(&mut s, &("undo", json!({})));
        }
        if s.active_sketch.is_some() {
            run(&mut s, &("exit_sketching", json!({})));
        }
    }
}

#[test]
fn deleting_another_line_keeps_the_lost_one() {
    let trimmed = |s: &Session| {
        let shapecraft_doc::SketchEntity::Line { a, b } = s.doc.sketches[0].entities[1] else { panic!("a line") };
        ("trim", json!({"entity": 1, "at": ((a + b) / 2.0).to_array()}))
    };
    for trim in [false, true] {
        let mut s = pocket_sketch(&PART_B);
        run(&mut s, &("exit_sketching", json!({})));
        run(&mut s, &out(1));
        run(&mut s, &("edit_sketch_step", json!({"step": 2})));
        let change = if trim { trimmed(&s) } else { ("delete", json!({})) };
        s.selection = vec![Pick::SketchEntity { sketch: s.doc.sketches[0].id, entity: 1 }];
        run(&mut s, &change);
        assert_eq!((state(&s, 2), lost(&s)), (LINE_LOST, vec![LINE - 1]), "trim: {trim}");
        run(&mut s, &("exit_sketching", json!({})));
        assert_eq!((state(&s, 2), lost(&s)), (LINE_LOST, vec![LINE - 1]), "trim: {trim}");
    }
}

#[test]
fn a_broken_or_rounded_line_is_still_lost() {
    let line = |s: &Session| s.doc.sketches[0].entities[LINE as usize].ends();
    for (command, extra) in [("break_curve", 1), ("sketch_fillet", 0)] {
        let mut s = pocket_sketch(&PART_B);
        let [a, b] = line(&s)[..] else { panic!("two ends") };
        let params = match command {
            "break_curve" => json!({"entity": LINE, "at": ((a + b) / 2.0).to_array()}),
            _ => json!({"corners": [a.to_array()], "radius": 0.5}),
        };
        run(&mut s, &(command, params));
        // (One before it, too.)
        let first = s.doc.sketches[0].entities[1].ends();
        run(&mut s, &("break_curve", json!({"entity": 1, "at": ((first[0] + first[1]) / 2.0).to_array()})));
        run(&mut s, &("exit_sketching", json!({})));
        let was = s.doc.sketches[0].entities.clone();
        run(&mut s, &out(1));
        assert_eq!((state(&s, 2), &s.doc.sketches[0].entities), (LINE_LOST, &was), "{command}");
        assert_eq!(lost(&s), (LINE + 1..=LINE + 1 + extra).collect::<Vec<_>>(), "{command}");
        run(&mut s, &back(1));
        assert_eq!((state(&s, 2), &s.doc.sketches[0].entities, lost(&s)), (FINE, &was, vec![]), "{command}");
    }
}

#[test]
fn a_lost_line_is_saved() {
    let mut s = pocket(&PART_B, 7.5);
    run(&mut s, &out(1));
    let mut s = reopened(&mut s, "lost", |saved| assert_eq!(saved["sketches"][0]["lost"], json!([LINE])));
    assert_eq!((state(&s, 2), lost(&s)), (LINE_LOST, vec![LINE]));
    assert!(s.doc.sketches[0].regions().iter().all(|r| (r.area - PART_A_SIZE).abs() > 1e-6));
    run(&mut s, &back(1));
    assert!((2..5).all(|step| state(&s, step) == FINE) && lost(&s).is_empty());
    assert_volume(&mut s, HOLED - 2.0 * (PART_A_SIZE + 7.5));
    let _ = reopened(&mut s, "whole", |saved| assert!(saved["sketches"][0].get("lost").is_none()));
}

#[test]
fn a_lost_line_is_not_exported() {
    let mut s = pocket_sketch(&PART_B);
    run(&mut s, &("exit_sketching", json!({})));
    let path = std::env::temp_dir().join(format!("shapecraft-lost-line-{}.dxf", std::process::id()));
    let lines = |s: &mut Session| {
        let sketch = sketch_id(s);
        let out = s.execute("export_sketch", &json!({"path": path, "sketch": sketch})).unwrap().value;
        std::fs::remove_file(&path).unwrap();
        out["elements"].as_u64().unwrap()
    };
    let all = lines(&mut s);
    run(&mut s, &out(1));
    assert_eq!(lines(&mut s), all - 1);
}

#[test]
fn a_projected_face_and_a_projected_sketch() {
    let holed = || {
        built(&[
            ("primitive", json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 16, "height": 5})),
            ("primitive", cut([5.0, 0.0], 5.0, 5.0)),
        ])
    };
    let above = json!({"origin": [0, 0, 30], "normal": [0, 0, 1]});
    let wall = json!({"body": 1, "face": face_at(&holed(), [2.5, 0.0, 2.5])});
    let edge = json!({"body": 1, "edge": edge_at(&holed(), [2.5, 0.0, 5.0])});
    let board_edge = json!({"body": 1, "edge": edge_at(&holed(), [10.0, 0.0, 5.0])});
    for (command, params, gone) in [
        ("project", json!({"faces": [wall]}), None),
        ("project_sketch", json!({"items": [edge], "to": above}), None),
        // (Edges come first, whatever the order.)
        ("project_sketch", json!({"items": [wall, board_edge], "to": above}), Some(1)),
    ] {
        let mut s = holed();
        if command == "project" {
            run(&mut s, &("sketch", above.clone()));
        }
        run(&mut s, &(command, params));
        if command == "project" {
            run(&mut s, &("exit_sketching", json!({})));
        }
        let was = s.doc.sketches[0].entities.clone();
        assert!(!was.is_empty());
        run(&mut s, &out(1));
        assert_eq!((state(&s, 2), &s.doc.sketches[0].entities), (LINE_LOST, &was), "{command}");
        assert_eq!(lost(&s), (gone.unwrap_or(0)..was.len() as u32).collect::<Vec<_>>(), "{command}");
        run(&mut s, &back(1));
        assert_eq!((state(&s, 2), &s.doc.sketches[0].entities, lost(&s)), (FINE, &was, vec![]), "{command}");
    }
}

#[test]
fn a_projected_face_keeps_its_last_lines() {
    let mut s = built(&two_holes());
    run(&mut s, &("sketch", json!({"origin": [0, 0, 30], "normal": [0, 0, 1]})));
    let wall = face_at(&s, [95.0, 0.0, 10.0]);
    run(&mut s, &("project", json!({"faces": [{"body": 1, "face": wall}]})));
    run(&mut s, &("exit_sketching", json!({})));
    let first = s.doc.sketches[0].entities.clone();
    run(&mut s, &edit(2, json!({"width": 20})));
    let was = s.doc.sketches[0].entities.clone();
    assert_ne!(was, first, "it follows the hole");
    run(&mut s, &out(2));
    assert_eq!((state(&s, 3), &s.doc.sketches[0].entities), (LINE_LOST, &was));
}

#[test]
fn an_offset_of_body_edges() {
    let mut s = pocket_sketch(&PART_B);
    let rim = [[2.5, 0.0, 5.0], [7.5, 0.0, 5.0], [5.0, 2.5, 5.0], [5.0, -2.5, 5.0]];
    let edges: Vec<Value> = rim.iter().map(|at| json!({"body": 1, "edge": edge_at(&s, *at)})).collect();
    let first = s.doc.sketches[0].entities.len() as u32;
    run(&mut s, &("offset_edge", json!({"edges": edges, "distance": 1})));
    draw(&mut s, &[[-9.0, 7.0], [-6.0, 7.0]]);
    run(&mut s, &("exit_sketching", json!({})));
    let was = s.doc.sketches[0].entities.clone();
    let last = was.len() as u32 - 1;
    assert!(last - first >= 4);
    run(&mut s, &out(1));
    assert_eq!((state(&s, 2), &s.doc.sketches[0].entities), (LINE_LOST, &was));
    assert_eq!(lost(&s), [LINE].into_iter().chain(first..last).collect::<Vec<_>>());
    run(&mut s, &back(1));
    assert_eq!((state(&s, 2), &s.doc.sketches[0].entities, lost(&s)), (FINE, &was, vec![]));
}

#[test]
fn what_a_sketch_made_of_a_lost_area_stays() {
    let mut s = pocket_sketch(&PART_B);
    let id = s.doc.sketches[0].id;
    let region = area(&s, PART_A_SIZE);
    run(&mut s, &("offset_edge", json!({"sketch": id.0, "region": region, "distance": 0.5, "dimension": true})));
    s.selection = vec![Pick::Region { sketch: id, region: area(&s, PART_A_SIZE) }];
    run(&mut s, &("translate", json!({"by": [0, 9, 0], "copy": true})));
    run(&mut s, &("exit_sketching", json!({})));
    let was = s.doc.sketches[0].clone();
    assert!(was.entities.len() > LINE as usize + 8, "{}", was.entities.len());
    for (change, want) in [(out(1), LINE_LOST), (back(1), FINE)] {
        run(&mut s, &change);
        let now = &s.doc.sketches[0];
        assert_eq!((state(&s, 2), &now.entities, &now.constraints), (want, &was.entities, &was.constraints));
    }
}

#[test]
fn a_resized_hole_comes_back_with_its_new_line() {
    let mut s = pocket_sketch(&PART_B);
    run(&mut s, &("exit_sketching", json!({})));
    run(&mut s, &out(1));
    run(&mut s, &edit(1, json!({"width": 6})));
    assert_eq!(lost(&s), [LINE]);
    run(&mut s, &back(1));
    assert_eq!((state(&s, 2), lost(&s)), (FINE, vec![]));
    let shapecraft_doc::SketchEntity::Line { a, b } = s.doc.sketches[0].entities[LINE as usize] else { panic!("a line") };
    assert!((a.distance(b) - 6.0).abs() < 1e-9);
}

/// The board with the hole, a sketch above it and the hole's edge projected from the selection.
fn projected_from_the_selection() -> Session {
    let mut s = built(&two_holes());
    run(&mut s, &("sketch", json!({"origin": [0, 0, 30], "normal": [0, 0, 1]})));
    s.selection = vec![Pick::Edge { body: s.doc.bodies[0].id, edge: edge_at(&s, [95.0, 0.0, 20.0]) }];
    run(&mut s, &("project", json!({})));
    run(&mut s, &("exit_sketching", json!({})));
    s
}

#[test]
fn an_older_project_step_learns_its_lines() {
    let mut s = projected_from_the_selection();
    let was = s.doc.sketches[0].entities.clone();
    let mut s = reopened(&mut s, "older-project", |saved| {
        let params = &mut saved["history"][3]["entries"][1]["params"];
        assert_eq!(params["edges"][0]["made"].as_array().map(Vec::len), Some(1));
        *params = json!({});
    });
    run(&mut s, &edit(1, json!({"length": 50})));
    let edges = &s.doc.history[3].entries[1].params["edges"];
    assert_eq!(edges[0]["made"].as_array().map(Vec::len), Some(1), "{edges}");
    run(&mut s, &out(2));
    assert_eq!((state(&s, 3), &s.doc.sketches[0].entities, lost(&s)), (LINE_LOST, &was, vec![0]));
    run(&mut s, &back(2));
    assert_eq!((state(&s, 3), &s.doc.sketches[0].entities, lost(&s)), (FINE, &was, vec![]));
}

#[test]
fn damaged_lost_lines_do_no_harm() {
    let line = |x: Value| json!({"type": "line", "a": [x, 0], "b": [1, 0]});
    let saved = [
        (json!([line(json!(0))]), LINE_LOST, 1),
        (json!([line(json!(null))]), MARKED, 0),
        (json!([line(json!(1e300))]), MARKED, 0),
        (json!(vec![line(json!(0)); 100_001]), MARKED, 0),
        (json!("lines"), MARKED, 0),
    ];
    for (k, (made, want, lines)) in saved.into_iter().enumerate() {
        let mut s = projected_from_the_selection();
        run(&mut s, &out(2));
        let mut s = reopened(&mut s, &format!("damaged-{k}"), |saved| {
            saved["sketches"][0]["lost"] = json!([0, 4_294_967_295_u32]);
            saved["history"][3]["entries"][1]["params"]["edges"][0]["made"] = made;
        });
        assert_eq!(lost(&s), [0]);
        run(&mut s, &edit(1, json!({"length": 50})));
        assert_eq!((state(&s, 3), s.doc.sketches[0].entities.len()), (want, lines), "{k}");
        run(&mut s, &back(2));
        assert_eq!((state(&s, 3), s.doc.sketches[0].entities.len()), (FINE, 1), "{k}");
    }
}

#[test]
fn a_sketch_on_a_lost_face_stays_and_is_marked() {
    // Drawn on a boss's top, or moved there afterwards.
    for moved in [false, true] {
        let boss = json!({"kind": "box", "at": [-100, 0, 20], "length": 60, "width": 60, "height": 30, "result": "union"});
        let mut s = built(&[("primitive", board()), ("primitive", boss)]);
        let top = json!({"body": 1, "face": face_at(&s, [-100.0, 0.0, 50.0])});
        run(&mut s, &("sketch", if moved { json!({"plane": "xy"}) } else { top.clone() }));
        run(&mut s, &("circle", json!({"center": [0, 0], "radius": 5})));
        run(&mut s, &("exit_sketching", json!({})));
        let sketch = sketch_id(&s);
        if moved {
            run(&mut s, &("change_sketch_plane", json!({"sketch": sketch, "body": 1, "face": top["face"]})));
        }
        let placed = s.doc.history.len() - 1;
        run(&mut s, &("extrude", json!({"sketch": sketch, "region": 0, "distance": 10, "result": "new"})));
        let plane = s.doc.sketches[0].plane;
        assert!((plane.origin.z - 50.0).abs() < 1e-9);
        let volume = super::volume(&mut s);
        run(&mut s, &out(1));
        assert_eq!((state(&s, placed), state(&s, placed + 1)), (MARKED, FINE), "moved: {moved}");
        assert_eq!(s.doc.sketches[0].plane, plane, "moved: {moved}");
        assert_volume(&mut s, volume - 60.0 * 60.0 * 30.0);
        run(&mut s, &back(1));
        assert_eq!((state(&s, placed), state(&s, placed + 1)), (FINE, FINE), "moved: {moved}");
        assert_eq!(s.doc.sketches[0].plane, plane, "moved: {moved}");
        assert_volume(&mut s, volume);
    }
}

/// Where the picks of the step that rounds edges are, and whether it's marked.
fn rounds(s: &Session) -> (Vec<[f64; 3]>, (Option<&str>, Option<&str>)) {
    let step = s.doc.history.iter().position(|h| h.kind == "fillet").unwrap();
    (s.doc.history[step].entries[0].refs.iter().filter(|r| r.edge).map(|r| r.center).collect(), state(s, step))
}

fn near(a: &[[f64; 3]], b: &[[f64; 3]]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(a, b)| DVec3::from(*a).distance(DVec3::from(*b)) < 1e-6)
}

fn fillet_on(s: &mut Session, at: &[[f64; 3]], radius: f64) {
    let edges: Vec<u32> = at.iter().map(|at| edge_at(s, *at)).collect();
    let body = s.doc.bodies[0].id.0;
    run(s, &("fillet", json!({"body": body, "edges": edges, "radius": radius})));
}

/// A step of 60 x 20 and 30 x 40, 10 thick, whose corners at (60, 20) and (30, 40) look the same way, and a box (step 2,
/// suppressed) that cuts the first one away.
fn stepped() -> Session {
    let mut s = built(&[("sketch", json!({"plane": "xy"}))]);
    draw(&mut s, &[[0.0, 0.0], [60.0, 0.0], [60.0, 20.0], [30.0, 20.0], [30.0, 40.0], [0.0, 40.0], [0.0, 0.0]]);
    run(&mut s, &("exit_sketching", json!({})));
    let id = sketch_id(&s);
    run(&mut s, &("extrude", json!({"sketch": id, "distance": 10})));
    let notch = json!({"kind": "box", "at": [60, 20, -10], "length": 20, "width": 20, "height": 40, "result": "subtract"});
    run(&mut s, &("primitive", notch));
    run(&mut s, &out(2));
    s
}

#[test]
fn a_fillet_on_a_corner_cut_away_comes_back_to_it() {
    const CUT: [f64; 3] = [60.0, 20.0, 5.0];
    const OTHER: [f64; 3] = [30.0, 40.0, 5.0];
    let mut s = stepped();
    fillet_on(&mut s, &[CUT], 2.0);
    run(&mut s, &back(2));
    assert_eq!(rounds(&s).1, FAILED);
    run(&mut s, &out(2));
    assert!(near(&rounds(&s).0, &[CUT]) && rounds(&s).1 == FINE, "{:?}", rounds(&s));

    let mut s = stepped();
    fillet_on(&mut s, &[CUT, OTHER], 2.0);
    let whole = super::volume(&mut s);
    run(&mut s, &back(2));
    assert_eq!(rounds(&s).1, MARKED);
    run(&mut s, &out(2));
    assert!(near(&rounds(&s).0, &[CUT, OTHER]) && rounds(&s).1 == FINE, "{:?}", rounds(&s));
    assert!((super::volume(&mut s) - whole).abs() < 1e-6);
}

#[test]
fn a_pocket_s_fillet_goes_and_comes_back_with_it() {
    const A: [f64; 3] = [-2.0, 2.5, 4.0];
    const B: [f64; 3] = [-8.0, -3.5, 4.0];
    for (picks, gone) in [(vec![A], FAILED), (vec![B], FINE), (vec![A, B], MARKED), (vec![B, A], MARKED)] {
        let mut s = pocket_sketch(&PART_B);
        run(&mut s, &("exit_sketching", json!({})));
        let regions = [area(&s, PART_A_SIZE), area(&s, 7.5)];
        let sketch = sketch_id(&s);
        run(&mut s, &("extrude", json!({"sketch": sketch, "regions": regions, "distance": -2, "result": "subtract"})));
        fillet_on(&mut s, &picks, 0.5);
        let whole = super::volume(&mut s);
        for _ in 0..2 {
            run(&mut s, &out(1));
            // (The sketch's origin is the middle of the face, which moves when the hole goes.)
            let step = s.doc.history.iter().find(|h| h.kind == "fillet").unwrap();
            let used: Vec<_> = step.entries[0].refs.iter().map(|r| r.center).collect();
            assert_eq!(rounds(&s).1, gone, "{picks:?} without the hole: {used:?}");
            run(&mut s, &back(1));
            assert!(near(&rounds(&s).0, &picks) && rounds(&s).1 == FINE, "{picks:?}: {:?}", rounds(&s));
            assert!((super::volume(&mut s) - whole).abs() < 1e-6, "{picks:?}");
        }
    }
}

#[test]
fn a_fillet_stays_when_its_area_leaves_the_extrude_and_comes_back() {
    const FIRST: [f64; 3] = [30.0, 20.0, 5.0];
    const SECOND: [f64; 3] = [60.0, 50.0, 5.0];
    for (picks, gone) in [(vec![SECOND], FAILED), (vec![FIRST], FINE), (vec![FIRST, SECOND], MARKED), (vec![SECOND, FIRST], MARKED)] {
        let mut s = built(&[
            ("primitive", json!({"kind": "box", "at": [0, 0, 0], "length": 200, "width": 200, "height": 10})),
            ("sketch", json!({"plane": "xy"})),
        ]);
        for [x, y, u, v] in [[0.0, 0.0, 30.0, 20.0], [50.0, 40.0, 60.0, 50.0]] {
            draw(&mut s, &[[x, y], [u, y], [u, v], [x, v], [x, y]]);
        }
        run(&mut s, &("exit_sketching", json!({})));
        let id = sketch_id(&s);
        run(&mut s, &("extrude", json!({"sketch": id, "regions": [0, 1], "distance": 10, "result": "subtract"})));
        fillet_on(&mut s, &picks, 2.0);
        let whole = super::volume(&mut s);
        for _ in 0..2 {
            run(&mut s, &edit(2, json!({"regions": [0]})));
            assert_eq!(rounds(&s).1, gone, "{picks:?}: {:?}", rounds(&s));
            run(&mut s, &edit(2, json!({"regions": [0, 1]})));
            assert!(near(&rounds(&s).0, &picks) && rounds(&s).1 == FINE, "{picks:?}: {:?}", rounds(&s));
            assert!((super::volume(&mut s) - whole).abs() < 1e-6, "{picks:?}");
        }
    }
}

/// Both halves of an edge that a notch parted, picked for a fillet: without the notch they're one edge, and with it two again.
#[test]
fn halves_of_an_edge_find_their_own_half_again() {
    let notch = json!({"kind": "box", "at": [0, 100, 10], "length": 30, "width": 30, "height": 20, "result": "subtract"});
    let mut s = built(&[("primitive", board()), ("primitive", notch)]);
    let halves = [[-107.5, 100.0, 20.0], [107.5, 100.0, 20.0]];
    fillet_on(&mut s, &halves, 2.0);
    run(&mut s, &out(1));
    assert_eq!(rounds(&s).1.0, None);
    run(&mut s, &back(1));
    let mut now = rounds(&s).0;
    now.sort_by(|a, b| a[0].total_cmp(&b[0]));
    assert!(near(&now, &halves) && rounds(&s).1 == FINE, "{:?}", rounds(&s));
}

/// A closed 8 x 8 shape of one's own stays an area when what was projected into it goes; what's made on it then says so
/// when that is back.
#[test]
fn own_shapes_stay_areas_without_the_lost_lines() {
    let own =
        |s: &Session| s.doc.sketches[0].regions().iter().filter(|r| (r.area - 64.0).abs() < 1e-6).map(|r| r.index).collect::<Vec<_>>();
    // The hole's four edges in a square around it, or one of them where it parts the square in two.
    for divided in [false, true] {
        let mut s = built(&[
            ("primitive", json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 16, "height": 5})),
            ("primitive", cut([5.0, 0.0], 5.0, 5.0)),
        ]);
        let top = super::face_facing(&s, DVec3::Z);
        run(&mut s, &("sketch", json!({"body": 1, "face": top})));
        let mid = if divided { 2.5 } else { 5.0 };
        draw(&mut s, &[[mid - 4.0, -4.0], [mid + 4.0, -4.0], [mid + 4.0, 4.0], [mid - 4.0, 4.0], [mid - 4.0, -4.0]]);
        let sides: &[[f64; 3]] = &[[2.5, 0.0, 5.0], [7.5, 0.0, 5.0], [5.0, 2.5, 5.0], [5.0, -2.5, 5.0]];
        let edges: Vec<Value> =
            sides[..if divided { 1 } else { 4 }].iter().map(|at| json!({"body": 1, "edge": edge_at(&s, *at)})).collect();
        run(&mut s, &("project", json!({"edges": edges})));
        if divided {
            draw(&mut s, &[[2.5, 2.5], [2.5, 4.0]]);
            draw(&mut s, &[[2.5, -2.5], [2.5, -4.0]]);
        }
        run(&mut s, &("exit_sketching", json!({})));
        assert!(own(&s).is_empty());
        run(&mut s, &out(1));
        let [region] = own(&s)[..] else { panic!("divided {divided}: {:?}", own(&s)) };
        assert!(region as usize >= 1 << 31, "a number that no other area has once the lines are back");
        let sketch = sketch_id(&s);
        run(&mut s, &("extrude", json!({"sketch": sketch, "region": region, "distance": -2, "result": "subtract"})));
        assert_volume(&mut s, 20.0 * 16.0 * 5.0 - 128.0);
        run(&mut s, &back(1));
        assert!(state(&s, 3).0.is_some(), "divided {divided}: {:?}", state(&s, 3));
        run(&mut s, &out(1));
        assert_eq!(state(&s, 3), FINE);
        assert_volume(&mut s, 20.0 * 16.0 * 5.0 - 128.0);
    }
}

/// An own line drawn over the one projected later has the same ends: deleting it is no matter of the other one.
#[test]
fn deleting_an_own_line_like_the_lost_one_keeps_that_lost() {
    for first in [false, true] {
        let mut s = built(&[
            ("primitive", json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 16, "height": 5})),
            ("primitive", cut([5.0, 0.0], 5.0, 5.0)),
        ]);
        let top = super::face_facing(&s, DVec3::Z);
        run(&mut s, &("sketch", json!({"body": 1, "face": top})));
        let edge = edge_at(&s, [2.5, 0.0, 5.0]);
        run(&mut s, &("project", json!({"edges": [{"body": 1, "edge": edge}]})));
        let shapecraft_doc::SketchEntity::Line { a, b } = s.doc.sketches[0].entities[0] else { panic!("a line") };
        run(&mut s, &("undo", json!({})));
        run(&mut s, &("line", json!({"a": a.to_array(), "b": b.to_array()})));
        run(&mut s, &("project", json!({"edges": [{"body": 1, "edge": edge}]})));
        assert_eq!(s.doc.sketches[0].entities.len(), 2);
        let remove = |s: &mut Session| {
            s.selection = vec![Pick::SketchEntity { sketch: s.doc.sketches[0].id, entity: 0 }];
            run(s, &("delete", json!({})));
        };
        if first {
            remove(&mut s);
        }
        run(&mut s, &("exit_sketching", json!({})));
        run(&mut s, &out(1));
        if !first {
            assert_eq!((state(&s, 2), lost(&s)), (LINE_LOST, vec![1]));
            run(&mut s, &("edit_sketch_step", json!({"step": 2})));
            remove(&mut s);
            run(&mut s, &("exit_sketching", json!({})));
        }
        assert_eq!((state(&s, 2), lost(&s)), (LINE_LOST, vec![0]), "deleted first: {first}");
    }
}

/// Two squares, each parted by an edge projected from a hole of its own: the area of one isn't taken for that of the other.
#[test]
fn an_area_without_a_lost_line_isnt_taken_for_another_one() {
    let mut s = built(&[("primitive", board()), ("primitive", cut([-80.0, 0.0], 30.0, 30.0)), ("primitive", cut([80.0, 0.0], 30.0, 30.0))]);
    let top = super::face_facing(&s, DVec3::Z);
    run(&mut s, &("sketch", json!({"body": 1, "face": top})));
    let edges: Vec<Value> = [-65.0, 95.0].iter().map(|x| json!({"body": 1, "edge": edge_at(&s, [*x, 0.0, 20.0])})).collect();
    run(&mut s, &("project", json!({"edges": edges})));
    for x in [-65.0, 95.0] {
        draw(&mut s, &[[x - 20.0, -15.0], [x + 20.0, -15.0], [x + 20.0, 15.0], [x - 20.0, 15.0], [x - 20.0, -15.0]]);
    }
    run(&mut s, &("exit_sketching", json!({})));
    run(&mut s, &out(1));
    let [region] = s.doc.sketches[0].regions().iter().filter(|r| (r.area - 1200.0).abs() < 1e-6).map(|r| r.index).collect::<Vec<_>>()[..]
    else {
        panic!("one whole square")
    };
    let sketch = sketch_id(&s);
    run(&mut s, &("extrude", json!({"sketch": sketch, "region": region, "distance": -2, "result": "subtract"})));
    assert_eq!(state(&s, 4), FINE);
    let cut_at = |s: &Session| {
        let floor =
            |f: &u32| s.kernel.face_plane(&s.doc.bodies[0].shape, *f).ok().flatten().is_some_and(|p| (p.origin.z - 18.0).abs() < 1e-6);
        let n = s.kernel.face_count(&s.doc.bodies[0].shape).unwrap();
        let floors: Vec<f64> = (0..n)
            .filter(floor)
            .map(|f| s.kernel.measure(&s.doc.bodies[0].shape, shapecraft_kernel::SubShape::Face(f)).unwrap().1.x.round())
            .collect();
        floors
    };
    let own = cut_at(&s);
    assert_eq!(own.len(), 1);
    // (A hole in its floor moves the middle a little.)
    let near_own = |s: &Session| matches!(cut_at(s)[..], [x] if (x - own[0]).abs() < 5.0);
    // (With both squares whole they have other numbers, and it finds its own.)
    run(&mut s, &out(2));
    assert!(state(&s, 4) == FINE && near_own(&s), "both squares are whole");
    run(&mut s, &back(1));
    assert!(state(&s, 4).0.is_some(), "only the other square is whole");
    run(&mut s, &back(2));
    assert!(state(&s, 4).0.is_some(), "no square is whole");
    run(&mut s, &out(1));
    assert!(state(&s, 4) == FINE && near_own(&s));
}
