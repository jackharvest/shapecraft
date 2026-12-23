//! Which step made each face and edge of a body, traced through its history.

use glam::DVec3;
use serde_json::{Value, json};
use shapecraft_doc::Origin;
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
