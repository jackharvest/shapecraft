//! Ends drawn with "hold" on a body's edge link to it.

use glam::{DVec2, DVec3};
use serde_json::json;
use shapecraft_doc::constraints::{fully_defined, points, residuals};
use shapecraft_doc::{BodySpot, Constraint, EdgeShape, Element, ItemId, SketchEntity};

use super::{edges_where, session, top_face};
use crate::Session;

/// A 400 x 200 x 20 board around the world's middle (step 0), and a sketch open on its top.
fn board(s: &mut Session) -> ItemId {
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    sketch_on_top(s)
}

fn sketch_on_top(s: &mut Session) -> ItemId {
    let (body, top) = (s.doc.bodies[0].id, top_face(s));
    s.execute("sketch", &json!({"body": body.0, "face": top})).unwrap();
    s.active_sketch.unwrap()
}

/// World (x, y) on the sketch's plane, in the sketch.
fn uv(s: &Session, x: f64, y: f64) -> DVec2 {
    let pl = s.active_sketch().unwrap().plane;
    pl.to_local(DVec3::new(x, y, pl.origin.z))
}

fn draw(s: &mut Session, a: [f64; 2], b: [f64; 2]) {
    let (a, b) = (uv(s, a[0], a[1]), uv(s, b[0], b[1]));
    s.execute("line", &json!({"a": [a.x, a.y], "b": [b.x, b.y], "hold": true})).unwrap();
}

/// End `index` of line `k`, in the world.
fn end(s: &Session, k: usize, index: usize) -> DVec2 {
    let sk = s.active_sketch().unwrap();
    let w = sk.plane.to_world(points(&sk.entities[k])[index]);
    DVec2::new(w.x, w.y)
}

fn links(s: &Session) -> usize {
    s.active_sketch().unwrap().constraints.iter().filter(|c| c.on_body()).count()
}

/// The face of body `k` that looks up.
fn top_of(s: &mut Session, k: usize) -> u64 {
    let v = s.execute("inspect", &json!({})).unwrap().value;
    v["bodies"][k]["faces"].as_array().unwrap().iter().find(|f| f["normal"][2].as_f64().is_some_and(|z| z > 0.999)).unwrap()["face"]
        .as_u64()
        .unwrap()
}

#[test]
fn a_line_from_middle_to_corner_is_defined() {
    let mut s = session();
    let id = board(&mut s);
    draw(&mut s, [0.0, 100.0], [-200.0, -100.0]);
    let sk = s.doc.sketch(id).unwrap();
    assert_eq!(sk.constraints.len(), 2, "{:?}", sk.constraints);
    assert!(
        matches!(sk.constraints[0], Constraint::Midpoint { a: Element::Point { entity: 0, index: 0 }, b: Element::BodyEdge { .. } }),
        "{:?}",
        sk.constraints
    );
    assert!(
        matches!(sk.constraints[1], Constraint::Coincident { a: Element::Point { entity: 0, index: 1 }, b: Element::BodyCorner { .. } }),
        "{:?}",
        sk.constraints
    );
    assert_eq!(fully_defined(&sk.entities, &sk.constraints), [true]);
    s.execute("undo", &json!({})).unwrap();
    let sk = s.doc.sketch(id).unwrap();
    assert!(sk.entities.is_empty() && sk.constraints.is_empty(), "{:?} {:?}", sk.entities, sk.constraints);
}

#[test]
fn an_end_on_an_edge_slides_and_cannot_leave() {
    let mut s = session();
    let id = board(&mut s);
    draw(&mut s, [-200.0, 30.0], [-50.0, 10.0]);
    let sk = s.doc.sketch(id).unwrap();
    assert!(sk.constraints.iter().any(|c| matches!(c, Constraint::Coincident { b: Element::BodyEdge { .. }, .. })), "{:?}", sk.constraints);
    let (a, b) = (uv(&s, -185.0, 50.0), uv(&s, -35.0, 30.0));
    s.execute("set_entity", &json!({"sketch": id.0, "entity": 0, "value": {"type": "line", "a": [a.x, a.y], "b": [b.x, b.y]}})).unwrap();
    let e = end(&s, 0, 0);
    assert!((e.x + 200.0).abs() < 1e-5 && (e.y - 50.0).abs() < 1e-5, "{e:?}");
}

#[test]
fn an_end_on_a_rim_links_to_the_circle() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 40, "height": 10})).unwrap();
    let id = sketch_on_top(&mut s);
    draw(&mut s, [20.0, 0.0], [60.0, 0.0]);
    let sk = s.doc.sketch(id).unwrap();
    let Some(Constraint::Coincident { b: Element::BodyEdge { shape, .. }, .. }) = sk.constraints.iter().find(|c| c.on_body()) else {
        panic!("{:?}", sk.constraints);
    };
    assert!(matches!(shape, EdgeShape::Circle(_)), "{shape:?}");
    assert_eq!(fully_defined(&sk.entities, &sk.constraints), [false]);
}

#[test]
fn an_arcs_ends_link_too() {
    let mut s = session();
    board(&mut s);
    let (a, m, b) = (uv(&s, 0.0, 100.0), uv(&s, 60.0, 20.0), uv(&s, 200.0, 0.0));
    s.execute("arc", &json!({"a": [a.x, a.y], "mid": [m.x, m.y], "b": [b.x, b.y], "hold": true})).unwrap();
    let sk = s.active_sketch().unwrap();
    let mids = sk.constraints.iter().filter(|c| matches!(c, Constraint::Midpoint { b: Element::BodyEdge { .. }, .. })).count();
    assert_eq!(mids, 2, "{:?}", sk.constraints);
}

#[test]
fn nothing_links_without_hold() {
    let mut s = session();
    board(&mut s);
    let (a, b) = (uv(&s, -200.0, 30.0), uv(&s, -50.0, 10.0));
    s.execute("line", &json!({"a": [a.x, a.y], "b": [b.x, b.y]})).unwrap();
    assert_eq!(links(&s), 0);
}

#[test]
fn the_sketchs_own_curves_win() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 30.0], [-50.0, 10.0]);
    draw(&mut s, [-200.0, 30.0], [-50.0, 60.0]);
    assert_eq!(links(&s), 1);
    let sk = s.active_sketch().unwrap();
    assert!(!sk.constraints.iter().any(|c| c.on_body() && c.entities().contains(&1)), "{:?}", sk.constraints);
}

#[test]
fn a_corner_on_the_origin_links_to_the_body() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [200, 100, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    let (body, face) = (s.doc.bodies[0].id, super::face_facing(&s, DVec3::NEG_Z));
    s.execute("sketch", &json!({"body": body.0, "face": face})).unwrap();
    draw(&mut s, [0.0, 0.0], [50.0, 30.0]);
    let sk = s.active_sketch().unwrap();
    assert_eq!(links(&s), 1, "{:?}", sk.constraints);
    assert!(sk.constraints.iter().any(|c| matches!(c, Constraint::Coincident { b: Element::BodyCorner { .. }, .. })));
    assert!(!sk.constraints.iter().any(|c| matches!(c, Constraint::Coincident { b: Element::Origin { .. }, .. })), "{:?}", sk.constraints);
}

#[test]
fn the_sketchs_own_body_wins() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [250, 150, 0], "length": 100, "width": 100, "height": 20})).unwrap();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    assert_eq!(s.doc.bodies.len(), 2);
    let board = s.doc.bodies[1].id;
    let top = top_of(&mut s, 1);
    s.execute("sketch", &json!({"body": board.0, "face": top})).unwrap();
    draw(&mut s, [200.0, 100.0], [0.0, 30.0]);
    let sk = s.active_sketch().unwrap();
    let corners: Vec<ItemId> = sk
        .constraints
        .iter()
        .filter_map(|c| match c {
            Constraint::Coincident { b: Element::BodyCorner { body, .. }, .. } => Some(*body),
            _ => None,
        })
        .collect();
    assert_eq!(corners, [board], "{:?}", sk.constraints);
}

/// The sketch as a `.shapr` file holds it, without the History.
fn exported(s: &mut Session, name: &str) -> shapecraft_shapr::Sketch {
    let dir = std::env::temp_dir().join(format!("shapecraft-links-shapr-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.doc.history.clear();
    s.execute("export_shapr", &json!({"path": dir.join("a.shapr")})).unwrap();
    let mut read = shapecraft_shapr::Project::read(&shapecraft_shapr::ShaprFile::read(&dir.join("a.shapr")).unwrap()).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    read.sketches.remove(0)
}

#[test]
fn body_links_stay_out_of_shapr() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [0.0, 100.0], [-200.0, -100.0]);
    let c = uv(&s, -100.0, 40.0);
    s.execute("circle", &json!({"center": c.to_array(), "radius": 8})).unwrap();
    let left = top_left_edge(&s);
    side_distance(&mut s, center_of(1), left, 30.0).unwrap();
    draw(&mut s, [100.0, -60.0], [150.0, -40.0]);
    let front = front_edge(&s, 20.0);
    side_angle(&mut s, 2, front, 30.0).unwrap();
    assert_eq!(links(&s), 4);
    let read = exported(&mut s, "on");
    assert!(read.constraints.is_empty(), "{:?}", read.constraints);
}

/// A side off the plane goes out as the line it came in as, with an ordinary distance to it.
#[test]
fn a_linked_line_is_a_plain_line_in_shapr() {
    let mut s = session();
    circle_across(&mut s);
    let top = front_edge(&s, 20.0);
    side_distance(&mut s, center_of(0), top, 5.0).unwrap();
    assert_eq!((links(&s), linked(&s)), (1, vec![1]));
    let read = exported(&mut s, "off");
    assert_eq!(read.curves.len(), 2, "{:?}", read.curves);
    assert!(
        matches!(read.constraints[..], [shapecraft_shapr::SketchConstraint::PointLine { value, .. }] if (value - 5.0).abs() < 1e-9),
        "{:?}",
        read.constraints
    );
}

#[test]
fn an_angle_to_a_linked_line_is_a_plain_one_in_shapr() {
    let (mut s, edge) = line_and_side(true);
    side_angle(&mut s, 0, edge, 30.0).unwrap();
    let read = exported(&mut s, "angle");
    assert_eq!(read.curves.len(), 2, "{:?}", read.curves);
    assert!(
        matches!(read.constraints[..], [shapecraft_shapr::SketchConstraint::Angle { value, .. }] if (value - 30f64.to_radians()).abs() < 1e-9),
        "{:?}",
        read.constraints
    );
}

/// A line with "hold" from the world origin on the bottom face of a box at `at`.
fn from_origin_on_bottom(at: [f64; 3]) -> Session {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": at, "length": 400, "width": 200, "height": 20})).unwrap();
    let (body, face) = (s.doc.bodies[0].id, super::face_facing(&s, DVec3::NEG_Z));
    s.execute("sketch", &json!({"body": body.0, "face": face})).unwrap();
    draw(&mut s, [0.0, 0.0], [50.0, 30.0]);
    s
}

fn origin_holds(s: &Session) -> usize {
    let cs = &s.active_sketch().unwrap().constraints;
    cs.iter().filter(|c| matches!(c, Constraint::Coincident { b: Element::Origin { .. }, .. })).count()
}

#[test]
fn an_end_on_the_origin_along_an_edge_stays_on_the_origin() {
    let s = from_origin_on_bottom([50.0, 100.0, 0.0]);
    assert_eq!((origin_holds(&s), links(&s)), (1, 0), "{:?}", s.active_sketch().unwrap().constraints);
}

#[test]
fn an_end_on_the_origin_at_an_edges_middle_links_to_it() {
    let s = from_origin_on_bottom([0.0, 100.0, 0.0]);
    let cs = &s.active_sketch().unwrap().constraints;
    assert_eq!(origin_holds(&s), 0, "{cs:?}");
    assert!(matches!(cs[..], [Constraint::Midpoint { b: Element::BodyEdge { .. }, .. }]), "{cs:?}");
}

#[test]
fn ends_that_would_meet_at_a_corner_let_go() {
    let mut s = session();
    board(&mut s);
    let (a, b) = (uv(&s, -200.0, 100.0), uv(&s, -200.0005, 100.0004));
    s.execute("line", &json!({"a": [a.x, a.y], "b": [b.x, b.y], "hold": true})).unwrap();
    let sk = s.active_sketch().unwrap();
    assert_eq!(links(&s), 0, "{:?}", sk.constraints);
    assert_eq!(sk.entities[0], shapecraft_doc::SketchEntity::Line { a, b });
}

#[test]
fn an_arc_with_both_ends_at_a_corner_lets_go() {
    let mut s = session();
    board(&mut s);
    let (a, m, b) = (uv(&s, -200.0, 100.0), uv(&s, -150.0, 80.0), uv(&s, -200.0005, 100.0004));
    s.execute("arc", &json!({"a": [a.x, a.y], "mid": [m.x, m.y], "b": [b.x, b.y], "hold": true})).unwrap();
    let sk = s.active_sketch().unwrap();
    assert_eq!(links(&s), 0, "{:?}", sk.constraints);
    assert_eq!(sk.entities[0], shapecraft_doc::SketchEntity::Arc { a, mid: m, b });
}

/// No step of the History has an error.
fn no_errors(s: &Session) {
    for h in &s.doc.history {
        assert!(h.error.is_none(), "{}: {:?}", h.label, h.error);
    }
}

/// Opens the History's first sketch step again.
fn reopen(s: &mut Session) {
    let step = s.doc.history.iter().position(|h| h.kind == "sketch").unwrap();
    s.execute("edit_sketch_step", &json!({"step": step})).unwrap();
}

/// Leaves the sketch, changes the first step and opens the sketch again.
fn edit_first_step(s: &mut Session, params: serde_json::Value) {
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 0, "params": params})).unwrap();
    no_errors(s);
    reopen(s);
}

/// The board 500 long instead of 400.
fn grow(s: &mut Session) {
    edit_first_step(s, json!({"length": 500}));
}

/// End `index` of line `k` is at world (x, y).
fn assert_end(s: &Session, k: usize, index: usize, x: f64, y: f64) {
    let e = end(s, k, index);
    assert!(e.distance(DVec2::new(x, y)) < 1e-4, "line {k}, end {index}: {e:?}, not ({x}, {y})");
}

/// End `index` of line `k`, in the sketch.
fn end_uv(s: &Session, k: usize, index: usize) -> DVec2 {
    points(&s.active_sketch().unwrap().entities[k])[index]
}

#[test]
fn linked_ends_follow_a_longer_board() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 0.0], [-200.0, -100.0]);
    draw(&mut s, [-200.0, 30.0], [0.0, 100.0]);
    grow(&mut s);
    assert_end(&s, 0, 0, -250.0, 0.0);
    assert_end(&s, 0, 1, -250.0, -100.0);
    assert_end(&s, 1, 0, -250.0, 30.0);
    assert_end(&s, 1, 1, 0.0, 100.0);
    assert_eq!(links(&s), 4);
}

#[test]
fn linked_ends_go_with_a_moved_body() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1]})).unwrap();
    draw(&mut s, [-200.0, 0.0], [-200.0, -100.0]);
    draw(&mut s, [-200.0, 30.0], [0.0, 100.0]);
    assert_eq!(links(&s), 4);
    edit_first_step(&mut s, json!({"at": [30, 40, 0]}));
    assert_end(&s, 0, 0, -170.0, 40.0);
    assert_end(&s, 0, 1, -170.0, -60.0);
    assert_end(&s, 1, 0, -170.0, 70.0);
    assert_end(&s, 1, 1, 30.0, 140.0);
    assert_eq!(links(&s), 4);
}

#[test]
fn a_level_line_stays_level() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 0.0], [-50.0, 0.0]);
    grow(&mut s);
    let cs = &s.active_sketch().unwrap().constraints;
    assert!(cs.iter().any(|c| matches!(c, Constraint::Horizontal { .. })), "{cs:?}");
    assert_end(&s, 0, 0, -250.0, 0.0);
    let (a, b) = (end_uv(&s, 0, 0), end_uv(&s, 0, 1));
    assert!((a.y - b.y).abs() < 1e-6, "{a:?} {b:?}");
}

#[test]
fn a_chain_stays_closed() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 0.0], [-100.0, 0.0]);
    s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 100})).unwrap();
    draw(&mut s, [-100.0, 0.0], [-100.0, 60.0]);
    grow(&mut s);
    assert_end(&s, 0, 0, -250.0, 0.0);
    assert!((end(&s, 0, 0).distance(end(&s, 0, 1)) - 100.0).abs() < 1e-4);
    assert!(end(&s, 0, 1).distance(end(&s, 1, 0)) < 1e-6, "{:?} {:?}", end(&s, 0, 1), end(&s, 1, 0));
}

/// A sketch open on top of the board, whose step 1, what `change` does to it, is suppressed.
fn suppressed(change: impl Fn(&mut Session, ItemId)) -> Session {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    let body = s.doc.bodies[0].id;
    change(&mut s, body);
    assert_eq!((s.doc.history.len(), s.doc.bodies.len()), (2, 1));
    s.execute("suppress_step", &json!({"step": 1, "suppressed": true})).unwrap();
    sketch_on_top(&mut s);
    s
}

/// Leaves the sketch, brings step 1 back (`on`) or suppresses it, and opens the sketch again.
fn turn_step_1(s: &mut Session, on: bool) {
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("suppress_step", &json!({"step": 1, "suppressed": !on})).unwrap();
    no_errors(s);
    reopen(s);
}

/// The board's top right edge.
fn right_edge(s: &Session) -> Vec<u32> {
    let edge = edges_where(s, 0, |p| (p[0] - 200.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3);
    assert_eq!(edge.len(), 1);
    edge
}

fn round_right_edge(s: &mut Session, body: ItemId) {
    let edge = right_edge(s);
    s.execute("fillet", &json!({"body": body.0, "edges": edge, "radius": 5})).unwrap();
}

/// A line from a place on the board that the suppressed step 1 changes: bringing the step back lets the link go and
/// leaves the end at its place in the sketch, and suppressing it again brings the link back.
fn lets_go(change: impl Fn(&mut Session, ItemId), from: [f64; 2]) {
    let mut s = suppressed(change);
    draw(&mut s, from, [0.0, 20.0]);
    assert_eq!(links(&s), 1);
    let drawn = (end_uv(&s, 0, 0), end_uv(&s, 0, 1));
    let constraints = s.active_sketch().unwrap().constraints.clone();

    turn_step_1(&mut s, true);
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
    assert!(end_uv(&s, 0, 0).distance(drawn.0) < 1e-4, "{:?} {drawn:?}", end_uv(&s, 0, 0));
    assert!(end_uv(&s, 0, 1).distance(drawn.1) < 1e-4, "{:?} {drawn:?}", end_uv(&s, 0, 1));

    turn_step_1(&mut s, false);
    assert_eq!(s.active_sketch().unwrap().constraints, constraints);
    assert!(end_uv(&s, 0, 0).distance(drawn.0) < 1e-4, "{:?} {drawn:?}", end_uv(&s, 0, 0));
}

#[test]
fn a_filleted_edge_lets_go() {
    lets_go(round_right_edge, [200.0, 0.0]);
}

#[test]
fn a_rounded_corner_lets_go() {
    lets_go(
        |s, body| {
            let edge = edges_where(s, 0, |p| (p[0] - 200.0).abs() < 1e-3 && (p[1] - 100.0).abs() < 1e-3);
            assert_eq!(edge.len(), 1);
            s.execute("fillet", &json!({"body": body.0, "edges": edge, "radius": 5})).unwrap();
        },
        [200.0, 100.0],
    );
}

/// Cuts a 20 x 20 notch, from `z` up past the top, out of the middle of the board's right edge.
fn notch(s: &mut Session, z: f64) {
    let cut = json!({"kind": "box", "at": [200, 0, z], "length": 20, "width": 20, "height": 40, "result": "subtract"});
    s.execute("primitive", &cut).unwrap();
}

#[test]
fn an_edge_cut_in_two_lets_go() {
    lets_go(|s, _| notch(s, 10.0), [200.0, 0.0]);
}

/// Cut all the way through, the side is in two as well, and each half of the edge has a side of its own.
#[test]
fn an_edge_cut_in_two_with_its_side_lets_go() {
    lets_go(|s, _| notch(s, -10.0), [200.0, 0.0]);
}

#[test]
fn an_undone_and_redone_line_keeps_its_links() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 0.0], [-200.0, -100.0]);
    let was = s.active_sketch().unwrap().clone();
    assert_eq!(links(&s), 2);
    s.execute("undo", &json!({})).unwrap();
    assert!(s.active_sketch().unwrap().entities.is_empty());
    s.execute("redo", &json!({})).unwrap();
    let now = s.active_sketch().unwrap();
    assert_eq!((&now.entities, &now.constraints), (&was.entities, &was.constraints));
}

/// The project saved and opened again in a new session.
fn saved_and_loaded(s: &mut Session, name: &str) -> Session {
    let dir = std::env::temp_dir().join(format!("shapecraft-links-{name}-{}", std::process::id()));
    s.execute("save", &json!({"path": dir.to_string_lossy()})).unwrap();
    let doc = shapecraft_doc::project::load(&*super::kernel(), &dir).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    Session::with_document(super::kernel(), doc, None)
}

#[test]
fn saving_keeps_the_links() {
    let mut s = session();
    let id = board(&mut s);
    draw(&mut s, [-200.0, 0.0], [-200.0, -100.0]);
    s.execute("exit_sketching", &json!({})).unwrap();
    let mut loaded = saved_and_loaded(&mut s, "save");
    assert_eq!(loaded.doc.sketch(id).unwrap().constraints, s.doc.sketch(id).unwrap().constraints);
    reopen(&mut loaded);
    grow(&mut loaded);
    assert_end(&loaded, 0, 0, -250.0, 0.0);
    assert_end(&loaded, 0, 1, -250.0, -100.0);
    assert_eq!(links(&loaded), 2);
}

#[test]
fn a_reopened_project_still_links() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 0.0], [-200.0, -100.0]);
    s.execute("exit_sketching", &json!({})).unwrap();
    let mut s = saved_and_loaded(&mut s, "reopen");
    s.execute("primitive", &json!({"kind": "box", "at": [0, 400, 0], "length": 50, "width": 50, "height": 20})).unwrap();
    let second = s.doc.bodies[1].id;
    s.execute("translate", &json!({"items": [second.0], "by": [10, 0, 0]})).unwrap();
    reopen(&mut s);
    let before = links(&s);
    draw(&mut s, [200.0, 30.0], [0.0, 20.0]);
    assert_eq!(links(&s), before + 1, "{:?}", s.active_sketch().unwrap().constraints);
}

#[test]
fn a_reopened_sketch_links_only_to_unchanged_edges() {
    let mut s = session();
    let id = board(&mut s);
    draw(&mut s, [10.0, 10.0], [50.0, 30.0]);
    s.execute("exit_sketching", &json!({})).unwrap();
    let (body, right) = (s.doc.bodies[0].id, super::face_facing(&s, DVec3::X));
    s.execute("offset_face", &json!({"body": body.0, "faces": [right], "distance": 30})).unwrap();
    reopen(&mut s);
    assert!(s.editing_past());
    draw(&mut s, [230.0, 0.0], [0.0, 20.0]);
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
    draw(&mut s, [-200.0, 30.0], [0.0, 60.0]);
    assert_eq!(links(&s), 1, "{:?}", s.active_sketch().unwrap().constraints);
    s.execute("exit_sketching", &json!({})).unwrap();
    no_errors(&s);
    let sk = s.doc.sketch(id).unwrap();
    let at = |k: usize| sk.plane.to_world(points(&sk.entities[k])[0]);
    assert!((at(1).x - 230.0).abs() < 1e-4, "{:?}", at(1));
    assert!((at(2).x + 200.0).abs() < 1e-4, "{:?}", at(2));
    let linked: Vec<_> = sk.constraints.iter().filter(|c| c.on_body()).flat_map(|c| c.entities()).collect();
    assert_eq!(linked, [2], "{:?}", sk.constraints);
}

#[test]
fn a_pockets_own_rim_does_not_link() {
    let mut s = session();
    let id = board(&mut s);
    s.execute("rectangle", &json!({"center": [0, 0], "size": [40, 40]})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("extrude", &json!({"sketch": id.0, "region": 0, "distance": -5})).unwrap();
    let body = s.doc.bodies[0].id;
    let rim = |s: &Session, r: f32| {
        edges_where(s, 0, |p| {
            (p[2] - 20.0).abs() < 1e-3 && p[0].abs() < r + 1e-3 && p[1].abs() < r + 1e-3 && p[0].abs().max(p[1].abs()) > r - 1e-3
        })
    };
    let drawn = rim(&s, 20.0);
    assert_eq!(drawn.len(), 4);
    s.execute("chamfer", &json!({"body": body.0, "edges": drawn, "distance": 1})).unwrap();
    assert_eq!(rim(&s, 21.0).len(), 4);
    reopen(&mut s);
    draw(&mut s, [21.0, 0.0], [60.0, 30.0]);
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
}

#[test]
fn no_links_no_new_keys() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    let given = [json!({"a": [0, 0], "b": [10, 0], "hold": true}), json!({"a": [10, 0], "b": [10, 5], "hold": true})];
    for p in &given {
        s.execute("line", p).unwrap();
    }
    let entries = &s.doc.history.last().unwrap().entries;
    assert_eq!(entries.iter().filter(|e| e.command == "line").map(|e| &e.params).collect::<Vec<_>>(), given.iter().collect::<Vec<_>>());
    let json = serde_json::to_string(&s.doc.history).unwrap();
    assert!(!json.contains("sides") && !json.contains("refs"), "{json}");
}

/// The same edge picked when the line was drawn is matched loosely, to the one the fillet leaves; the link isn't.
#[test]
fn a_picked_edge_does_not_move_the_link() {
    let mut s = suppressed(round_right_edge);
    let (body, edge) = (s.doc.bodies[0].id, right_edge(&s)[0]);
    s.execute("select", &json!({"picks": [{"kind": "edge", "body": body.0, "edge": edge}]})).unwrap();
    draw(&mut s, [200.0, 0.0], [0.0, 20.0]);
    assert_eq!(links(&s), 1);
    assert_eq!(s.doc.history.last().unwrap().entries.last().unwrap().refs.len(), 2);
    turn_step_1(&mut s, true);
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
}

#[test]
fn one_end_lets_go_and_the_other_follows() {
    let mut s = suppressed(round_right_edge);
    draw(&mut s, [200.0, 0.0], [-200.0, 30.0]);
    assert_eq!(links(&s), 2);
    let was = end_uv(&s, 0, 0);
    turn_step_1(&mut s, true);
    grow(&mut s);
    assert_eq!(links(&s), 1, "{:?}", s.active_sketch().unwrap().constraints);
    assert!(end_uv(&s, 0, 0).distance(was) < 1e-4, "{:?} {was:?}", end_uv(&s, 0, 0));
    assert_end(&s, 0, 1, -250.0, 30.0);
    turn_step_1(&mut s, false);
    assert_eq!(links(&s), 2, "{:?}", s.active_sketch().unwrap().constraints);
    assert_end(&s, 0, 0, 250.0, 0.0);
    assert_end(&s, 0, 1, -250.0, 30.0);
}

/// An edge that can't be found keeps a number of its own when another link's edge now has the one it had.
#[test]
fn a_lost_edge_and_a_found_one_never_share_a_number() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 30.0], [0.0, 100.0]);
    let mut entry = s.doc.history.last().unwrap().entries.last().unwrap().clone();
    let (left, back) = (entry.refs[0].index, entry.refs[1].index);
    // As if the first edge had been number 77, and the second one, which isn't there any more, had the first's.
    entry.refs[0].index = 77;
    entry.refs[1].index = left;
    entry.refs[1].sides.as_mut().unwrap().shared = 5;
    let holds = entry.params["holds"].to_string();
    let (from, to) = (format!("\"edge\":{left},"), format!("\"edge\":{back},"));
    assert!(holds.contains(&from) && holds.contains(&to), "{holds}");
    let holds = holds.replace(&from, "\"edge\":77,").replace(&to, &from);
    entry.params["holds"] = serde_json::from_str(&holds).unwrap();
    let (lost, _) = crate::refs::remap(&s, &mut entry);
    let [(_, free)] = lost.iter().copied().collect::<Vec<_>>()[..] else { panic!("{lost:?}") };
    assert!(free != left && free > 1000, "{free}");
    assert_eq!((entry.refs[0].index, entry.refs[1].index), (left, free));
    let holds = entry.params["holds"].to_string();
    assert!(holds.contains(&from) && holds.contains(&format!("\"edge\":{free},")), "{holds}");
}

#[test]
fn an_edge_off_the_plane_lets_go() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1]})).unwrap();
    draw(&mut s, [-200.0, 30.0], [0.0, 60.0]);
    assert_eq!(links(&s), 1);
    edit_first_step(&mut s, json!({"height": 30, "length": 500}));
    assert_eq!(links(&s), 0);
    assert_end(&s, 0, 0, -200.0, 30.0);
    assert_end(&s, 0, 1, 0.0, 60.0);
}

#[test]
fn an_arc_keeps_its_bend() {
    let mut s = session();
    board(&mut s);
    let (a, m, b) = (uv(&s, 0.0, 100.0), uv(&s, 60.0, 20.0), uv(&s, 200.0, 0.0));
    s.execute("arc", &json!({"a": [a.x, a.y], "mid": [m.x, m.y], "b": [b.x, b.y], "hold": true})).unwrap();
    // How far the arc's middle point is along its chord and off it, as parts of the chord.
    let bend = |s: &Session| {
        let shapecraft_doc::SketchEntity::Arc { a, mid, b } = s.active_sketch().unwrap().entities[0] else { panic!() };
        DVec2::new((b - a).dot(mid - a), (b - a).perp_dot(mid - a)) / (b - a).length_squared()
    };
    let was = bend(&s);
    grow(&mut s);
    assert_end(&s, 0, 0, 0.0, 100.0);
    assert_end(&s, 0, 1, 250.0, 0.0);
    assert!(bend(&s).distance(was) < 1e-6, "{:?} {was:?}", bend(&s));
    assert_eq!(links(&s), 2);
}

/// In a sketch with links, what was drawn from the origin stays on it when the sketch's plane moves.
#[test]
fn an_end_on_the_origin_stays_there() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 0.0], [-200.0, -100.0]);
    draw(&mut s, [0.0, 0.0], [50.0, 30.0]);
    assert_eq!(origin_holds(&s), 1);
    edit_first_step(&mut s, json!({"at": [30, 40, 0]}));
    assert_end(&s, 1, 0, 0.0, 0.0);
    assert_end(&s, 1, 1, 80.0, 70.0);
    assert_eq!((origin_holds(&s), links(&s)), (1, 2));
}

#[test]
fn links_that_cannot_hold_together_let_go() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [300, 0, 0], "length": 100, "width": 100, "height": 20})).unwrap();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 100, "width": 100, "height": 20})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
    draw(&mut s, [50.0, 0.0], [250.0, 0.0]);
    assert_eq!(links(&s), 2);
    edit_first_step(&mut s, json!({"at": [300, 10, 0]}));
    let cs = &s.active_sketch().unwrap().constraints;
    assert!(matches!(cs[..], [Constraint::Horizontal { .. }]), "{cs:?}");
    assert_end(&s, 0, 0, 50.0, 0.0);
    assert_end(&s, 0, 1, 250.0, 0.0);
}

/// What a replay uses is ignored in a live call, and isn't kept from one.
#[test]
fn a_live_line_ignores_what_a_replay_uses() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 30.0], [0.0, 60.0]);
    let recorded = s.doc.history.last().unwrap().entries.last().unwrap().params.clone();
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("line", &recorded).unwrap();
    assert_eq!(links(&s), 0);
    let logged = &s.doc.history.last().unwrap().entries.last().unwrap().params;
    assert_eq!(logged, &json!({"a": recorded["a"], "b": recorded["b"], "hold": true}));
}

/// A curve that gets another number than it had can't use what was recorded: it's drawn where it was, without links.
#[test]
fn a_record_for_another_number_is_not_used() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 0.0], [-100.0, 0.0]);
    draw(&mut s, [-100.0, 0.0], [-100.0, 60.0]);
    s.execute("exit_sketching", &json!({})).unwrap();
    let mut extra = s.doc.history[1].entries[1].clone();
    (extra.params, extra.refs) = (json!({"a": [5, 5], "b": [9, 7]}), Vec::new());
    s.doc.history[1].entries.insert(1, extra);
    s.execute("edit_step", &json!({"step": 0, "params": {"length": 500}})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_eq!(links(&s), 0);
    assert_end(&s, 1, 0, -200.0, 0.0);
    assert_end(&s, 2, 0, -100.0, 0.0);
    assert_end(&s, 2, 1, -100.0, 60.0);
}

/// A box out of the way (step 0), a half disc 20 wide and 20 high (steps 1 and 2) whose move by 19 (step 3) is
/// suppressed, and a sketch at its top on a plane of its own with a line from the disc's corner at (10, 0).
fn from_half_disc() -> (Session, ItemId) {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 200, 0], "length": 50, "width": 50, "height": 5})).unwrap();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("line", &json!({"a": [-10, 0], "b": [10, 0]})).unwrap();
    s.execute("arc", &json!({"a": [10, 0], "mid": [0, 10], "b": [-10, 0]})).unwrap();
    let profile = s.active_sketch.unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("extrude", &json!({"sketch": profile.0, "region": 0, "distance": 20})).unwrap();
    let disc = s.doc.bodies[1].id;
    s.execute("translate", &json!({"items": [disc.0], "by": [19, 0, 0]})).unwrap();
    s.execute("suppress_step", &json!({"step": 3, "suppressed": true})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
    let id = s.active_sketch.unwrap();
    draw(&mut s, [10.0, 0.0], [40.0, 30.0]);
    let cs = &s.doc.sketch(id).unwrap().constraints;
    assert!(matches!(cs[..], [Constraint::Coincident { b: Element::BodyCorner { .. }, .. }]), "{cs:?}");
    s.execute("exit_sketching", &json!({})).unwrap();
    (s, id)
}

/// The line and the arc meet at both corners, so nothing tells which one the end was on once the disc has moved: its
/// other corner, now at (9, 0), is the nearer one.
#[test]
fn a_corner_that_could_be_either_lets_go() {
    let (mut s, id) = from_half_disc();
    s.execute("suppress_step", &json!({"step": 3, "suppressed": false})).unwrap();
    no_errors(&s);
    let sk = s.doc.sketch(id).unwrap();
    assert!(sk.constraints.is_empty(), "{:?} {:?}", sk.constraints, sk.entities);
    let at = points(&sk.entities[0]);
    assert!(at[0].distance(DVec2::new(10.0, 0.0)) < 1e-4 && at[1].distance(DVec2::new(40.0, 30.0)) < 1e-4, "{at:?}");
}

#[test]
fn a_corner_that_could_be_either_stays_linked_where_it_is() {
    let (mut s, id) = from_half_disc();
    s.execute("edit_step", &json!({"step": 0, "params": {"length": 60}})).unwrap();
    no_errors(&s);
    let sk = s.doc.sketch(id).unwrap();
    assert!(matches!(sk.constraints[..], [Constraint::Coincident { b: Element::BodyCorner { .. }, .. }]), "{:?}", sk.constraints);
    let at = points(&sk.entities[0]);
    assert!(at[0].distance(DVec2::new(10.0, 0.0)) < 1e-4 && at[1].distance(DVec2::new(40.0, 30.0)) < 1e-4, "{at:?}");
}

fn solid(s: &mut Session, params: serde_json::Value) -> ItemId {
    s.execute("primitive", &params).unwrap();
    s.doc.bodies.last().unwrap().id
}

/// The board, and through it a hole 10 wide at each of these places along its middle (a step each, from step 1).
fn holed_board(s: &mut Session, holes: &[f64]) -> ItemId {
    let board = solid(s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    for x in holes {
        solid(s, json!({"kind": "cylinder", "at": [x, 0, -5], "diameter": 10, "height": 40, "result": "subtract"}));
    }
    assert_eq!(s.doc.bodies.len(), 1);
    board
}

/// A line with one link, from `from` to `to`, in a sketch of its own on a fixed plane at z = 20 where (u, v) is world
/// (x, y); the sketch is left again.
fn line_on_plane(s: &mut Session, from: [f64; 2], to: [f64; 2]) -> ItemId {
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
    let id = s.active_sketch.unwrap();
    draw(s, from, to);
    assert_eq!(links(s), 1, "{:?}", s.active_sketch().unwrap().constraints);
    s.execute("exit_sketching", &json!({})).unwrap();
    id
}

/// No step fails, the line of `line_on_plane` has this many links and its ends are at `from` and `to`.
fn assert_line(s: &Session, id: ItemId, linked: usize, from: [f64; 2], to: [f64; 2]) {
    no_errors(s);
    let sk = s.doc.sketch(id).unwrap();
    let at = points(&sk.entities[0]);
    let near = |p: DVec2, q: [f64; 2]| p.distance(DVec2::from(q)) < 1e-4;
    assert!(near(at[0], from) && near(at[1], to), "{at:?}, not {from:?} {to:?}; {:?}", sk.constraints);
    assert_eq!(sk.constraints.iter().filter(|c| c.on_body()).count(), linked, "{:?}", sk.constraints);
}

/// With one corner of a half disc cut off, its two edges meet only at the other one.
#[test]
fn a_half_discs_cut_corner_lets_go() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("line", &json!({"a": [-10, 0], "b": [10, 0]})).unwrap();
    s.execute("arc", &json!({"a": [10, 0], "mid": [0, 10], "b": [-10, 0]})).unwrap();
    let profile = s.active_sketch.unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("extrude", &json!({"sketch": profile.0, "region": 0, "distance": 20})).unwrap();
    let disc = s.doc.bodies[0].id;
    let upright = edges_where(&s, 0, |p| (p[0] - 10.0).abs() < 1e-3 && p[1].abs() < 1e-3);
    assert_eq!(upright.len(), 1);
    s.execute("chamfer", &json!({"body": disc.0, "edges": upright, "distance": 2})).unwrap();
    s.execute("suppress_step", &json!({"step": 2, "suppressed": true})).unwrap();
    let id = line_on_plane(&mut s, [10.0, 0.0], [40.0, 30.0]);
    s.execute("suppress_step", &json!({"step": 2, "suppressed": false})).unwrap();
    assert_line(&s, id, 0, [10.0, 0.0], [40.0, 30.0]);
    // Another rebuild with the corner still cut off, so the record isn't from before the cut any more.
    s.execute("edit_step", &json!({"step": 2, "params": {"distance": 3}})).unwrap();
    assert_line(&s, id, 0, [10.0, 0.0], [40.0, 30.0]);
    s.execute("suppress_step", &json!({"step": 2, "suppressed": true})).unwrap();
    assert_line(&s, id, 1, [10.0, 0.0], [40.0, 30.0]);
}

#[test]
fn a_hole_in_a_row_that_spreads_lets_go() {
    let mut s = session();
    let board = holed_board(&mut s, &[]);
    let pin = solid(&mut s, json!({"kind": "cylinder", "at": [-100, 0, -5], "diameter": 10, "height": 40}));
    s.execute("pattern", &json!({"items": [pin.0], "direction": [1, 0, 0], "spacing": 40, "count": 3})).unwrap();
    let pins: Vec<u64> = s.doc.bodies.iter().map(|b| b.id.0).filter(|id| *id != board.0).collect();
    assert_eq!(pins.len(), 3);
    s.execute("subtract", &json!({"target": board.0, "tools": pins})).unwrap();
    let id = line_on_plane(&mut s, [-60.0, 5.0], [0.0, 60.0]);
    s.execute("edit_step", &json!({"step": 2, "params": {"spacing": 90}})).unwrap();
    assert_line(&s, id, 0, [-60.0, 5.0], [0.0, 60.0]);
}

#[test]
fn a_hole_moved_past_another_lets_go() {
    let mut s = session();
    holed_board(&mut s, &[-50.0, 50.0]);
    let id = line_on_plane(&mut s, [-50.0, 5.0], [0.0, 60.0]);
    s.execute("edit_step", &json!({"step": 1, "params": {"at": [100, 0, -5]}})).unwrap();
    assert_line(&s, id, 0, [-50.0, 5.0], [0.0, 60.0]);
}

#[test]
fn a_board_with_holes_takes_its_links_along() {
    let mut s = session();
    let board = holed_board(&mut s, &[-50.0, 50.0]);
    s.execute("translate", &json!({"items": [board.0], "by": [30, 40, 0]})).unwrap();
    s.execute("suppress_step", &json!({"step": 3, "suppressed": true})).unwrap();
    let id = line_on_plane(&mut s, [-50.0, 5.0], [0.0, 60.0]);
    s.execute("suppress_step", &json!({"step": 3, "suppressed": false})).unwrap();
    assert_line(&s, id, 1, [-20.0, 45.0], [0.0, 60.0]);
}

/// The groove's wall faces the way the linked side does and is about as big, but the side still ends the body.
#[test]
fn a_side_flush_with_the_bodys_box_keeps_its_link() {
    let mut s = session();
    holed_board(&mut s, &[]);
    solid(&mut s, json!({"kind": "box", "at": [100, 0, 2], "length": 10, "width": 300, "height": 40, "result": "subtract"}));
    let id = line_on_plane(&mut s, [-200.0, 30.0], [0.0, 60.0]);
    s.execute("edit_step", &json!({"step": 0, "params": {"length": 500}})).unwrap();
    assert_line(&s, id, 1, [-250.0, 30.0], [0.0, 60.0]);
}

/// The end could also slide along its edge, so the solver has more than one way to make the line upright again.
#[test]
fn an_upright_lines_linked_end_goes_all_the_way_with_the_body() {
    let mut s = session();
    holed_board(&mut s, &[]);
    let id = line_on_plane(&mut s, [50.0, 100.0], [50.0, 20.0]);
    assert!(s.doc.sketch(id).unwrap().constraints.iter().any(|c| matches!(c, Constraint::Vertical { .. })));
    s.execute("edit_step", &json!({"step": 0, "params": {"at": [30, 40, 0]}})).unwrap();
    assert_line(&s, id, 1, [80.0, 140.0], [80.0, 20.0]);
    let cs = &s.doc.sketch(id).unwrap().constraints;
    assert!(cs.len() == 2 && cs.iter().any(|c| matches!(c, Constraint::Vertical { .. })), "{cs:?}");
}

/// The middle and area of each face of the first body, by its number.
fn faces_by_number(s: &Session) -> Vec<(f64, DVec3)> {
    let shape = &s.doc.bodies[0].shape;
    let face = |f| s.kernel.measure(shape, shapecraft_kernel::SubShape::Face(f)).unwrap();
    (0..s.kernel.face_count(shape).unwrap()).map(face).collect()
}

/// What tells a turned body from one that was resized: the kernel keeps the numbers of its faces.
#[test]
fn a_turned_body_keeps_its_face_numbers() {
    for angle in [30.0f64, 90.0, 180.0] {
        let mut s = session();
        let board = holed_board(&mut s, &[-50.0, 70.0]);
        let was = faces_by_number(&s);
        s.execute("rotate", &json!({"items": [board.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": angle})).unwrap();
        let now = faces_by_number(&s);
        let turn = glam::DQuat::from_rotation_z(angle.to_radians());
        assert_eq!(was.len(), now.len());
        for (i, (was, now)) in was.iter().zip(&now).enumerate() {
            assert!((was.0 - now.0).abs() < 1e-6 && (turn * was.1).distance(now.1) < 1e-6, "{angle}, face {i}: {was:?} {now:?}");
        }
    }
}

/// A line from the board's left edge, at (-200, 30), and the board then turned about z through `origin`.
fn turned(angle: f64, origin: [f64; 3]) -> (Session, ItemId) {
    let mut s = session();
    let board = holed_board(&mut s, &[]);
    s.execute("rotate", &json!({"items": [board.0], "origin": origin, "axis": [0, 0, 1], "angle": angle})).unwrap();
    s.execute("suppress_step", &json!({"step": 1, "suppressed": true})).unwrap();
    let id = line_on_plane(&mut s, [-200.0, 30.0], [0.0, 60.0]);
    s.execute("suppress_step", &json!({"step": 1, "suppressed": false})).unwrap();
    (s, id)
}

#[test]
fn a_turned_body_lets_go() {
    for (angle, origin) in [(90.0, [0.0, 0.0, 0.0]), (-90.0, [0.0, 0.0, 0.0]), (90.0, [50.0, 0.0, 0.0]), (180.0, [50.0, 0.0, 0.0])] {
        let (s, id) = turned(angle, origin);
        assert_line(&s, id, 0, [-200.0, 30.0], [0.0, 60.0]);
    }
}

/// Turned half way about its middle, the board has an edge in the same place again: the end stays on it.
#[test]
fn a_body_turned_half_way_about_its_middle_moves_nothing() {
    let (s, id) = turned(180.0, [0.0, 0.0, 0.0]);
    assert_line(&s, id, 1, [-200.0, 30.0], [0.0, 60.0]);
}

#[test]
fn a_board_resized_to_lie_the_other_way_keeps_its_link() {
    let mut s = session();
    holed_board(&mut s, &[]);
    let id = line_on_plane(&mut s, [-200.0, 30.0], [0.0, 60.0]);
    s.execute("edit_step", &json!({"step": 0, "params": {"length": 200, "width": 400}})).unwrap();
    assert_line(&s, id, 1, [-100.0, 30.0], [0.0, 60.0]);
}

/// A plate with holes of one size, turned about z through `about` after a line was drawn from one hole's rim: another
/// hole is now where that one was in the plate's box.
fn a_turned_plates_hole_lets_go(size: [f64; 2], holes: &[[f64; 2]], (angle, about): (f64, [f64; 3]), from: [f64; 2]) {
    let mut s = session();
    let plate = solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": size[0], "width": size[1], "height": 20}));
    for [x, y] in holes {
        solid(&mut s, json!({"kind": "cylinder", "at": [x, y, -5], "diameter": 10, "height": 40, "result": "subtract"}));
    }
    s.execute("rotate", &json!({"items": [plate.0], "origin": about, "axis": [0, 0, 1], "angle": angle})).unwrap();
    let turn = holes.len() + 1;
    s.execute("suppress_step", &json!({"step": turn, "suppressed": true})).unwrap();
    let id = line_on_plane(&mut s, from, [0.0, 60.0]);
    let constraints = s.doc.sketch(id).unwrap().constraints.clone();
    s.execute("suppress_step", &json!({"step": turn, "suppressed": false})).unwrap();
    assert_line(&s, id, 0, from, [0.0, 60.0]);
    s.execute("suppress_step", &json!({"step": turn, "suppressed": true})).unwrap();
    assert_line(&s, id, 1, from, [0.0, 60.0]);
    assert_eq!(s.doc.sketch(id).unwrap().constraints, constraints);
}

#[test]
fn a_hole_of_a_board_turned_half_way_lets_go() {
    let holes = [[-50.0, 0.0], [50.0, 0.0]];
    a_turned_plates_hole_lets_go([400.0, 200.0], &holes, (180.0, [50.0, 0.0, 0.0]), [-50.0, 5.0]);
}

#[test]
fn a_hole_of_a_board_turned_about_a_point_beside_it_lets_go() {
    let holes = [[-50.0, 0.0], [50.0, 0.0]];
    a_turned_plates_hole_lets_go([400.0, 200.0], &holes, (180.0, [0.0, 150.0, 0.0]), [-50.0, 5.0]);
}

#[test]
fn a_hole_of_a_square_plate_turned_a_quarter_lets_go() {
    let holes = [[-50.0, -50.0], [50.0, -50.0], [50.0, 50.0], [-50.0, 50.0]];
    a_turned_plates_hole_lets_go([200.0, 200.0], &holes, (90.0, [100.0, 100.0, 0.0]), [-50.0, -45.0]);
}

/// Line `k` of the open sketch with its end `index` at world (x, y), for `set_entity`.
fn line_with_end(s: &Session, k: usize, index: usize, [x, y]: [f64; 2]) -> serde_json::Value {
    let mut ends = [end_uv(s, k, 0), end_uv(s, k, 1)];
    ends[index] = uv(s, x, y);
    let [a, b] = ends;
    json!({"type": "line", "a": [a.x, a.y], "b": [b.x, b.y]})
}

/// Drags end `index` of line `k` to world `to`.
fn drag(s: &mut Session, k: usize, index: usize, to: [f64; 2]) {
    let (id, value) = (s.active_sketch.unwrap(), line_with_end(s, k, index, to));
    s.execute("set_entity", &json!({"sketch": id.0, "entity": k, "value": value})).unwrap();
}

/// [`drag`], and the end is dropped there with "hold".
fn drop_end(s: &mut Session, k: usize, index: usize, to: [f64; 2]) {
    let (id, value) = (s.active_sketch.unwrap(), line_with_end(s, k, index, to));
    s.execute("set_entity", &json!({"sketch": id.0, "entity": k, "value": value, "hold": [k, index]})).unwrap();
}

/// The links of end `index` of line `k`.
fn links_of(s: &Session, k: u32, index: u32) -> Vec<Constraint> {
    let held = Element::Point { entity: k, index };
    let cs = &s.active_sketch().unwrap().constraints;
    cs.iter().filter(|c| c.on_body() && c.elements()[0] == held).cloned().collect()
}

/// The params of the last command in the History.
fn last_logged(s: &Session) -> serde_json::Value {
    s.doc.history.last().unwrap().entries.last().unwrap().params.clone()
}

#[test]
fn a_recorded_drag_keeps_linked_ends() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 0.0], [-50.0, 10.0]);
    drag(&mut s, 0, 1, [-60.0, 40.0]);
    grow(&mut s);
    assert_end(&s, 0, 0, -250.0, 0.0);
    assert_end(&s, 0, 1, -60.0, 40.0);
    assert_eq!(links_of(&s, 0, 0).len(), 1);
}

#[test]
fn a_drag_of_the_next_line_keeps_the_chain() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 0.0], [-100.0, 0.0]);
    s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 100})).unwrap();
    draw(&mut s, [-100.0, 0.0], [-100.0, 60.0]);
    drag(&mut s, 1, 1, [-100.0, 90.0]);
    grow(&mut s);
    assert_end(&s, 0, 0, -250.0, 0.0);
    assert!((end(&s, 0, 0).distance(end(&s, 0, 1)) - 100.0).abs() < 1e-4);
    assert!(end(&s, 0, 1).distance(end(&s, 1, 0)) < 1e-6, "{:?} {:?}", end(&s, 0, 1), end(&s, 1, 0));
}

#[test]
fn a_dropped_end_links_once() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-100.0, 20.0], [0.0, 60.0]);
    assert_eq!(links(&s), 0);
    let on_edge = |s: &Session| {
        let cs = &s.active_sketch().unwrap().constraints;
        assert!(matches!(cs[..], [Constraint::Coincident { b: Element::BodyEdge { .. }, .. }]), "{cs:?}");
    };
    drop_end(&mut s, 0, 0, [-200.0, 40.0]);
    on_edge(&s);
    assert_end(&s, 0, 0, -200.0, 40.0);
    drop_end(&mut s, 0, 0, [-200.0, 100.0]);
    on_edge(&s);
    assert_end(&s, 0, 0, -200.0, 100.0);
    s.execute("undo", &json!({})).unwrap();
    on_edge(&s);
    assert_end(&s, 0, 0, -200.0, 40.0);
    s.execute("undo", &json!({})).unwrap();
    assert_eq!(links(&s), 0);
    assert_end(&s, 0, 0, -100.0, 20.0);
}

#[test]
fn a_dropped_end_goes_with_the_body() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1]})).unwrap();
    draw(&mut s, [-100.0, 20.0], [0.0, 60.0]);
    drop_end(&mut s, 0, 0, [-200.0, 40.0]);
    edit_first_step(&mut s, json!({"at": [30, 40, 0]}));
    assert_end(&s, 0, 0, -170.0, 80.0);
    assert_end(&s, 0, 1, 0.0, 60.0);
    assert_eq!(links(&s), 1);
}

#[test]
fn a_typed_length_wins() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 0.0], [200.0, 0.0]);
    s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 400})).unwrap();
    draw(&mut s, [-200.0, 30.0], [0.0, 100.0]);
    assert_eq!(links(&s), 4);
    grow(&mut s);
    assert!((end(&s, 0, 0).distance(end(&s, 0, 1)) - 400.0).abs() < 1e-4);
    assert_eq!((links_of(&s, 0, 0).len(), links_of(&s, 0, 1).len()), (0, 0));
    assert_eq!((links_of(&s, 1, 0).len(), links_of(&s, 1, 1).len()), (1, 1));
    assert_end(&s, 1, 0, -250.0, 30.0);
    assert_end(&s, 1, 1, 0.0, 100.0);
}

#[test]
fn a_typed_length_is_refused_while_the_edges_stay() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 0.0], [200.0, 0.0]);
    let was = (s.active_sketch().unwrap().clone(), s.doc.history.clone());
    let err = s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 300})).unwrap_err().to_string();
    assert!(err.contains("conflicts with the sketch's other constraints"), "{err}");
    assert_eq!((s.active_sketch().unwrap(), &s.doc.history), (&was.0, &was.1));
}

/// Deletes the constraint of the open sketch that `f` picks.
fn delete(s: &mut Session, f: impl Fn(&Constraint) -> bool) {
    let index = s.active_sketch().unwrap().constraints.iter().position(f).unwrap();
    s.execute("delete_constraint", &json!({"index": index})).unwrap();
}

/// How many `Horizontal` constraints line `k` has.
fn level(s: &Session, k: u32) -> usize {
    let side = Element::Segment { entity: k, index: 0 };
    s.active_sketch().unwrap().constraints.iter().filter(|c| matches!(c, Constraint::Horizontal { a } if *a == side)).count()
}

fn is_level(k: u32) -> impl Fn(&Constraint) -> bool {
    move |c| matches!(c, Constraint::Horizontal { a } if a.entity() == k)
}

#[test]
fn deleting_a_constraint_survives_a_lost_link() {
    let mut s = suppressed(round_right_edge);
    draw(&mut s, [200.0, 0.0], [100.0, 0.0]);
    draw(&mut s, [-50.0, -40.0], [50.0, -40.0]);
    assert_eq!((links(&s), level(&s, 0), level(&s, 1)), (1, 1, 1));
    delete(&mut s, is_level(1));
    assert_eq!((links(&s), level(&s, 0), level(&s, 1)), (1, 1, 0));
    turn_step_1(&mut s, true);
    assert_eq!((links(&s), level(&s, 0), level(&s, 1)), (0, 1, 0), "{:?}", s.active_sketch().unwrap().constraints);
    turn_step_1(&mut s, false);
    assert_eq!((links(&s), level(&s, 0), level(&s, 1)), (1, 1, 0), "{:?}", s.active_sketch().unwrap().constraints);
}

/// The other way round: the link is gone when the constraint is deleted, and comes back.
#[test]
fn deleting_a_constraint_survives_a_link_that_returns() {
    let mut s = suppressed(round_right_edge);
    draw(&mut s, [200.0, 0.0], [100.0, 0.0]);
    draw(&mut s, [-50.0, -40.0], [50.0, -40.0]);
    turn_step_1(&mut s, true);
    assert_eq!(links(&s), 0);
    delete(&mut s, is_level(1));
    turn_step_1(&mut s, false);
    assert_eq!((links(&s), level(&s, 0), level(&s, 1)), (1, 1, 0), "{:?}", s.active_sketch().unwrap().constraints);
}

#[test]
fn deleting_a_link_replays() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 30.0], [-50.0, 10.0]);
    delete(&mut s, |c| c.on_body());
    grow(&mut s);
    assert_eq!(links(&s), 0);
}

#[test]
fn a_sketch_that_fails_without_links_still_fails() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 0.0], [-50.0, 10.0]);
    s.execute("exit_sketching", &json!({})).unwrap();
    let was = (s.doc.sketches.clone(), s.doc.history.clone());
    let err = s.execute("edit_step", &json!({"step": 1, "params": {"body": null, "face": null, "at": null}})).unwrap_err().to_string();
    assert!(err.contains("give a plane, a face or an origin and normal"), "{err}");
    assert_eq!((&s.doc.sketches, &s.doc.history), (&was.0, &was.1));
}

/// Freeing one curve isn't enough: on either side another one holds the same joint on the board.
#[test]
fn a_size_that_no_single_curve_allows_takes_all_links() {
    let mut s = session();
    board(&mut s);
    for x in [-200.0, 200.0] {
        draw(&mut s, [x, 100.0], [x, 30.0]);
        draw(&mut s, [x, 30.0], [x, -100.0]);
    }
    let joint = |entity| json!({"kind": "point", "entity": entity, "index": 1});
    s.execute("constrain", &json!({"kind": "point_distance", "elements": [joint(0), joint(2)], "value": 400})).unwrap();
    let (drawn, held) = (s.active_sketch().unwrap().entities.clone(), links(&s));
    assert_eq!(held, 6);
    grow(&mut s);
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
    assert!((end(&s, 0, 1).distance(end(&s, 2, 1)) - 400.0).abs() < 1e-4);
    for (now, was) in s.active_sketch().unwrap().entities.iter().zip(&drawn) {
        assert!(points(now).iter().zip(points(was)).all(|(p, q)| p.distance(q) < 1e-4), "{now:?} {was:?}");
    }
    // Links are only off for that one step and rebuild.
    edit_first_step(&mut s, json!({"length": 400}));
    assert_eq!(links(&s), held);
}

/// What History ▸ Related to Selection replays on the side lets go as a rebuild does.
#[test]
fn the_steps_bodies_are_found_when_links_let_go() {
    let mut s = session();
    let id = board(&mut s);
    draw(&mut s, [-200.0, 0.0], [200.0, 0.0]);
    s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 400})).unwrap();
    grow(&mut s);
    s.execute("exit_sketching", &json!({})).unwrap();
    s.replayed = Default::default();
    let body = s.doc.bodies[0].id;
    assert_eq!(s.step_touches(), Some(vec![vec![body], vec![]]));
    assert_eq!(s.related_steps(&[body], &[id]), Some(vec![true, true]));
}

/// The end is held somewhere else, so it goes back there, as it does without "hold".
#[test]
fn an_end_held_elsewhere_does_not_link() {
    let mut s = session();
    let id = board(&mut s);
    draw(&mut s, [-100.0, 20.0], [0.0, 60.0]);
    let p = uv(&s, -100.0, 20.0);
    let held = Constraint::Coincident { a: Element::Point { entity: 0, index: 0 }, b: Element::origin_at(p).unwrap() };
    s.doc.sketch_mut(id).unwrap().constraints.push(held.clone());
    drop_end(&mut s, 0, 0, [-200.0, 40.0]);
    assert_eq!(s.active_sketch().unwrap().constraints, [held]);
    assert_end(&s, 0, 0, -100.0, 20.0);
}

/// Line 0 is locked, and line 1, from its end at `from`, is as long as it: 100.
fn as_long_as_a_locked_line(s: &mut Session, from: [f64; 2]) {
    board(s);
    draw(s, [from[0], from[1] - 100.0], from);
    s.execute("constrain", &json!({"kind": "lock", "entities": [0]})).unwrap();
    draw(s, from, [from[0] + 60.0, from[1] + 80.0]);
    s.execute("constrain", &json!({"kind": "equal", "entities": [0, 1]})).unwrap();
    assert_eq!(links(s), 0);
}

#[test]
fn an_end_that_cannot_reach_the_edge_is_dropped_without_a_link() {
    let mut s = session();
    as_long_as_a_locked_line(&mut s, [-50.0, 10.0]);
    drop_end(&mut s, 1, 1, [-200.0, 20.0]);
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
    assert_end(&s, 1, 0, -50.0, 10.0);
    assert!((end(&s, 1, 0).distance(end(&s, 1, 1)) - 100.0).abs() < 1e-4);
}

#[test]
fn a_dropped_end_that_cannot_reach_its_edge_any_more_lets_go() {
    let mut s = session();
    as_long_as_a_locked_line(&mut s, [-120.0, 10.0]);
    drop_end(&mut s, 1, 1, [-200.0, 70.0]);
    assert_eq!(links(&s), 1, "{:?}", s.active_sketch().unwrap().constraints);
    grow(&mut s);
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
    assert_end(&s, 1, 1, -200.0, 70.0);
    edit_first_step(&mut s, json!({"length": 420}));
    assert_eq!(links(&s), 1, "{:?}", s.active_sketch().unwrap().constraints);
    assert!((end(&s, 1, 1).x + 210.0).abs() < 1e-4 && (end(&s, 1, 0).distance(end(&s, 1, 1)) - 100.0).abs() < 1e-4);
}

/// Two lines that meet are dropped on the edge together: one link, and both ends exactly on it.
#[test]
fn a_dropped_joint_links_as_one() {
    let mut s = session();
    let id = board(&mut s);
    draw(&mut s, [0.0, 60.0], [-100.0, 20.0]);
    draw(&mut s, [-100.0, 20.0], [0.0, -60.0]);
    let to = [-200.0004, 40.0];
    let values = json!([[0, line_with_end(&s, 0, 1, to)], [1, line_with_end(&s, 1, 0, to)]]);
    s.execute("set_entity", &json!({"sketch": id.0, "entities": values, "hold": [1, 0]})).unwrap();
    assert_eq!((links(&s), links_of(&s, 1, 0).len()), (1, 1));
    let exact = |s: &Session, x: f64| {
        assert!((end(s, 0, 1).x - x).abs() < 1e-6 && end(s, 0, 1).distance(end(s, 1, 0)) < 1e-6, "{:?} {:?}", end(s, 0, 1), end(s, 1, 0));
    };
    exact(&s, -200.0);
    grow(&mut s);
    exact(&s, -250.0);
    assert_end(&s, 1, 0, -250.0, 40.0);
    assert_end(&s, 0, 0, 0.0, 60.0);
    assert_end(&s, 1, 1, 0.0, -60.0);
    assert_eq!(links(&s), 1);
}

#[test]
fn an_end_dropped_on_a_curve_does_not_link() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 30.0], [-50.0, 10.0]);
    draw(&mut s, [-100.0, 50.0], [0.0, 60.0]);
    drop_end(&mut s, 1, 0, [-200.0, 30.0]);
    assert_eq!((links(&s), links_of(&s, 0, 0).len()), (1, 1));
}

/// Dropped at the corner it's already held on, or near it, the end doesn't get a second link.
#[test]
fn an_end_on_a_corner_dropped_there_again_keeps_one_link() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 100.0], [0.0, 60.0]);
    drop_end(&mut s, 0, 0, [-199.0, 100.0]);
    assert_eq!(links(&s), 1, "{:?}", s.active_sketch().unwrap().constraints);
    assert_end(&s, 0, 0, -200.0, 100.0);
}

/// A sketch on the bottom of a box at `at`, with a line whose end is dropped on the world origin.
fn dropped_on_origin(at: [f64; 3], held: bool) -> Session {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": at, "length": 400, "width": 200, "height": 20})).unwrap();
    let (body, face) = (s.doc.bodies[0].id, super::face_facing(&s, DVec3::NEG_Z));
    s.execute("sketch", &json!({"body": body.0, "face": face})).unwrap();
    let (from, b) = (uv(&s, 0.0, if held { 0.0 } else { 20.0 }), uv(&s, 50.0, 30.0));
    s.execute("line", &json!({"a": [from.x, from.y], "b": [b.x, b.y]})).unwrap();
    assert_eq!((origin_holds(&s), links(&s)), (usize::from(held), 0));
    drop_end(&mut s, 0, 0, [0.0, 0.0]);
    s
}

#[test]
fn an_end_dropped_on_the_origin_links_to_key_points_only() {
    for held in [false, true] {
        let along = dropped_on_origin([50.0, 100.0, 0.0], held);
        assert_eq!((origin_holds(&along), links(&along)), (usize::from(held), 0));
        for at in [[0.0, 100.0, 0.0], [200.0, 100.0, 0.0]] {
            let key_point = dropped_on_origin(at, held);
            assert_eq!((origin_holds(&key_point), links(&key_point)), (0, 1), "{at:?}");
        }
    }
}

/// A linked arc whose other end is dragged keeps the bend it was given then.
#[test]
fn a_recorded_drag_of_an_arc_keeps_its_bend() {
    let mut s = session();
    let id = board(&mut s);
    let (a, m, b) = (uv(&s, -200.0, 0.0), uv(&s, -100.0, 60.0), uv(&s, 0.0, 10.0));
    s.execute("arc", &json!({"a": [a.x, a.y], "mid": [m.x, m.y], "b": [b.x, b.y], "hold": true})).unwrap();
    let to = uv(&s, 20.0, 30.0);
    let value = json!({"type": "arc", "a": [a.x, a.y], "mid": [m.x, m.y], "b": [to.x, to.y]});
    s.execute("set_entity", &json!({"sketch": id.0, "entity": 0, "value": value})).unwrap();
    let bend = |s: &Session| {
        let shapecraft_doc::SketchEntity::Arc { a, mid, b } = s.active_sketch().unwrap().entities[0] else { panic!() };
        DVec2::new((b - a).dot(mid - a), (b - a).perp_dot(mid - a)) / (b - a).length_squared()
    };
    let was = bend(&s);
    grow(&mut s);
    assert_end(&s, 0, 0, -250.0, 0.0);
    assert_end(&s, 0, 1, 20.0, 30.0);
    assert!(bend(&s).distance(was) < 1e-6, "{:?} {was:?}", bend(&s));
}

/// Dragging a line with a typed length gives it a new one, and an earlier step doesn't change that one.
#[test]
fn a_recorded_drag_keeps_the_size_it_gave() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 30.0], [-100.0, 30.0]);
    s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 100})).unwrap();
    delete(&mut s, is_level(0));
    drag(&mut s, 0, 1, [-100.0, 90.0]);
    let length = |s: &Session| end(s, 0, 0).distance(end(s, 0, 1));
    let was = length(&s);
    assert!((was - 13600f64.sqrt()).abs() < 1e-4, "{was}");
    grow(&mut s);
    assert!((length(&s) - was).abs() < 1e-4, "{} {was}", length(&s));
    assert_eq!(links(&s), 1);
    assert!((end(&s, 0, 0).x + 250.0).abs() < 1e-4);
}

#[test]
fn a_recorded_drop_keeps_the_size_it_gave() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-100.0, 20.0], [0.0, 60.0]);
    s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 110})).unwrap();
    drop_end(&mut s, 0, 0, [-200.0, 40.0]);
    let length = |s: &Session| end(s, 0, 0).distance(end(s, 0, 1));
    let was = length(&s);
    assert!(was > 150.0 && links(&s) == 1, "{was}");
    grow(&mut s);
    assert!((length(&s) - was).abs() < 1e-4, "{} {was}", length(&s));
    assert!(links(&s) == 1 && (end(&s, 0, 0).x + 250.0).abs() < 1e-4);
}

/// A line whose links can't hold loses its own constraint to the line before it, so those after it have another place
/// in the list when one of them is deleted.
#[test]
fn deleting_a_constraint_finds_it_at_another_place() {
    let mut s = session();
    for at in [[-200, -100, 0], [0, 0, 0]] {
        s.execute("primitive", &json!({"kind": "box", "at": at, "length": 100, "width": 100, "height": 20})).unwrap();
    }
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
    draw(&mut s, [-150.0, -50.0], [-50.0, 50.0]);
    draw(&mut s, [-50.0, 50.0], [50.0, -50.0]);
    draw(&mut s, [200.0, 0.0], [300.0, 0.0]);
    draw(&mut s, [200.0, 40.0], [300.0, 40.0]);
    let square =
        |s: &Session| s.active_sketch().unwrap().constraints.iter().filter(|c| matches!(c, Constraint::Perpendicular { .. })).count();
    assert_eq!((links(&s), square(&s)), (3, 1), "{:?}", s.active_sketch().unwrap().constraints);
    delete(&mut s, is_level(2));
    edit_first_step(&mut s, json!({"at": [-200, -80, 0]}));
    assert_eq!(square(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
    assert_eq!((level(&s, 2), level(&s, 3)), (0, 1), "{:?}", s.active_sketch().unwrap().constraints);
}

/// What only a replay uses is ignored in live edits, and isn't kept from one.
#[test]
fn live_edits_ignore_what_a_replay_uses() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    let id = s.active_sketch.unwrap();
    s.execute("line", &json!({"a": [0, 0], "b": [10, 0], "hold": true})).unwrap();
    let given = json!({"sketch": id.0, "entity": 0, "value": {"type": "line", "a": [0, 0], "b": [20, 0]}});
    let mut with_record = given.clone();
    with_record["was"] = json!([[0, {"type": "line", "a": [0, 0], "b": [20, 0]}]]);
    with_record["holds"] = json!([]);
    s.execute("set_entity", &with_record).unwrap();
    assert_eq!(end(&s, 0, 1), DVec2::new(20.0, 0.0));
    assert_eq!(last_logged(&s), given);
    assert!(matches!(s.active_sketch().unwrap().constraints[..], [Constraint::Coincident { .. }, Constraint::Horizontal { .. }]));
    s.execute("delete_constraint", &json!({"index": 1, "link": [0, 0], "plain": 0, "was": null})).unwrap();
    assert!(matches!(s.active_sketch().unwrap().constraints[..], [Constraint::Coincident { .. }]));
    assert_eq!(last_logged(&s), json!({"index": 1}));
}

#[test]
fn a_hold_that_is_no_end_is_refused() {
    let mut s = session();
    let id = board(&mut s);
    draw(&mut s, [-100.0, 20.0], [0.0, 60.0]);
    let value = line_with_end(&s, 0, 0, [-200.0, 40.0]);
    for hold in [json!(true), json!([0, 2]), json!([7, 0]), json!([0, -1])] {
        let was = s.doc.sketches.clone();
        let edit = json!({"sketch": id.0, "entity": 0, "value": value, "hold": hold});
        assert!(s.execute("set_entity", &edit).is_err(), "{hold}");
        assert_eq!(s.doc.sketches, was);
    }
}

/// Records that don't fit are left alone: the edits replay by their plain params.
#[test]
fn edits_with_a_bad_record_replay_plainly() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-100.0, 20.0], [0.0, 60.0]);
    draw(&mut s, [-50.0, -40.0], [50.0, -40.0]);
    drop_end(&mut s, 0, 0, [-200.0, 40.0]);
    delete(&mut s, is_level(1));
    let logged: Vec<_> = s.doc.history[1].entries.iter().map(|e| e.params.clone()).collect();
    let (edit, deletion) = (logged.len() - 2, logged.len() - 1);
    assert!(logged[edit]["was"].is_array() && logged[edit]["holds"].is_array() && logged[deletion]["plain"].is_u64(), "{logged:?}");
    s.execute("exit_sketching", &json!({})).unwrap();
    let wrong = [json!(7), json!([]), json!([9, 9]), json!([[9, 9]]), json!([[4_000_000_000u32, 1]]), json!({"a": 1}), json!("x")];
    let spline = json!([[0, {"type": "spline", "points": [[0, 0], [1, 1], [2, 0]]}]]);
    for (length, bad) in (500..).zip(wrong.iter().chain([&spline])) {
        for (entry, key) in [(edit, "was"), (edit, "holds"), (edit, "hold"), (deletion, "link"), (deletion, "was")] {
            let entries = &mut s.doc.history[1].entries;
            (entries[edit].params, entries[deletion].params) = (logged[edit].clone(), logged[deletion].clone());
            entries[entry].params[key] = bad.clone();
            s.replayed = Default::default();
            s.execute("edit_step", &json!({"step": 0, "params": {"length": length}})).unwrap();
            no_errors(&s);
            let sk = &s.doc.sketches[0];
            assert!(sk.entities.iter().flat_map(points).all(DVec2::is_finite), "{key} {bad}: {:?}", sk.entities);
            let right_one_gone = !sk.constraints.iter().any(is_level(1));
            assert!(right_one_gone || key == "link", "{key} {bad}: {:?}", sk.constraints);
        }
    }
}

/// Without links nothing new is kept of an edit either.
#[test]
fn edits_without_links_log_what_was_given() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    let id = s.active_sketch.unwrap();
    s.execute("line", &json!({"a": [5, 5], "b": [10, 5], "hold": true})).unwrap();
    let edit = json!({"sketch": id.0, "entity": 0, "value": {"type": "line", "a": [5, 5], "b": [20, 5]}, "hold": [0, 1]});
    s.execute("set_entity", &edit).unwrap();
    assert_eq!(last_logged(&s), edit);
    s.execute("delete_constraint", &json!({"index": 0})).unwrap();
    assert_eq!(last_logged(&s), json!({"index": 0}));
}

/// The second line is drawn while a fillet has taken the first one's link, and goes along when the link is back.
#[test]
fn a_line_drawn_while_the_links_are_gone_stays_joined_when_they_return() {
    let mut s = suppressed(round_right_edge);
    draw(&mut s, [200.0, 0.0], [0.0, 20.0]);
    turn_step_1(&mut s, true);
    assert_eq!(links(&s), 0);
    let from = end(&s, 0, 0);
    draw(&mut s, from.to_array(), [60.0, -50.0]);
    assert!(end(&s, 1, 0).distance(from) < 1e-9);
    turn_step_1(&mut s, false);
    grow(&mut s);
    assert_eq!((s.active_sketch().unwrap().entities.len(), links(&s)), (2, 1), "{:?}", s.active_sketch().unwrap().constraints);
    assert_end(&s, 0, 0, 250.0, 0.0);
    assert!(end(&s, 1, 0).distance(end(&s, 0, 0)) < 1e-6, "{:?} {:?}", end(&s, 0, 0), end(&s, 1, 0));
}

/// Runs every step again from an empty document, with nothing changed.
fn rebuild_unchanged(s: &mut Session) {
    s.execute("exit_sketching", &json!({})).unwrap();
    s.replayed = Default::default();
    s.execute("edit_step", &json!({"step": 0, "params": {"length": 400}})).unwrap();
    no_errors(s);
    reopen(s);
}

/// The open sketch has the curves of `was`, and its constraints in the same order, sizes included.
fn assert_same(s: &Session, was: &shapecraft_doc::Sketch) {
    let now = s.active_sketch().unwrap();
    assert_same_curves(s, was);
    assert_eq!(now.constraints.len(), was.constraints.len(), "{:?}\n{:?}", now.constraints, was.constraints);
    for (c, w) in now.constraints.iter().zip(&was.constraints) {
        let same = match (c, w) {
            (Constraint::Distance { a, value, .. }, Constraint::Distance { a: b, value: v, .. }) => a == b && (value - v).abs() < 1e-6,
            _ => c == w,
        };
        assert!(same, "{c:?}, not {w:?}");
    }
}

fn assert_same_curves(s: &Session, was: &shapecraft_doc::Sketch) {
    let now = s.active_sketch().unwrap();
    assert_eq!(now.entities.len(), was.entities.len());
    for (e, w) in now.entities.iter().zip(&was.entities) {
        assert!(points(e).iter().zip(points(w)).all(|(p, q)| p.distance(q) < 1e-5), "{e:?}, not {w:?}");
    }
}

#[test]
fn a_rebuild_keeps_the_size_a_linked_ends_drop_gave() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 30.0], [-100.0, 20.0]);
    s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 100})).unwrap();
    drop_end(&mut s, 0, 0, [-180.0, 60.0]);
    let was = s.active_sketch().unwrap().clone();
    assert!((end(&s, 0, 0).distance(end(&s, 0, 1)) - 7917f64.sqrt()).abs() < 0.01, "{:?}", was.entities);
    rebuild_unchanged(&mut s);
    assert_same(&s, &was);
}

#[test]
fn a_rebuild_keeps_a_linked_end_on_the_line_it_was_dropped_on() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 35.0], [-142.0, 56.0]);
    draw(&mut s, [-165.0, -40.0], [-100.0, -60.0]);
    drop_end(&mut s, 0, 0, [-165.0, -40.0]);
    assert_end(&s, 0, 0, -200.0, -40.0);
    assert_end(&s, 1, 0, -200.0, -40.0);
    let was = s.active_sketch().unwrap().clone();
    rebuild_unchanged(&mut s);
    assert_same(&s, &was);
    grow(&mut s);
    assert_end(&s, 0, 0, -250.0, -40.0);
    assert_end(&s, 1, 0, -250.0, -40.0);
}

/// An end linked to an edge slides along its whole line, past the corner too.
#[test]
fn a_rebuild_keeps_an_end_that_slid_past_its_edge() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 30.0], [-100.0, 20.0]);
    drop_end(&mut s, 0, 0, [-210.0, 140.0]);
    assert_end(&s, 0, 0, -200.0, 140.0);
    let was = s.active_sketch().unwrap().clone();
    rebuild_unchanged(&mut s);
    assert_same(&s, &was);
}

/// Draws a line from `a` to `b` while the right edge's fillet is suppressed and drags it to `to`: with the fillet back
/// the links are gone and the ends are where they were after the drag, and without it everything is as it was.
fn a_dragged_line_stays_when_its_links_go([a, b]: [[f64; 2]; 2], to: [[f64; 2]; 2], hold: Option<usize>) {
    let mut s = suppressed(round_right_edge);
    draw(&mut s, a, b);
    let linked = links(&s);
    assert!(linked > 0);
    let [p, q] = to.map(|[x, y]| uv(&s, x, y));
    let mut edit = json!({"sketch": s.active_sketch.unwrap().0, "entity": 0, "value": {"type": "line", "a": [p.x, p.y], "b": [q.x, q.y]}});
    if let Some(index) = hold {
        edit["hold"] = json!([0, index]);
    }
    s.execute("set_entity", &edit).unwrap();
    let was = s.active_sketch().unwrap().clone();
    turn_step_1(&mut s, true);
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
    assert_same_curves(&s, &was);
    turn_step_1(&mut s, false);
    assert_eq!(links(&s), linked);
    assert_same(&s, &was);
}

#[test]
fn a_drag_that_its_link_pulled_back_stays_when_the_link_goes() {
    for hold in [None, Some(0)] {
        a_dragged_line_stays_when_its_links_go([[200.0, 0.0], [100.0, 20.0]], [[150.0, 60.0], [100.0, 20.0]], hold);
    }
}

#[test]
fn a_push_that_the_links_stopped_stays_when_they_go() {
    for hold in [None, Some(0)] {
        a_dragged_line_stays_when_its_links_go([[200.0, 0.0], [200.0, -100.0]], [[160.0, 0.0], [160.0, -100.0]], hold);
    }
}

#[test]
fn a_drag_that_the_links_stopped_never_fails_the_step_when_they_go() {
    for hold in [None, Some(0)] {
        a_dragged_line_stays_when_its_links_go([[200.0, 0.0], [200.0, -100.0]], [[-95.0, -100.0], [200.0, -100.0]], hold);
    }
}

/// An end dropped on the other end of its own line leaves no length: what's linked beside it stays linked.
#[test]
fn a_rebuild_keeps_the_links_beside_a_line_folded_up() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [200.0, 0.0], [-80.0, -58.0]);
    draw(&mut s, [-28.0, -63.0], [200.0, 0.0]);
    let moved = json!([[0, line_with_end(&s, 0, 0, [170.0, 88.0])], [1, line_with_end(&s, 1, 1, [170.0, 88.0])]]);
    s.execute("set_entity", &json!({"sketch": s.active_sketch.unwrap().0, "entities": moved})).unwrap();
    drop_end(&mut s, 1, 0, [200.0, 0.0]);
    let live = s.active_sketch().unwrap().clone();
    assert!(links_of(&s, 0, 0).len() == 1 && end(&s, 1, 0).distance(end(&s, 1, 1)) < 1e-5, "{live:?}");

    rebuild_unchanged(&mut s);
    assert_same(&s, &live);
}

/// An arc pulled where its two links can't follow folds up at their corner: they're still its links after a rebuild.
#[test]
fn a_rebuild_keeps_the_links_of_an_arc_folded_up() {
    let mut s = session();
    board(&mut s);
    let (a, mid, b) = (uv(&s, 200.0, -100.0), uv(&s, 113.0, -181.0), uv(&s, 26.0, -100.0));
    s.execute("arc", &json!({"a": a.to_array(), "mid": mid.to_array(), "b": b.to_array(), "hold": true})).unwrap();
    let to = uv(&s, 200.0, 31.0);
    let value = json!({"type": "arc", "a": a.to_array(), "mid": mid.to_array(), "b": to.to_array()});
    s.execute("set_entity", &json!({"sketch": s.active_sketch.unwrap().0, "entity": 0, "value": value, "hold": [0, 1]})).unwrap();
    let corner = DVec2::new(200.0, -100.0);
    let folded = |s: &Session| {
        assert_eq!(links(s), 2);
        assert!(end(s, 0, 0).distance(corner) < 1e-5 && end(s, 0, 1).distance(corner) < 1e-5);
        assert!(points(&s.active_sketch().unwrap().entities[0]).iter().all(|p| p.is_finite()));
    };
    folded(&s);

    rebuild_unchanged(&mut s);
    folded(&s);
}

/// An end drawn onto two lines that lie on each other, but for rounding, stays where it was drawn.
#[test]
fn a_rebuild_keeps_an_end_drawn_onto_two_lines_at_once() {
    let mut s = session();
    board(&mut s);
    for [from, to] in [[[100.0000008, -78.0], [100.00000095, 28.0]], [[100.0000003, 90.0], [100.0000006, -83.0]]] {
        let (a, b) = (uv(&s, from[0], from[1]), uv(&s, to[0], to[1]));
        s.execute("line", &json!({"a": a.to_array(), "b": b.to_array()})).unwrap();
    }
    draw(&mut s, [-200.0, -50.0], [100.0, 0.0]);
    let live = s.active_sketch().unwrap().clone();
    assert_eq!((links(&s), live.constraints.len()), (1, 3));

    rebuild_unchanged(&mut s);
    assert_same(&s, &live);
}

/// Draws `lines` while the right edge's fillet is suppressed and adds a constraint that slides the linked end along the
/// edge: with the fillet back every end stays where the constraint put it, and without it the link is back too.
fn a_constraint_stays_when_its_links_go(lines: &[[[f64; 2]; 2]], constraint: serde_json::Value) {
    let mut s = suppressed(round_right_edge);
    for [a, b] in lines {
        draw(&mut s, *a, *b);
    }
    let (linked, drawn) = (links(&s), s.active_sketch().unwrap().clone());
    assert!(linked > 0);
    s.execute("constrain", &constraint).unwrap();
    let was = s.active_sketch().unwrap().clone();
    assert_ne!(was.entities, drawn.entities, "{constraint}");
    let own = was.constraints.last().unwrap();

    turn_step_1(&mut s, true);
    assert_eq!(links(&s), 0);
    assert_same_curves(&s, &was);
    assert!(s.active_sketch().unwrap().constraints.contains(own), "{constraint}");
    turn_step_1(&mut s, false);
    assert_eq!(links(&s), linked);
    assert_same(&s, &was);
    rebuild_unchanged(&mut s);
    assert_same(&s, &was);
}

#[test]
fn a_typed_length_leaves_the_line_in_place_when_its_link_goes() {
    let length = json!({"kind": "distance", "entities": [0], "value": 320});
    a_constraint_stays_when_its_links_go(&[[[-33.0, 21.0], [200.0, -78.0]]], length.clone());
    // The line that goes on from the linked end went along.
    a_constraint_stays_when_its_links_go(&[[[-33.0, 21.0], [200.0, -78.0]], [[200.0, -78.0], [90.0, 60.0]]], length);
}

#[test]
fn other_constraints_leave_the_lines_in_place_when_a_link_goes() {
    let lines = [[[-33.0, 21.0], [200.0, -78.0]], [[-33.0, 21.0], [50.0, 60.0]]];
    for constraint in [
        json!({"kind": "horizontal_vertical", "entities": [0]}),
        json!({"kind": "perpendicular", "entities": [1, 0]}),
        json!({"kind": "angle", "entities": [1, 0], "value": 60}),
        json!({"kind": "horizontal_vertical", "elements": [{"kind": "point", "entity": 1, "index": 1}, {"kind": "point", "entity": 0, "index": 1}]}),
        json!({"kind": "point_distance", "value": 170, "elements": [{"kind": "point", "entity": 1, "index": 1}, {"kind": "point", "entity": 0, "index": 1}]}),
    ] {
        a_constraint_stays_when_its_links_go(&lines, constraint);
    }
}

/// Without links nothing new is kept of a constraint, and a live call ignores what only a replay uses.
#[test]
fn a_constraint_logs_only_what_was_given_without_links() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("line", &json!({"a": [5, 5], "b": [10, 5]})).unwrap();
    let given = json!({"kind": "distance", "entities": [0], "value": 20});
    let mut more = given.clone();
    more["was"] = json!([[0, {"type": "line", "a": [5, 5], "b": [10, 5]}]]);
    more["to"] = json!([[0, {"type": "line", "a": [5, 5], "b": [5, 25]}]]);
    s.execute("constrain", &more).unwrap();
    assert_eq!(last_logged(&s), given);
    assert!(end_uv(&s, 0, 1).distance(DVec2::new(25.0, 5.0)) < 1e-4, "{:?}", end_uv(&s, 0, 1));
}

/// Records that don't fit are left alone: the constraint is added from where the curves are.
#[test]
fn a_constraint_with_a_bad_record_replays_plainly() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-33.0, 21.0], [200.0, -78.0]);
    s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 320})).unwrap();
    let logged = last_logged(&s);
    assert!(logged["was"].is_array() && logged["to"].is_array(), "{logged}");
    s.execute("exit_sketching", &json!({})).unwrap();
    let folded = json!([[0, {"type": "line", "a": [1, 1], "b": [1, 1]}]]);
    let wrong = [json!(7), json!([]), json!([[9, 9]]), json!([[4_000_000_000u32, 1]]), json!({"a": 1}), folded];
    for (length, bad) in (401..).zip(&wrong) {
        for key in ["was", "to"] {
            let entry = s.doc.history[1].entries.last_mut().unwrap();
            entry.params = logged.clone();
            entry.params[key] = bad.clone();
            s.replayed = Default::default();
            s.execute("edit_step", &json!({"step": 0, "params": {"length": length}})).unwrap();
            no_errors(&s);
            let sk = &s.doc.sketches[0];
            let ends = points(&sk.entities[0]);
            assert!((ends[0].distance(ends[1]) - 320.0).abs() < 1e-3, "{key} {bad}: {ends:?}");
            assert_eq!(sk.constraints.iter().filter(|c| c.on_body()).count(), 1, "{key} {bad}");
        }
    }
}

/// Ends `a` and `b` ([line, end]) of the open sketch are at one spot.
fn assert_joined(s: &Session, a: [usize; 2], b: [usize; 2]) {
    let (p, q) = (end(s, a[0], a[1]), end(s, b[0], b[1]));
    assert!(p.distance(q) < 1e-5, "{a:?} at {p:?}, {b:?} at {q:?}");
}

/// Drops end `index` of line `k` on end 0 of line 0, with "hold" or without.
fn drop_on_first(s: &mut Session, k: usize, index: usize, hold: bool) {
    let to = end(s, 0, 0).to_array();
    if hold { drop_end(s, k, index, to) } else { drag(s, k, index, to) }
}

#[test]
fn an_end_dropped_on_a_linked_end_stays_on_it() {
    for hold in [true, false] {
        let mut s = session();
        board(&mut s);
        draw(&mut s, [200.0, 10.0], [100.0, 40.0]);
        draw(&mut s, [20.0, -60.0], [60.0, -30.0]);
        drop_on_first(&mut s, 1, 1, hold);
        let was = s.active_sketch().unwrap().clone();
        rebuild_unchanged(&mut s);
        assert_same(&s, &was);
        grow(&mut s);
        assert_end(&s, 0, 0, 250.0, 10.0);
        assert_joined(&s, [1, 1], [0, 0]);
        assert_end(&s, 1, 0, 20.0, -60.0);
    }
}

#[test]
fn an_outline_closed_by_a_drop_stays_closed() {
    for hold in [true, false] {
        let mut s = session();
        board(&mut s);
        draw(&mut s, [200.0, 10.0], [100.0, 40.0]);
        draw(&mut s, [100.0, 40.0], [120.0, -50.0]);
        draw(&mut s, [120.0, -50.0], [170.0, -30.0]);
        drop_on_first(&mut s, 2, 1, hold);
        grow(&mut s);
        assert_end(&s, 0, 0, 250.0, 10.0);
        for [a, b] in [[[0, 1], [1, 0]], [[1, 1], [2, 0]], [[2, 1], [0, 0]]] {
            assert_joined(&s, a, b);
        }
    }
}

/// The end has a link of its own, but the one it's dropped on slides along the edge to keep its line's length.
#[test]
fn a_linked_end_dropped_on_another_goes_where_that_one_goes() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [100.0, -60.0], [200.0, 10.0]);
    s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 180})).unwrap();
    draw(&mut s, [20.0, 30.0], [200.0, -40.0]);
    let to = end(&s, 0, 1).to_array();
    drop_end(&mut s, 1, 1, to);
    let was = s.active_sketch().unwrap().clone();
    assert_eq!((links_of(&s, 0, 1).len(), links_of(&s, 1, 1).len()), (1, 1));
    rebuild_unchanged(&mut s);
    assert_same(&s, &was);

    grow(&mut s);
    let slid = end(&s, 0, 1);
    assert!((slid.x - 250.0).abs() < 1e-5 && (slid.y - to[1]).abs() > 10.0, "{slid:?}");
    assert_joined(&s, [1, 1], [0, 1]);
    assert_eq!((links_of(&s, 0, 1).len(), links_of(&s, 1, 1).len()), (1, 1));
}

/// The edge's fillet moves the face's middle, and with it the origin, away from the corner that was rounded there. With
/// the links followed no corner is left at that place: the sketch is made as it was drawn, without any.
#[test]
fn a_corner_rounded_on_the_origin_never_takes_the_sketch_away() {
    let mut s = suppressed(round_right_edge);
    draw(&mut s, [200.0, -78.0], [0.0, 0.0]);
    draw(&mut s, [0.0, 0.0], [200.0, 60.0]);
    s.execute("sketch_fillet", &json!({"corners": [[0, 0]], "radius": 5})).unwrap();
    let was = s.active_sketch().unwrap().clone();
    assert_eq!((was.entities.len(), links(&s)), (3, 2));

    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("suppress_step", &json!({"step": 1, "suppressed": false})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_eq!(links(&s), 0);
    assert_same_curves(&s, &was);
    turn_step_1(&mut s, false);
    no_errors(&s);
    assert_same(&s, &was);
}

/// With another corner rounded at a place the board leaves, growing it draws the sketch without links: a typed length
/// keeps what it made, also when a corner was rounded there.
#[test]
fn a_typed_length_keeps_its_place_when_all_links_go() {
    for round_slid_end in [false, true] {
        let mut s = session();
        board(&mut s);
        draw(&mut s, [200.0, 10.0], [100.0, 40.0]);
        draw(&mut s, [200.0, 10.0], [100.0, -50.0]);
        draw(&mut s, [-33.0, 21.0], [200.0, -78.0]);
        draw(&mut s, [200.0, -78.0], [120.0, -90.0]);
        s.execute("constrain", &json!({"kind": "distance", "entities": [2], "value": 320})).unwrap();
        let mut corners = vec![uv(&s, 200.0, 10.0)];
        if round_slid_end {
            corners.insert(0, end_uv(&s, 2, 1));
        }
        for at in corners {
            s.execute("sketch_fillet", &json!({"corners": [at.to_array()], "radius": 2})).unwrap();
        }
        let was = s.active_sketch().unwrap().clone();
        grow(&mut s);
        assert_same_curves(&s, &was);
        assert_eq!(links(&s), 0);
    }
}

/// Rounds (or cuts) the corner of the open sketch at world `at`.
fn cut_corner(s: &mut Session, command: &str, at: [f64; 2]) {
    let at = uv(s, at[0], at[1]).to_array();
    s.execute(command, &json!({"corners": [at], "radius": 5, "distance": 5})).unwrap();
}

/// Drags the last of the lines drawn before a corner was cut, which touches nothing: the others stay as they were.
fn drag_another(s: &mut Session, k: usize) {
    let was = s.active_sketch().unwrap().clone();
    drag(s, k, 1, [-30.0, 50.0]);
    let mut now = s.active_sketch().unwrap().clone();
    assert_ne!(now.entities[k], was.entities[k]);
    now.entities[k] = was.entities[k].clone();
    for (e, w) in now.entities.iter().zip(&was.entities) {
        assert!(points(e).iter().zip(points(w)).all(|(p, q)| p.distance(q) < 1e-5), "{e:?}, not {w:?}");
    }
}

#[test]
fn a_cut_off_corner_lets_go_of_the_edge() {
    for command in ["sketch_fillet", "sketch_chamfer"] {
        let mut s = session();
        board(&mut s);
        draw(&mut s, [200.0, 10.0], [100.0, 100.0]);
        draw(&mut s, [200.0, 10.0], [100.0, -50.0]);
        draw(&mut s, [-50.0, 0.0], [-20.0, 30.0]);
        assert_eq!(links(&s), 2);
        cut_corner(&mut s, command, [200.0, 10.0]);
        assert!(links_of(&s, 0, 0).is_empty() && links_of(&s, 1, 0).is_empty(), "{command}");
        assert_eq!(links_of(&s, 0, 1).len(), 1, "{command}");
        drag_another(&mut s, 2);
        let was = s.active_sketch().unwrap().clone();
        rebuild_unchanged(&mut s);
        assert_same(&s, &was);
    }
}

#[test]
fn a_cut_free_corner_keeps_the_links_of_its_lines() {
    for command in ["sketch_fillet", "sketch_chamfer"] {
        let mut s = session();
        board(&mut s);
        draw(&mut s, [200.0, 10.0], [100.0, 40.0]);
        draw(&mut s, [100.0, 40.0], [100.0, -50.0]);
        draw(&mut s, [-50.0, 0.0], [-20.0, 30.0]);
        cut_corner(&mut s, command, [100.0, 40.0]);
        assert_eq!((links(&s), links_of(&s, 0, 0).len()), (1, 1), "{command}");
        drag_another(&mut s, 2);
        let was = s.active_sketch().unwrap().clone();
        rebuild_unchanged(&mut s);
        assert_same(&s, &was);
        grow(&mut s);
        assert_end(&s, 0, 0, 250.0, 10.0);
    }
}

/// The line lies on the edge, and what's left of it still does.
#[test]
fn a_cut_end_that_stays_on_its_edge_keeps_its_link() {
    for command in ["sketch_fillet", "sketch_chamfer"] {
        let mut s = session();
        board(&mut s);
        draw(&mut s, [200.0, -50.0], [200.0, 40.0]);
        draw(&mut s, [200.0, 40.0], [100.0, 60.0]);
        cut_corner(&mut s, command, [200.0, 40.0]);
        assert_eq!((links_of(&s, 0, 0).len(), links_of(&s, 0, 1).len(), links(&s)), (1, 1, 2), "{command}");
        let was = s.active_sketch().unwrap().clone();
        rebuild_unchanged(&mut s);
        assert_same(&s, &was);
    }
}

#[test]
fn disconnect_frees_one_end() {
    for explicit in [false, true] {
        let mut s = session();
        let id = board(&mut s);
        draw(&mut s, [0.0, 100.0], [-200.0, -100.0]);
        s.selection = vec![shapecraft_doc::Pick::SketchPoint { sketch: id, entity: 0, index: 1 }];
        let params = if explicit { json!({"points": [[0, 1]]}) } else { json!({}) };
        assert_eq!(s.execute("disconnect", &params).unwrap().value["removed"], 1);
        assert!(matches!(s.active_sketch().unwrap().constraints.as_slice(), [Constraint::Midpoint { .. }]));
        drag(&mut s, 0, 1, [-150.0, -70.0]);
        assert_end(&s, 0, 1, -150.0, -70.0);
        assert!(s.execute("disconnect", &params).is_err());
    }
}

#[test]
fn disconnect_refuses_a_free_end() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-120.0, 30.0], [-50.0, 60.0]);
    let was = s.active_sketch().unwrap().clone();
    let err = s.execute("disconnect", &json!({"points": [[0, 0]]})).unwrap_err();
    assert!(err.to_string().contains("that end isn't held on anything"), "{err}");
    let sk = s.active_sketch().unwrap();
    assert_eq!((&sk.entities, &sk.constraints), (&was.entities, &was.constraints));
}

#[test]
fn disconnect_frees_the_joint_and_keeps_it_joined() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [0.0, 30.0], [-200.0, -100.0]);
    draw(&mut s, [-200.0, -100.0], [50.0, 40.0]);
    s.execute("disconnect", &json!({"points": [[1, 0]]})).unwrap();
    assert_eq!(links(&s), 0);
    assert_joined(&s, [0, 1], [1, 0]);
}

#[test]
fn disconnect_frees_an_end_on_a_sketch_curve() {
    let mut s = session();
    board(&mut s);
    s.execute("circle", &json!({"center": [0, 0], "radius": 20})).unwrap();
    let plane = s.active_sketch().unwrap().plane;
    let a = plane.to_world(DVec2::new(20.0, 0.0));
    let b = plane.to_world(DVec2::new(35.0, 25.0));
    draw(&mut s, [a.x, a.y], [b.x, b.y]);
    let sk = s.active_sketch().unwrap();
    assert_eq!(shapecraft_doc::constraints::holds_at(&sk.entities, &sk.constraints, 1, 0).len(), 1);
    assert_eq!(s.execute("disconnect", &json!({"points": [[1, 0]]})).unwrap().value["removed"], 1);
    let sk = s.active_sketch().unwrap();
    assert!(shapecraft_doc::constraints::holds_at(&sk.entities, &sk.constraints, 1, 0).is_empty());
}

#[test]
fn disconnect_frees_an_end_on_a_rectangles_middle() {
    for reverse in [false, true] {
        let mut s = session();
        board(&mut s);
        s.execute("rectangle", &json!({"corner": [-10, -10], "opposite": [10, 10]})).unwrap();
        s.execute("line", &json!({"a": [4, 3], "b": [30, 40], "anchor": false})).unwrap();
        let mut elements = [json!({"kind": "center", "lines": [0, 1, 2, 3]}), json!({"kind": "point", "entity": 4, "index": 0})];
        if reverse {
            elements.reverse();
        }
        let before = s.active_sketch().unwrap().constraints.len();
        s.execute("constrain", &json!({"kind": "coincident", "elements": elements})).unwrap();
        assert_eq!(s.execute("disconnect", &json!({"points": [[4, 0]]})).unwrap().value["removed"], 1);
        assert_eq!(s.active_sketch().unwrap().constraints.len(), before);
    }
}

#[test]
fn moving_a_curve_drops_its_links() {
    for (command, params) in [
        ("translate", json!({"by": [10, 0, 0]})),
        ("translate", json!({"by": [0, 0, 10]})),
        ("change_sketch_plane", json!({"plane": "xy"})),
        ("duplicate_sketch", json!({})),
    ] {
        let mut s = session();
        let id = board(&mut s);
        draw(&mut s, [0.0, 100.0], [-200.0, -100.0]);
        s.selection = vec![shapecraft_doc::Pick::SketchEntity { sketch: id, entity: 0 }];
        let mut params = params;
        params["sketch"] = json!(id.0);
        let result = s.execute(command, &params).unwrap().value;
        let moved = ItemId(result["sketch"].as_u64().unwrap());
        assert!(s.doc.sketch(moved).unwrap().constraints.iter().all(|c| !c.on_body()), "{command}");
        if moved != id {
            assert_eq!(links(&s), 2);
        }
    }
}

#[test]
fn a_dimension_to_a_body_edge_follows_that_edge_through_history() {
    let mut s = session();
    board(&mut s);
    let a = uv(&s, -100.0, -100.0);
    let b = uv(&s, -40.0, -20.0);
    s.execute("rectangle", &json!({"corner": a.to_array(), "opposite": b.to_array()})).unwrap();
    let edge = edges_where(&s, 0, |p| (p[0] + 200.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3)[0];
    let sk = s.active_sketch().unwrap();
    let line = sk.entities.iter().position(|e| points(e).iter().all(|p| (sk.plane.to_world(*p).x + 100.0).abs() < 1e-6)).unwrap();
    let body = s.doc.bodies[0].id;
    let shape = EdgeShape::Line([0, 0, 1, 1]);
    let pick = Element::BodyEdge { body, edge, shape };
    let side = Element::Segment { entity: line as u32, index: 0 };
    let set = |s: &mut Session, value| {
        s.execute("constrain", &json!({"kind": "point_distance", "elements": [side, pick], "value": value})).unwrap();
    };
    set(&mut s, 85);
    set(&mut s, 75);
    assert_eq!(links(&s), 1);
    let world_x = |s: &Session| end(s, line, 0).x;
    assert!((world_x(&s) + 125.0).abs() < 1e-5);
    grow(&mut s);
    assert_eq!(links(&s), 1);
    assert!((world_x(&s) + 175.0).abs() < 1e-5);
    let dimension = s.active_sketch().unwrap().constraints.iter().position(Constraint::on_body).unwrap();
    s.execute("delete_constraint", &json!({"index": dimension})).unwrap();
    rebuild_unchanged(&mut s);
    assert_eq!(links(&s), 0);
}

#[test]
fn a_dimension_to_a_removed_body_edge_lets_go() {
    let mut s = suppressed(round_right_edge);
    draw(&mut s, [130.0, -40.0], [130.0, 40.0]);
    let edge = right_edge(&s)[0];
    let body = s.doc.bodies[0].id;
    s.execute(
        "select",
        &json!({"picks": [
            shapecraft_doc::Pick::Edge { body, edge },
            shapecraft_doc::Pick::SketchEntity { sketch: s.active_sketch.unwrap(), entity: 0 },
        ]}),
    )
    .unwrap();
    s.execute("constrain", &json!({"kind": "point_distance", "value": 60})).unwrap();
    assert_eq!(links(&s), 1);
    let was = s.active_sketch().unwrap().clone();

    turn_step_1(&mut s, true);
    assert_eq!(links(&s), 0);
    assert_same_curves(&s, &was);
    turn_step_1(&mut s, false);
    assert_same(&s, &was);
}

/// The rim of the hole at (50, 0) on the board's top.
fn hole_rim(s: &Session) -> u32 {
    let rim = edges_where(s, 0, |p| (p[2] - 20.0).abs() < 1e-3 && ((p[0] - 50.0).hypot(p[1]) - 5.0).abs() < 1e-3);
    assert_eq!(rim.len(), 1);
    rim[0]
}

fn pick_rim_and(s: &mut Session, entity: u32) {
    let (body, sketch, edge) = (s.doc.bodies[0].id, s.active_sketch.unwrap(), hole_rim(s));
    let picks = [shapecraft_doc::Pick::Edge { body, edge }, shapecraft_doc::Pick::SketchEntity { sketch, entity }];
    s.execute("select", &json!({ "picks": picks })).unwrap();
}

fn circle_center(s: &Session, k: usize) -> DVec2 {
    let sk = s.active_sketch().unwrap();
    let SketchEntity::Circle { center, .. } = sk.entities[k] else { panic!("{:?}", sk.entities[k]) };
    let w = sk.plane.to_world(center);
    DVec2::new(w.x, w.y)
}

/// The board with a hole at (50, 0), a sketch on its top, and a circle 20 round at (60, 10).
fn circle_beside_hole(s: &mut Session) {
    holed_board(s, &[50.0]);
    sketch_on_top(s);
    let c = uv(s, 60.0, 10.0);
    s.execute("circle", &json!({"center": c.to_array(), "radius": 20})).unwrap();
}

#[test]
fn a_circle_goes_concentric_with_a_hole_and_follows_it() {
    let mut s = session();
    circle_beside_hole(&mut s);
    pick_rim_and(&mut s, 0);
    s.execute("constrain", &json!({"kind": "concentric"})).unwrap();
    assert_eq!(links(&s), 1);
    assert!(circle_center(&s, 0).distance(DVec2::new(50.0, 0.0)) < 1e-5);
    assert!(s.execute("constrain", &json!({"kind": "concentric"})).unwrap_err().to_string().contains("already concentric"));
    // The hole moves in an earlier step: the circle goes with it.
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 1, "params": {"at": [80, 0, -5]}})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_eq!(links(&s), 1);
    assert!(circle_center(&s, 0).distance(DVec2::new(80.0, 0.0)) < 1e-5, "{:?}", circle_center(&s, 0));
}

#[test]
fn a_concentric_on_a_removed_hole_lets_go() {
    let mut s = session();
    circle_beside_hole(&mut s);
    pick_rim_and(&mut s, 0);
    s.execute("constrain", &json!({"kind": "concentric"})).unwrap();
    // (In the sketch: its plane is placed by the face, which the hole changes.)
    let center = |s: &Session| match s.active_sketch().unwrap().entities[0] {
        SketchEntity::Circle { center, .. } => center,
        ref e => panic!("{e:?}"),
    };
    let was = center(&s);
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("suppress_step", &json!({"step": 1, "suppressed": true})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_eq!(links(&s), 0);
    assert!(center(&s).distance(was) < 1e-5, "the circle stays where it was: {:?}, not {was:?}", center(&s));
}

#[test]
fn a_line_goes_tangent_and_a_circle_equal_to_a_hole() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_on_top(&mut s);
    let (a, b) = (uv(&s, 0.0, 20.0), uv(&s, 100.0, 22.0));
    s.execute("line", &json!({"a": a.to_array(), "b": b.to_array()})).unwrap();
    let c = uv(&s, -100.0, 0.0);
    s.execute("circle", &json!({"center": c.to_array(), "radius": 20})).unwrap();
    pick_rim_and(&mut s, 0);
    s.execute("constrain", &json!({"kind": "tangent"})).unwrap();
    pick_rim_and(&mut s, 1);
    s.execute("constrain", &json!({"kind": "equal"})).unwrap();
    let sk = s.active_sketch().unwrap();
    assert!(sk.constraints.iter().all(|c| residuals(&sk.entities, c).unwrap().iter().all(|r| r.abs() < 1e-6)));
    assert!(matches!(sk.entities[1], SketchEntity::Circle { radius, .. } if (radius - 5.0).abs() < 1e-6));
    assert_eq!(links(&s), 2);
}

#[test]
fn a_point_goes_onto_a_hole_rim() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_on_top(&mut s);
    let (a, b) = (uv(&s, 0.0, 30.0), uv(&s, 70.0, 30.0));
    s.execute("line", &json!({"a": a.to_array(), "b": b.to_array()})).unwrap();
    let (body, sketch, edge) = (s.doc.bodies[0].id, s.active_sketch.unwrap(), hole_rim(&s));
    let picks = [shapecraft_doc::Pick::Edge { body, edge }, shapecraft_doc::Pick::SketchPoint { sketch, entity: 0, index: 1 }];
    s.execute("select", &json!({ "picks": picks })).unwrap();
    s.execute("constrain", &json!({"kind": "coincident"})).unwrap();
    let e = end(&s, 0, 1);
    assert!((e.distance(DVec2::new(50.0, 0.0)) - 5.0).abs() < 1e-5, "{e:?}");
    assert_eq!(links(&s), 1);
}

#[test]
fn two_body_edges_constrain_nothing() {
    let mut s = session();
    holed_board(&mut s, &[-50.0, 50.0]);
    sketch_on_top(&mut s);
    let body = s.doc.bodies[0].id;
    let rims = edges_where(&s, 0, |p| (p[2] - 20.0).abs() < 1e-3 && ((p[0].abs() - 50.0).hypot(p[1]) - 5.0).abs() < 1e-3);
    assert_eq!(rims.len(), 2);
    let picks: Vec<_> = rims.iter().map(|&edge| shapecraft_doc::Pick::Edge { body, edge }).collect();
    s.execute("select", &json!({ "picks": picks })).unwrap();
    assert!(s.execute("constrain", &json!({"kind": "concentric"})).is_err());
    assert_eq!(links(&s), 0);
}

#[test]
fn an_impossible_body_constraint_changes_nothing() {
    let mut s = session();
    holed_board(&mut s, &[-50.0, 50.0]);
    sketch_on_top(&mut s);
    let c = uv(&s, 60.0, 10.0);
    s.execute("circle", &json!({"center": c.to_array(), "radius": 20})).unwrap();
    pick_rim_and(&mut s, 0);
    s.execute("constrain", &json!({"kind": "concentric"})).unwrap();
    let was = s.active_sketch().unwrap().clone();
    let (body, sketch) = (s.doc.bodies[0].id, s.active_sketch.unwrap());
    let other = edges_where(&s, 0, |p| (p[2] - 20.0).abs() < 1e-3 && ((p[0] + 50.0).hypot(p[1]) - 5.0).abs() < 1e-3)[0];
    let picks = [shapecraft_doc::Pick::Edge { body, edge: other }, shapecraft_doc::Pick::SketchEntity { sketch, entity: 0 }];
    s.execute("select", &json!({ "picks": picks })).unwrap();
    let err = s.execute("constrain", &json!({"kind": "concentric"})).unwrap_err().to_string();
    assert!(err.contains("Concentric can't be added"), "{err}");
    assert_same(&s, &was);
}

#[test]
fn a_circle_goes_tangent_to_a_hole() {
    let mut s = session();
    circle_beside_hole(&mut s);
    pick_rim_and(&mut s, 0);
    s.execute("constrain", &json!({"kind": "tangent"})).unwrap();
    let sk = s.active_sketch().unwrap();
    let SketchEntity::Circle { radius, .. } = sk.entities[0] else { panic!() };
    // The hole lies inside it: they touch with 20 - 5 between their centers.
    assert!((circle_center(&s, 0).distance(DVec2::new(50.0, 0.0)) - (radius - 5.0)).abs() < 1e-5, "{:?}", circle_center(&s, 0));
    assert_eq!(links(&s), 1);
}

#[test]
fn a_circle_goes_tangent_to_a_straight_body_edge_where_it_is() {
    let mut s = session();
    board(&mut s);
    let c = uv(&s, -150.0, 30.0);
    s.execute("circle", &json!({"center": c.to_array(), "radius": 10})).unwrap();
    let edge = edges_where(&s, 0, |p| (p[0] + 200.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3)[0];
    let (body, sketch) = (s.doc.bodies[0].id, s.active_sketch.unwrap());
    let picks = [shapecraft_doc::Pick::Edge { body, edge }, shapecraft_doc::Pick::SketchEntity { sketch, entity: 0 }];
    s.execute("select", &json!({ "picks": picks })).unwrap();
    s.execute("constrain", &json!({"kind": "tangent"})).unwrap();
    let SketchEntity::Circle { radius, .. } = s.active_sketch().unwrap().entities[0] else { panic!() };
    let at = circle_center(&s, 0);
    // It touches the edge across from where it was, not at the edge's end.
    assert!((at.y - 30.0).abs() < 1e-5 && ((at.x + 200.0) - radius).abs() < 1e-5, "{at:?}, {radius}");
}

#[test]
fn a_deleted_concentric_stays_deleted_when_an_earlier_step_changes() {
    let mut s = session();
    circle_beside_hole(&mut s);
    pick_rim_and(&mut s, 0);
    s.execute("constrain", &json!({"kind": "concentric"})).unwrap();
    let index = s.active_sketch().unwrap().constraints.iter().position(Constraint::on_body).unwrap();
    s.execute("delete_constraint", &json!({"index": index})).unwrap();
    assert_eq!(links(&s), 0);
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 1, "params": {"at": [80, 0, -5]}})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
}

#[test]
fn lines_go_parallel_perpendicular_and_equal_to_straight_body_edges_and_follow_them() {
    let mut s = session();
    board(&mut s);
    for (a, b) in [([-150.0, -50.0], [-140.0, 40.0]), ([0.0, -50.0], [10.0, 40.0]), ([50.0, -50.0], [120.0, 30.0])] {
        let (a, b) = (uv(&s, a[0], a[1]), uv(&s, b[0], b[1]));
        s.execute("line", &json!({"a": a.to_array(), "b": b.to_array()})).unwrap();
    }
    let side = edges_where(&s, 0, |p| (p[0] + 200.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3)[0];
    let front = edges_where(&s, 0, |p| (p[1] + 100.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3)[0];
    let (body, sketch) = (s.doc.bodies[0].id, s.active_sketch.unwrap());
    for (entity, edge, kind) in [(0, side, "parallel"), (1, front, "perpendicular"), (2, side, "equal")] {
        let picks = [shapecraft_doc::Pick::Edge { body, edge }, shapecraft_doc::Pick::SketchEntity { sketch, entity }];
        s.execute("select", &json!({ "picks": picks })).unwrap();
        s.execute("constrain", &json!({ "kind": kind })).unwrap();
    }
    let holds = |s: &Session| {
        let sk = s.active_sketch().unwrap();
        sk.constraints.iter().all(|c| residuals(&sk.entities, c).unwrap().iter().all(|r| r.abs() < 1e-6))
    };
    assert_eq!(links(&s), 3);
    assert!(holds(&s));
    // The board gets wider: the equal line grows with its side.
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 0, "params": {"width": 260}})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_eq!(links(&s), 3);
    assert!(holds(&s));
    let sk = s.active_sketch().unwrap();
    let [p, q] = points(&sk.entities[2])[..] else { panic!() };
    assert!((p.distance(q) - 260.0).abs() < 1e-5, "{}", p.distance(q));
}

/// The board with a sketch open on the plane y = 0, which cuts it in half: (u, v) is world (x, z).
fn sketch_across(s: &mut Session) -> ItemId {
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
    s.active_sketch.unwrap()
}

/// [`sketch_across`] with a circle in the middle of the board's height, at world x = -100.
fn circle_across(s: &mut Session) {
    sketch_across(s);
    s.execute("circle", &json!({"center": [-100, 10], "radius": 3})).unwrap();
}

fn center_of(entity: u32) -> Element {
    Element::Point { entity, index: 0 }
}

/// The left edge of the board's top.
fn top_left_edge(s: &Session) -> u32 {
    edges_where(s, 0, |p| (p[0] + 200.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3)[0]
}

/// The board's upright edge at the left in front: across the board it shows as a line at x = -200.
fn left_edge(s: &Session) -> u32 {
    edges_where(s, 0, |p| p[0] < -199.0 && (p[1] + 100.0).abs() < 1e-3)[0]
}

/// The board's front edge at this height.
fn front_edge(s: &Session, z: f32) -> u32 {
    edges_where(s, 0, |p| (p[1] + 100.0).abs() < 1e-3 && (p[2] - z).abs() < 1e-3)[0]
}

/// Types a distance from `a` to an edge of the first body.
fn side_distance(s: &mut Session, a: Element, edge: u32, value: f64) -> crate::Result<crate::Outcome> {
    let side = Element::BodyEdge { body: s.doc.bodies[0].id, edge, shape: EdgeShape::Line([0, 0, 1, 1]) };
    s.execute("constrain", &json!({"kind": "point_distance", "elements": [a, side], "value": value}))
}

/// The numbers of the open sketch's linked lines.
fn linked(s: &Session) -> Vec<u32> {
    shapecraft_doc::constraints::projected_lines(&s.active_sketch().unwrap().constraints).into_iter().collect()
}

fn distances(s: &Session) -> usize {
    s.active_sketch().unwrap().constraints.iter().filter(|c| matches!(c, Constraint::PointDistance { .. })).count()
}

fn assert_uv(s: &Session, k: usize, index: usize, u: f64, v: f64) {
    let e = end_uv(s, k, index);
    assert!(e.distance(DVec2::new(u, v)) < 1e-5, "curve {k}, point {index}: {e:?}, not ({u}, {v})");
}

/// Deletes curve `entity` of the open sketch.
fn delete_curve(s: &mut Session, entity: u32) {
    s.selection = vec![shapecraft_doc::Pick::SketchEntity { sketch: s.active_sketch.unwrap(), entity }];
    s.execute("delete", &json!({})).unwrap();
}

#[test]
fn a_circle_is_placed_by_distances_to_two_sides() {
    let mut s = session();
    board(&mut s);
    let c = uv(&s, -100.0, 40.0);
    s.execute("circle", &json!({"center": [c.x, c.y], "radius": 8})).unwrap();
    let (body, sketch) = (s.doc.bodies[0].id, s.active_sketch.unwrap());
    let left = edges_where(&s, 0, |p| (p[0] + 200.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3)[0];
    let back = edges_where(&s, 0, |p| (p[1] - 100.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3)[0];
    for (edge, value) in [(left, 30), (back, 25)] {
        let picks = [shapecraft_doc::Pick::SketchPoint { sketch, entity: 0, index: 0 }, shapecraft_doc::Pick::Edge { body, edge }];
        s.execute("select", &json!({ "picks": picks })).unwrap();
        s.execute("constrain", &json!({"kind": "point_distance", "value": value})).unwrap();
    }
    s.execute("constrain", &json!({"kind": "radius", "entities": [0], "value": 8})).unwrap();
    assert_end(&s, 0, 0, -170.0, 75.0);
    let sk = s.active_sketch().unwrap();
    assert_eq!(sk.entities.len(), 1);
    assert_eq!(fully_defined(&sk.entities, &sk.constraints), [true]);
    grow(&mut s);
    assert_end(&s, 0, 0, -220.0, 75.0);
    assert_eq!(links(&s), 2);
}

#[test]
fn every_kind_of_center_takes_a_distance_to_a_side() {
    let shapes = [
        ("ellipse", json!({"center": [-20, 10], "rx": 9, "ry": 5, "angle": 25}), center_of(0)),
        ("polygon", json!({"center": [-20, 10], "radius": 9, "sides": 5}), center_of(0)),
        ("arc", json!({"a": [-30, 10], "mid": [-22, 19], "b": [-11, 14]}), Element::Point { entity: 0, index: 2 }),
        ("rectangle", json!({"corner": [-40, 0], "opposite": [-10, 20]}), Element::Center { lines: [0, 1, 2, 3] }),
    ];
    for (across, (command, params, center)) in [false, true].into_iter().flat_map(|on| shapes.clone().map(|s| (on, s))) {
        let mut s = session();
        let edge = if across {
            sketch_across(&mut s);
            left_edge(&s)
        } else {
            board(&mut s);
            top_left_edge(&s)
        };
        s.execute(command, &params).unwrap();
        let was = s.active_sketch().unwrap().clone();
        side_distance(&mut s, center, edge, 30.0).unwrap();
        // It moved over as it is, to 30 from the side.
        let holds = |s: &Session, x: f64| {
            let sk = s.active_sketch().unwrap();
            let by = |k: usize| points(&sk.entities[k])[0] - points(&was.entities[k])[0];
            for (k, w) in was.entities.iter().enumerate() {
                let moved = points(w).into_iter().zip(points(&sk.entities[k])).all(|(p, q)| (p + by(0)).distance(q) < 1e-5);
                assert!(moved, "{command} {across}: {:?}, was {w:?}", sk.entities[k]);
            }
            let at = sk.plane.to_world(shapecraft_doc::constraints::point_of(&sk.entities, center).unwrap());
            assert!((at.x - x).abs() < 1e-5, "{command} {across}: {at:?}");
        };
        holds(&s, -170.0);
        grow(&mut s);
        holds(&s, -220.0);
    }
}

/// An arc's joined line comes along when its center gets a distance to a side.
#[test]
fn a_line_joined_to_an_arc_stays_joined_when_its_center_moves() {
    let mut s = session();
    board(&mut s);
    s.execute("arc", &json!({"a": [-30, 10], "mid": [-22, 19], "b": [-11, 14]})).unwrap();
    s.execute("line", &json!({"a": [-11, 14], "b": [40, 14]})).unwrap();
    let edge = top_left_edge(&s);
    side_distance(&mut s, Element::Point { entity: 0, index: 2 }, edge, 30.0).unwrap();
    assert_joined(&s, [0, 1], [1, 0]);
}

#[test]
fn a_line_and_a_side_off_the_plane_go_parallel_at_a_distance() {
    let mut s = session();
    let sketch = sketch_across(&mut s);
    s.execute("line", &json!({"a": [-150, 12], "b": [-50, 12]})).unwrap();
    let (body, edge) = (s.doc.bodies[0].id, front_edge(&s, 20.0));
    let picks = [shapecraft_doc::Pick::SketchEntity { sketch, entity: 0 }, shapecraft_doc::Pick::Edge { body, edge }];
    s.execute("select", &json!({ "picks": picks })).unwrap();
    s.execute("constrain", &json!({"kind": "point_distance", "value": 5})).unwrap();
    let sk = s.active_sketch().unwrap();
    assert_eq!((sk.entities.len(), linked(&s)), (2, vec![1]));
    let count = |f: fn(&Constraint) -> bool| sk.constraints.iter().filter(|c| f(c)).count();
    assert_eq!((count(|c| matches!(c, Constraint::Parallel { .. })), distances(&s)), (1, 1));
    assert_uv(&s, 0, 0, -150.0, 15.0);
    assert_uv(&s, 0, 1, -50.0, 15.0);
    let ends = [end_uv(&s, 1, 0), end_uv(&s, 1, 1)];
    assert!(ends.iter().all(|p| p.y == 20.0 && p.x.abs() == 200.0), "{ends:?}");

    // On the board's top the edge itself holds the line.
    let mut s = session();
    let sketch = board(&mut s);
    let (a, b) = (uv(&s, -150.0, -60.0), uv(&s, -50.0, -60.0));
    s.execute("line", &json!({"a": a.to_array(), "b": b.to_array()})).unwrap();
    let (body, edge) = (s.doc.bodies[0].id, front_edge(&s, 20.0));
    let picks = [shapecraft_doc::Pick::SketchEntity { sketch, entity: 0 }, shapecraft_doc::Pick::Edge { body, edge }];
    s.execute("select", &json!({ "picks": picks })).unwrap();
    s.execute("constrain", &json!({"kind": "point_distance", "value": 5})).unwrap();
    assert_eq!((s.active_sketch().unwrap().entities.len(), linked(&s), links(&s)), (1, vec![], 1));
}

/// A circle beside the board's left side, on its top or across it, and the side's edge there.
fn circle_and_side(across: bool) -> (Session, u32) {
    let mut s = session();
    let edge = if across {
        circle_across(&mut s);
        left_edge(&s)
    } else {
        board(&mut s);
        let c = uv(&s, -100.0, 40.0);
        s.execute("circle", &json!({"center": c.to_array(), "radius": 8})).unwrap();
        top_left_edge(&s)
    };
    (s, edge)
}

#[test]
fn typing_a_distance_to_a_side_again_replaces_it() {
    for across in [false, true] {
        let (mut s, edge) = circle_and_side(across);
        let (body, sketch) = (s.doc.bodies[0].id, s.active_sketch.unwrap());
        side_distance(&mut s, center_of(0), edge, 30.0).unwrap();
        // By the picks, and by the elements the dimension has.
        let picks = [shapecraft_doc::Pick::Edge { body, edge }, shapecraft_doc::Pick::SketchPoint { sketch, entity: 0, index: 0 }];
        s.execute("select", &json!({ "picks": picks })).unwrap();
        s.execute("constrain", &json!({"kind": "point_distance", "value": 40})).unwrap();
        assert_eq!((distances(&s), links(&s)), (1, 1), "{across}");
        let kept =
            s.active_sketch().unwrap().constraints.iter().find(|c| matches!(c, Constraint::PointDistance { .. })).unwrap().elements();
        s.execute("constrain", &json!({"kind": "point_distance", "elements": kept, "value": 50})).unwrap();
        assert_eq!((distances(&s), links(&s)), (1, 1), "{across}");
        let x = |s: &Session| s.active_sketch().unwrap().plane.to_world(end_uv(s, 0, 0)).x;
        assert!((x(&s) + 150.0).abs() < 1e-5, "{across}: {}", x(&s));
        grow(&mut s);
        assert!((x(&s) + 200.0).abs() < 1e-5, "{across}: {}", x(&s));
        assert_eq!((distances(&s), links(&s)), (1, 1), "{across}");
    }
}

#[test]
fn a_removed_distance_to_a_side_stays_removed() {
    for (across, by_index) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut s, edge) = circle_and_side(across);
        side_distance(&mut s, center_of(0), edge, 30.0).unwrap();
        // (The side has moved since the step was made: the distance is found again all the same.)
        grow(&mut s);
        let cs = &s.active_sketch().unwrap().constraints;
        let index = cs.iter().position(|c| matches!(c, Constraint::PointDistance { .. })).unwrap();
        let elements = cs[index].elements();
        let params = if by_index { json!({"index": index}) } else { json!({"kind": "point_distance", "elements": elements}) };
        s.execute("delete_constraint", &params).unwrap();
        assert_eq!(distances(&s), 0);
        edit_first_step(&mut s, json!({"length": 440}));
        assert_eq!((distances(&s), linked(&s).len()), (0, usize::from(across)), "{across} {by_index}");
    }
}

#[test]
fn a_distance_to_a_side_off_the_plane_follows_it() {
    let mut s = session();
    circle_across(&mut s);
    let edge = left_edge(&s);
    side_distance(&mut s, center_of(0), edge, 30.0).unwrap();
    assert_uv(&s, 0, 0, -170.0, 10.0);
    grow(&mut s);
    assert_uv(&s, 0, 0, -220.0, 10.0);
    assert_eq!(linked(&s), [1]);
    assert!([0, 1].iter().all(|i| (end_uv(&s, 1, *i).x + 250.0).abs() < 1e-9));
}

#[test]
fn a_distance_keeps_to_the_edge_that_was_picked() {
    for reopened in [false, true] {
        let mut s = session();
        circle_across(&mut s);
        if reopened {
            // A later step gives the body's edges other numbers.
            let corner = edges_where(&s, 0, |p| p[0] > 199.0 && p[1] > 99.0);
            s.execute("exit_sketching", &json!({})).unwrap();
            let before = front_edge(&s, 20.0);
            s.execute("fillet", &json!({"body": s.doc.bodies[0].id.0, "edges": corner, "radius": 5})).unwrap();
            assert_ne!(front_edge(&s, 20.0), before, "the numbers are the same: this tests nothing");
            reopen(&mut s);
            assert!(s.editing_past());
        }
        let edge = front_edge(&s, 20.0);
        side_distance(&mut s, center_of(0), edge, 5.0).unwrap();
        assert_uv(&s, 0, 0, -100.0, 15.0);
        edit_first_step(&mut s, json!({"height": 30}));
        assert_uv(&s, 0, 0, -100.0, 25.0);
        assert_eq!(linked(&s), [1]);
    }
}

#[test]
fn a_side_is_linked_once() {
    let mut s = session();
    circle_across(&mut s);
    s.execute("circle", &json!({"center": [50, 10], "radius": 3})).unwrap();
    let edge = left_edge(&s);
    let before = s.active_sketch().unwrap().clone();
    side_distance(&mut s, center_of(0), edge, 30.0).unwrap();
    s.execute("undo", &json!({})).unwrap();
    let now = s.active_sketch().unwrap();
    assert_eq!((&now.entities, &now.constraints), (&before.entities, &before.constraints));
    side_distance(&mut s, center_of(0), edge, 30.0).unwrap();
    side_distance(&mut s, center_of(1), edge, 60.0).unwrap();
    assert_eq!((linked(&s), s.active_sketch().unwrap().entities.len(), distances(&s)), (vec![2], 3, 2));
    grow(&mut s);
    assert_eq!((linked(&s), s.active_sketch().unwrap().entities.len(), distances(&s)), (vec![2], 3, 2));
    assert_uv(&s, 0, 0, -220.0, 10.0);
    assert_uv(&s, 1, 0, -190.0, 10.0);
}

#[test]
fn a_distance_that_cannot_be_added_leaves_no_line() {
    let mut s = session();
    circle_across(&mut s);
    s.execute("constrain", &json!({"kind": "lock", "entities": [0]})).unwrap();
    let was = s.active_sketch().unwrap().clone();
    let edge = left_edge(&s);
    let err = side_distance(&mut s, center_of(0), edge, 30.0).unwrap_err().to_string();
    assert!(err.contains("conflicts"), "{err}");
    let now = s.active_sketch().unwrap();
    assert_eq!((&now.entities, &now.constraints), (&was.entities, &was.constraints));
}

#[test]
fn a_linked_line_stays_without_its_distance() {
    let mut s = session();
    circle_across(&mut s);
    let edge = left_edge(&s);
    side_distance(&mut s, center_of(0), edge, 30.0).unwrap();
    delete(&mut s, |c| matches!(c, Constraint::PointDistance { .. }));
    rebuild_unchanged(&mut s);
    assert_eq!((linked(&s), distances(&s)), (vec![1], 0));
    grow(&mut s);
    assert!((end_uv(&s, 1, 0).x + 250.0).abs() < 1e-9);

    // Deleted itself, it takes its distances with it.
    let mut s = session();
    circle_across(&mut s);
    let edge = left_edge(&s);
    side_distance(&mut s, center_of(0), edge, 30.0).unwrap();
    delete_curve(&mut s, 1);
    for _ in 0..2 {
        let sk = s.active_sketch().unwrap();
        assert_eq!((sk.entities.len(), sk.constraints.len()), (1, 0), "{:?}", sk.constraints);
        rebuild_unchanged(&mut s);
    }
}

#[test]
fn a_linked_line_of_a_removed_side_becomes_a_plain_line() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    let edge = front_edge(&s, 20.0);
    s.execute("fillet", &json!({"body": s.doc.bodies[0].id.0, "edges": [edge], "radius": 5})).unwrap();
    s.execute("suppress_step", &json!({"step": 1, "suppressed": true})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
    s.execute("circle", &json!({"center": [-100, 10], "radius": 3})).unwrap();
    s.execute("line", &json!({"a": [-50, 11], "b": [50, 11]})).unwrap();
    let edge = front_edge(&s, 20.0);
    side_distance(&mut s, center_of(0), edge, 5.0).unwrap();
    side_distance(&mut s, Element::Segment { entity: 1, index: 0 }, edge, 8.0).unwrap();
    s.execute("line", &json!({"a": [-20, 5], "b": [30, 8]})).unwrap();
    assert_eq!((linked(&s), links(&s)), (vec![2], 1));
    let was = s.active_sketch().unwrap().clone();

    turn_step_1(&mut s, true);
    assert_eq!(links(&s), 0);
    assert_same_curves(&s, &was);
    delete_curve(&mut s, 3);
    turn_step_1(&mut s, false);
    assert_eq!((linked(&s), links(&s), distances(&s)), (vec![2], 1, 2));
    let rest = shapecraft_doc::Sketch { entities: was.entities[..3].to_vec(), ..was };
    assert_same_curves(&s, &rest);
}

#[test]
fn a_distance_that_no_longer_fits_keeps_the_linked_line() {
    let mut s = session();
    circle_across(&mut s);
    let (top, bottom) = (front_edge(&s, 20.0), front_edge(&s, 0.0));
    side_distance(&mut s, center_of(0), top, 5.0).unwrap();
    side_distance(&mut s, center_of(0), bottom, 15.0).unwrap();
    s.execute("circle", &json!({"center": [60, 10], "radius": 4})).unwrap();
    s.execute("constrain", &json!({"kind": "radius", "entities": [3], "value": 4})).unwrap();
    let set_height = |s: &mut Session, height: f64| {
        s.execute("exit_sketching", &json!({})).unwrap();
        s.execute("edit_step", &json!({"step": 0, "params": {"height": height}})).unwrap();
        let error = s.doc.history[1].error.clone();
        reopen(s);
        error
    };
    let error = set_height(&mut s, 30.0).unwrap();
    assert!(error.contains("conflicts with the sketch's other constraints"), "{error}");
    let sk = s.active_sketch().unwrap();
    assert_eq!((sk.entities.len(), linked(&s), distances(&s)), (4, vec![1, 2], 1));
    assert_uv(&s, 0, 0, -100.0, 25.0);
    assert!(matches!(sk.entities[3], SketchEntity::Circle { radius, .. } if radius == 4.0), "{:?}", sk.entities);
    assert_uv(&s, 3, 0, 60.0, 10.0);
    assert_eq!(set_height(&mut s, 20.0), None);
    assert_eq!((linked(&s), distances(&s)), (vec![1, 2], 2));
}

#[test]
fn a_linked_line_refuses_to_be_moved() {
    let mut s = session();
    let sketch = sketch_across(&mut s);
    s.execute("circle", &json!({"center": [-100, 10], "radius": 3})).unwrap();
    let edge = left_edge(&s);
    side_distance(&mut s, center_of(0), edge, 30.0).unwrap();
    let ends = [end_uv(&s, 1, 0), end_uv(&s, 1, 1)];
    // A line joined to its second end.
    s.execute("line", &json!({"a": ends[1].to_array(), "b": [-120, 60], "hold": true})).unwrap();
    let stays = |s: &Session| (0..2).for_each(|i| assert_uv(s, 1, i, ends[i].x, ends[i].y));
    let line = |a: DVec2, b: DVec2| json!({"type": "line", "a": a.to_array(), "b": b.to_array()});
    let by = DVec2::new(7.0, 9.0);
    s.execute("set_entity", &json!({"sketch": sketch.0, "entity": 1, "value": line(ends[0] + by, ends[1] + by)})).unwrap();
    stays(&s);
    assert_uv(&s, 0, 0, -170.0, 10.0);
    assert!(s.execute("constrain", &json!({"kind": "distance", "entities": [1], "value": 50})).is_err());
    stays(&s);
    // The corner dragged, as a drag sends it: both lines' ends.
    let far = end_uv(&s, 2, 1);
    let both = json!([[1, line(ends[0], ends[1] + by)], [2, line(ends[1] + by, far)]]);
    s.execute("set_entity", &json!({"sketch": sketch.0, "entities": both})).unwrap();
    stays(&s);
    assert_joined(&s, [1, 1], [2, 0]);
    s.execute("disconnect", &json!({"entities": [1]})).unwrap();
    s.execute("set_entity", &json!({"sketch": sketch.0, "entity": 1, "value": line(ends[0] + by, ends[1] + by)})).unwrap();
    assert_uv(&s, 1, 0, ends[0].x + by.x, ends[0].y + by.y);
}

/// The linked line `k`, by its ends from left to right.
fn span(s: &Session, k: usize) -> [DVec2; 2] {
    let (a, b) = (end_uv(s, k, 0), end_uv(s, k, 1));
    if a.x <= b.x { [a, b] } else { [b, a] }
}

/// A cylinder 20 wide and 20 high, after `cut`, with a sketch on a plane through its axis turned by `angle` degrees, a
/// circle there and a distance of 5 to the cylinder's top rim.
fn rim_from_the_side(angle: f64, cut: impl Fn(&mut Session)) -> Session {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 20, "height": 20})).unwrap();
    cut(&mut s);
    let (sin, cos) = angle.to_radians().sin_cos();
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [sin, -cos, 0]})).unwrap();
    s.execute("circle", &json!({"center": [2, 10], "radius": 3})).unwrap();
    // (Cut, it can be in two: the part at the left.)
    let mesh = &s.doc.bodies[0].mesh;
    let at_left = |line: &[[f32; 3]]| line.iter().all(|p| (p[2] - 20.0).abs() < 1e-3) && line.iter().any(|p| p[0] < -9.9);
    let rim = mesh.edges.iter().zip(&mesh.edge_ids).find(|(line, _)| at_left(line)).map(|(_, e)| *e).unwrap();
    side_distance(&mut s, center_of(0), rim, 5.0).unwrap();
    assert_uv(&s, 0, 0, 2.0, 15.0);
    s
}

#[test]
fn a_cylinders_rim_seen_from_the_side_is_a_side() {
    for angle in [0.0, 17.0] {
        let mut s = rim_from_the_side(angle, |_| {});
        let [a, b] = span(&s, 1);
        assert!((a.distance(b) - 20.0).abs() < 1e-9 && (a.y - 20.0).abs() < 1e-9 && (a + b).x.abs() < 1e-9, "{a:?} {b:?}");
        edit_first_step(&mut s, json!({"diameter": 30, "height": 40}));
        let [a, b] = span(&s, 1);
        assert!((a.distance(b) - 30.0).abs() < 1e-9 && (a.y - 40.0).abs() < 1e-9, "{a:?} {b:?}");
        assert_uv(&s, 0, 0, 2.0, 35.0);
    }
}

#[test]
fn a_notched_rim_shows_as_wide_as_it_is() {
    // (Center and size of what is cut out of the right of it, and where the rim then ends there.)
    for (at, width, right) in [([10, 0, 10], 20, 7.0), ([10, 4, 10], 6, 10.0)] {
        let s = rim_from_the_side(0.0, |s| {
            let cut = json!({"kind": "box", "at": at, "length": 6, "width": width, "height": 20, "result": "subtract"});
            s.execute("primitive", &cut).unwrap();
        });
        let [a, b] = span(&s, 1);
        assert!(a.distance(DVec2::new(-10.0, 20.0)) < 1e-6 && b.distance(DVec2::new(right, 20.0)) < 1e-6, "{a:?} {b:?}");
    }
}

#[test]
fn a_round_or_end_on_edge_takes_no_distance() {
    let mut s = session();
    circle_beside_hole(&mut s);
    let rim = hole_rim(&s);
    let refused = |s: &mut Session, edge: u32| {
        let was = s.active_sketch().unwrap().clone();
        let (body, sketch) = (s.doc.bodies[0].id, s.active_sketch.unwrap());
        let picks = [shapecraft_doc::Pick::SketchPoint { sketch, entity: 0, index: 0 }, shapecraft_doc::Pick::Edge { body, edge }];
        s.execute("select", &json!({ "picks": picks })).unwrap();
        for err in [s.execute("constrain", &json!({"kind": "point_distance", "value": 5})), side_distance(s, center_of(0), edge, 5.0)] {
            let err = err.unwrap_err().to_string();
            assert!(err.contains("pick a straight body edge"), "{err}");
        }
        assert_same(s, &was);
    };
    refused(&mut s, rim);
    // The left edge of the board's top runs straight at the plane across it.
    let mut s = session();
    circle_across(&mut s);
    let edge = top_left_edge(&s);
    refused(&mut s, edge);
}

/// What a sketch keeps by curve number stays when a side's line comes in while the curves move.
#[test]
fn a_rectangle_keeps_its_start_and_a_pattern_its_copies_when_a_side_comes_in() {
    let mut s = session();
    let sketch = sketch_across(&mut s);
    s.execute("rectangle", &json!({"center": [-100, 10], "size": [10, 6]})).unwrap();
    s.selection = (0..4).map(|entity| shapecraft_doc::Pick::SketchEntity { sketch, entity }).collect();
    s.execute("pattern", &json!({"direction": [1, 0, 0], "spacing": 30, "count": 3})).unwrap();
    let was = s.active_sketch().unwrap().clone();
    assert_eq!((was.starts.len(), was.patterns.len()), (1, 1));
    let edge = left_edge(&s);
    side_distance(&mut s, Element::Center { lines: [0, 1, 2, 3] }, edge, 30.0).unwrap();
    let now = s.active_sketch().unwrap();
    assert_eq!((&now.starts, now.patterns.len()), (&was.starts, 1));
    let from = |k: usize| points(&now.entities[k])[0] - points(&was.entities[k])[0];
    assert!((0..was.entities.len()).all(|k| from(k).distance(DVec2::new(-70.0, 0.0)) < 1e-5), "{:?}", now.entities);
}

/// The file version a project gets, from its saved file.
fn file_version(s: &mut Session, name: &str) -> u64 {
    let dir = std::env::temp_dir().join(format!("shapecraft-links-version-{name}-{}", std::process::id()));
    s.execute("save", &json!({"path": dir.to_string_lossy()})).unwrap();
    let file = std::fs::read_to_string(dir.join("project.json")).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    serde_json::from_str::<serde_json::Value>(&file).unwrap()["version"].as_u64().unwrap()
}

/// The steps say so too, when the sketch holds nothing of it any more.
#[test]
fn a_step_with_a_side_needs_file_version_9() {
    let (mut s, edge) = circle_and_side(false);
    assert!(file_version(&mut s, "none") < 9);
    side_distance(&mut s, center_of(0), edge, 30.0).unwrap();
    assert_eq!(last_logged(&s)["holds"][1]["edge"], edge);
    delete_curve(&mut s, 0);
    assert!(s.active_sketch().unwrap().constraints.is_empty());
    assert_eq!(file_version(&mut s, "on"), 9);

    let mut s = session();
    sketch_across(&mut s);
    s.execute("line", &json!({"a": [-150, 12], "b": [-50, 12]})).unwrap();
    let edge = front_edge(&s, 20.0);
    side_distance(&mut s, Element::Segment { entity: 0, index: 0 }, edge, 5.0).unwrap();
    let logged = last_logged(&s);
    assert_eq!((&logged["line"], &logged["holds"][0]["kind"], &logged["holds"][1]["edge"]), (&json!(1), &json!("segment"), &json!(edge)));
    delete_curve(&mut s, 1);
    assert!(s.active_sketch().unwrap().constraints.is_empty());
    assert_eq!(file_version(&mut s, "off"), 9);
}

/// A linked line runs the way it was recorded, whichever way its edge comes back: what is joined to an end stays there.
#[test]
fn a_linked_line_keeps_its_direction() {
    let mut s = session();
    circle_across(&mut s);
    let edge = left_edge(&s);
    side_distance(&mut s, center_of(0), edge, 30.0).unwrap();
    let ends = [end_uv(&s, 1, 0), end_uv(&s, 1, 1)];
    // As if the edge had run the other way when the step was made.
    let holds = &mut s.doc.history.last_mut().unwrap().entries.last_mut().unwrap().params["holds"][1];
    let Element::BodyEdge { body, edge, .. } = serde_json::from_value(holds.clone()).unwrap() else { panic!("{holds}") };
    let shape = EdgeShape::of(&SketchEntity::Line { a: ends[1], b: ends[0] }).unwrap();
    *holds = json!(Element::BodyEdge { body, edge, shape });
    rebuild_unchanged(&mut s);
    assert_eq!(linked(&s), [1]);
    assert_uv(&s, 1, 0, ends[1].x, ends[1].y);
    assert_uv(&s, 1, 1, ends[0].x, ends[0].y);
}

/// A board with a notch in its front top edge, and across it a sketch with a circle 5 from one half of that edge (its
/// line is number 2) and another 6 from the other half (number 3).
fn a_distance_to_each_half() -> Session {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    let notch = json!({"kind": "box", "at": [120, -100, 10], "length": 20, "width": 20, "height": 40, "result": "subtract"});
    s.execute("primitive", &notch).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
    s.execute("circle", &json!({"center": [-100, 10], "radius": 3})).unwrap();
    s.execute("circle", &json!({"center": [170, 10], "radius": 3})).unwrap();
    let mesh = &s.doc.bodies[0].mesh;
    let on_top = |p: &[f32; 3]| (p[1] + 100.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3;
    let halves: Vec<u32> = [-200.0, 200.0]
        .iter()
        .map(|x| {
            let reaches = |line: &[[f32; 3]]| line.iter().all(on_top) && line.iter().any(|p| (p[0] - x).abs() < 1e-3);
            mesh.edges.iter().zip(&mesh.edge_ids).find(|(line, _)| reaches(line)).map(|(_, e)| *e).unwrap()
        })
        .collect();
    assert_ne!(halves[0], halves[1]);
    side_distance(&mut s, center_of(0), halves[0], 5.0).unwrap();
    side_distance(&mut s, center_of(1), halves[1], 6.0).unwrap();
    s
}

/// Two edges that a change makes one again leave two lines on it: every curve keeps its number.
#[test]
fn sides_that_become_one_keep_their_own_lines() {
    let mut s = a_distance_to_each_half();
    s.execute("circle", &json!({"center": [30, 3], "radius": 2})).unwrap();
    s.execute("circle", &json!({"center": [70, 3], "radius": 2})).unwrap();
    s.execute("constrain", &json!({"kind": "radius", "entities": [4], "value": 4})).unwrap();
    let was = s.active_sketch().unwrap().clone();
    assert_eq!((was.entities.len(), linked(&s)), (6, vec![2, 3]));
    for x in [-190, -150, -90, -60, 0, 40, 90, 150, 180, 195] {
        s.execute("exit_sketching", &json!({})).unwrap();
        s.execute("edit_step", &json!({"step": 1, "params": {"at": [x, -100, 10]}})).unwrap();
        no_errors(&s);
        reopen(&mut s);
        let sk = s.active_sketch().unwrap();
        assert_eq!(sk.entities.len(), 6, "notch at {x}: {:?}", sk.entities);
        for k in [0, 1, 4, 5] {
            assert_eq!(sk.entities[k], was.entities[k], "notch at {x}, circle {k}");
        }
        assert!([2, 3].iter().all(|k: &usize| matches!(sk.entities[*k], SketchEntity::Line { .. })), "notch at {x}: {:?}", sk.entities);
    }
}

/// A circle 5 from the board's top and 15 from its bottom, 20 apart, in a sketch across it.
fn between_top_and_bottom() -> Session {
    let mut s = session();
    circle_across(&mut s);
    let (top, bottom) = (front_edge(&s, 20.0), front_edge(&s, 0.0));
    side_distance(&mut s, center_of(0), top, 5.0).unwrap();
    side_distance(&mut s, center_of(0), bottom, 15.0).unwrap();
    s
}

/// Leaves the sketch and makes the board this high. The sketch step stays in the model.
fn set_height(s: &mut Session, height: f64) {
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 0, "params": {"height": height}})).unwrap();
}

fn conflict(s: &Session) -> bool {
    let step = s.all_steps().into_iter().find(|h| h.kind == "sketch").unwrap();
    step.error.is_some_and(|e| e.contains("conflicts"))
}

#[test]
fn a_distance_left_out_is_reported_until_it_fits() {
    let mut s = between_top_and_bottom();
    set_height(&mut s, 30.0);
    assert!(conflict(&s));
    reopen(&mut s);
    s.execute("circle", &json!({"center": [60, 10], "radius": 4})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    assert!(conflict(&s));
    s.execute("primitive", &json!({"kind": "box", "at": [0, 400, 0], "length": 50, "width": 50, "height": 20})).unwrap();
    s.execute("edit_step", &json!({"step": 2, "params": {"height": 25}})).unwrap();
    assert!(conflict(&s));
    s.execute("edit_step", &json!({"step": 0, "params": {"height": 20}})).unwrap();
    no_errors(&s);
}

#[test]
fn a_distance_typed_anew_settles_the_one_left_out() {
    for (later_step, by_elements) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut s = between_top_and_bottom();
        if later_step {
            s.execute("exit_sketching", &json!({})).unwrap();
            s.execute("primitive", &json!({"kind": "box", "at": [0, 400, 0], "length": 50, "width": 50, "height": 20})).unwrap();
            reopen(&mut s);
        }
        set_height(&mut s, 30.0);
        assert!(conflict(&s));
        reopen(&mut s);
        if by_elements {
            let elements = [center_of(0), Element::Segment { entity: 2, index: 0 }];
            s.execute("constrain", &json!({"kind": "point_distance", "elements": elements, "value": 25})).unwrap();
        } else {
            let bottom = front_edge(&s, 0.0);
            side_distance(&mut s, center_of(0), bottom, 25.0).unwrap();
        }
        assert_eq!((linked(&s), distances(&s)), (vec![1, 2], 2));
        s.execute("exit_sketching", &json!({})).unwrap();
        no_errors(&s);
        s.replayed = Default::default();
        s.execute("edit_step", &json!({"step": 0, "params": {"length": 420}})).unwrap();
        no_errors(&s);
    }
}

/// Deleted, or its circle deleted, there is nothing left to report.
#[test]
fn a_deleted_distance_is_not_reported() {
    for ways in 0..3 {
        let mut s = between_top_and_bottom();
        s.execute("circle", &json!({"center": [60, 10], "radius": 4})).unwrap();
        let bottom = Element::Segment { entity: 2, index: 0 };
        match ways {
            0 => delete(&mut s, |c| matches!(c, Constraint::PointDistance { b, .. } if *b == bottom)),
            1 => {
                let gone = json!({"kind": "point_distance", "elements": [center_of(0), bottom]});
                s.execute("delete_constraint", &gone).unwrap();
            }
            _ => delete_curve(&mut s, 0),
        }
        set_height(&mut s, 30.0);
        no_errors(&s);
        // Left out first and deleted after that.
        if ways == 2 {
            let mut s = between_top_and_bottom();
            set_height(&mut s, 30.0);
            reopen(&mut s);
            delete_curve(&mut s, 0);
            s.execute("exit_sketching", &json!({})).unwrap();
            no_errors(&s);
        }
    }
}

/// Typed to the line itself, not to the side it's on.
#[test]
fn a_distance_typed_to_a_linked_line_never_costs_its_link() {
    let mut s = between_top_and_bottom();
    let bottom = Element::Segment { entity: 2, index: 0 };
    delete(&mut s, |c| matches!(c, Constraint::PointDistance { b, .. } if *b == bottom));
    s.execute("constrain", &json!({"kind": "point_distance", "elements": [center_of(0), bottom], "value": 15})).unwrap();
    set_height(&mut s, 30.0);
    assert!(conflict(&s));
    reopen(&mut s);
    assert_eq!((linked(&s), distances(&s)), (vec![1, 2], 1));
}

#[test]
fn a_sketch_with_a_distance_left_out_is_in_the_model() {
    let mut s = between_top_and_bottom();
    let (sketch, board) = (s.active_sketch.unwrap(), s.doc.bodies[0].id);
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("extrude", &json!({"sketch": sketch.0, "region": 0, "distance": 300, "result": "new"})).unwrap();
    s.execute("edit_step", &json!({"step": 0, "params": {"height": 30}})).unwrap();
    assert!(conflict(&s));
    let made = s.doc.bodies.iter().map(|b| b.id).find(|id| *id != board).unwrap();
    let related = s.related_steps(&[made], &[]);
    assert_eq!(related, Some(vec![false, true, true]));
    s.replayed = Default::default();
    assert_eq!(s.related_steps(&[made], &[]), related);
    // A command on its curves joins its step, also while it's closed.
    s.selection = vec![shapecraft_doc::Pick::SketchEntity { sketch, entity: 0 }];
    let steps = s.all_steps().len();
    s.execute("translate", &json!({"by": [10, 0, 0]})).unwrap();
    assert_eq!(s.all_steps().len(), steps, "{:?}", s.all_steps().iter().map(|h| &h.label).collect::<Vec<_>>());
}

/// Picked by the edge, a distance typed anew runs to the line it already had, not to another one on that edge.
#[test]
fn a_distance_typed_anew_by_the_edge_keeps_its_line() {
    let mut s = a_distance_to_each_half();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 1, "params": {"at": [-90, -100, 10]}})).unwrap();
    reopen(&mut s);
    let sides: Vec<u32> = s
        .active_sketch()
        .unwrap()
        .constraints
        .iter()
        .filter_map(|c| match *c {
            Constraint::Projected { b: Element::BodyEdge { edge, .. }, .. } => Some(edge),
            _ => None,
        })
        .collect();
    assert_eq!((sides.len(), sides[0]), (2, sides[1]));
    side_distance(&mut s, center_of(1), sides[0], 8.0).unwrap();
    side_distance(&mut s, center_of(0), sides[0], 7.0).unwrap();
    assert_uv(&s, 0, 0, -100.0, 13.0);
    assert_uv(&s, 1, 0, 170.0, 12.0);
    assert_eq!((linked(&s), distances(&s)), (vec![2, 3], 2));
    s.execute("exit_sketching", &json!({})).unwrap();
    no_errors(&s);
}

/// `lines` drawn before a circle, whose distance to the board's bottom is then left out: `change` renumbers the circle.
fn settled_after(lines: &[[[f64; 2]; 2]], change: impl Fn(&mut Session), circle: u32) {
    let mut s = session();
    sketch_across(&mut s);
    for [a, b] in lines {
        s.execute("line", &json!({"a": a, "b": b})).unwrap();
    }
    let n = lines.len() as u32;
    s.execute("circle", &json!({"center": [-100, 10], "radius": 3})).unwrap();
    let (top, bottom) = (front_edge(&s, 20.0), front_edge(&s, 0.0));
    side_distance(&mut s, center_of(n), top, 5.0).unwrap();
    side_distance(&mut s, center_of(n), bottom, 15.0).unwrap();
    set_height(&mut s, 30.0);
    assert!(conflict(&s));
    reopen(&mut s);
    change(&mut s);
    s.execute("exit_sketching", &json!({})).unwrap();
    assert!(conflict(&s), "still left out");
    reopen(&mut s);
    assert!(matches!(s.active_sketch().unwrap().entities[circle as usize], SketchEntity::Circle { .. }));
    let bottom = front_edge(&s, 0.0);
    side_distance(&mut s, center_of(circle), bottom, 25.0).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    no_errors(&s);
    s.execute("edit_step", &json!({"step": 0, "params": {"length": 420}})).unwrap();
    no_errors(&s);
}

#[test]
fn a_distance_left_out_settles_after_a_whole_line_is_trimmed() {
    settled_after(&[[[100.0, 3.0], [180.0, 3.0]]], |s| drop(s.execute("trim", &json!({"entity": 0, "at": [140, 3]})).unwrap()), 0);
}

#[test]
fn a_distance_left_out_settles_after_a_line_is_split() {
    let lines = [[[100.0, 3.0], [180.0, 3.0]], [[130.0, 1.0], [130.0, 6.0]], [[150.0, 1.0], [150.0, 6.0]]];
    settled_after(&lines, |s| drop(s.execute("trim", &json!({"entity": 0, "at": [140, 3]})).unwrap()), 4);
}

/// A trimmed circle is an arc: its distance is still left out, and typed anew to the arc's center it's settled.
#[test]
fn a_distance_left_out_stays_with_a_trimmed_circle() {
    let mut s = between_top_and_bottom();
    set_height(&mut s, 30.0);
    reopen(&mut s);
    s.execute("line", &json!({"a": [-110, 26], "b": [-90, 26]})).unwrap();
    s.execute("trim", &json!({"entity": 0, "at": [-100, 28]})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    assert!(conflict(&s));
    reopen(&mut s);
    assert!(matches!(s.active_sketch().unwrap().entities[0], SketchEntity::Arc { .. }));
    let bottom = front_edge(&s, 0.0);
    side_distance(&mut s, Element::Point { entity: 0, index: 2 }, bottom, 25.0).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    no_errors(&s);
}

/// Types an angle between line `entity` and an edge of the first body.
fn side_angle(s: &mut Session, entity: u32, edge: u32, value: f64) -> crate::Result<crate::Outcome> {
    let side = Element::BodyEdge { body: s.doc.bodies[0].id, edge, shape: EdgeShape::Line([0, 0, 1, 1]) };
    s.execute("constrain", &json!({"kind": "angle", "elements": [Element::Segment { entity, index: 0 }, side], "value": value}))
}

/// The values of the open sketch's angles.
fn angles(s: &Session) -> Vec<f64> {
    let angle = |c: &Constraint| if let Constraint::Angle { value, .. } = c { Some(*value) } else { None };
    s.active_sketch().unwrap().constraints.iter().filter_map(angle).collect()
}

/// The direction of line `k` from its first end to its second, in degrees and in the sketch.
fn heading(s: &Session, k: usize) -> f64 {
    (end_uv(s, k, 1) - end_uv(s, k, 0)).to_angle().to_degrees()
}

fn assert_heading(s: &Session, k: usize, degrees: f64) {
    assert!((heading(s, k) - degrees).abs() < 1e-5, "line {k} runs at {}, not {degrees}", heading(s, k));
}

/// A line at 20 degrees to the board's front edge, on its top or across it, and that edge.
fn line_and_side(across: bool) -> (Session, u32) {
    let mut s = session();
    // (Away from the edge: across the board it's above the line.)
    let (from, angle) = if across {
        sketch_across(&mut s);
        (DVec2::new(-100.0, 15.0), -20f64)
    } else {
        board(&mut s);
        (uv(&s, -100.0, -60.0), 20f64)
    };
    let to = from + DVec2::from_angle(angle.to_radians()) * 30.0;
    s.execute("line", &json!({"a": from.to_array(), "b": to.to_array()})).unwrap();
    let edge = front_edge(&s, 20.0);
    (s, edge)
}

#[test]
fn a_line_turns_about_its_middle_to_an_angle_with_a_side() {
    let mut s = session();
    board(&mut s);
    // 20 degrees from the front side, and clear of it.
    let far = DVec2::new(-100.0, -90.0) + DVec2::from_angle(20f64.to_radians()) * 80.0;
    draw(&mut s, [-100.0, -90.0], far.to_array());
    let (body, sketch) = (s.doc.bodies[0].id, s.active_sketch.unwrap());
    let front = edges_where(&s, 0, |p| (p[1] + 100.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3)[0];
    let picks = [shapecraft_doc::Pick::SketchEntity { sketch, entity: 0 }, shapecraft_doc::Pick::Edge { body, edge: front }];
    s.execute("select", &json!({ "picks": picks })).unwrap();
    s.execute("constrain", &json!({"kind": "angle", "value": 30})).unwrap();
    let middle = DVec2::new(-100.0, -90.0).midpoint(far);
    let half = DVec2::from_angle(30f64.to_radians()) * 40.0;
    assert_end(&s, 0, 0, middle.x - half.x, middle.y - half.y);
    assert_end(&s, 0, 1, middle.x + half.x, middle.y + half.y);
    assert_eq!(links(&s), 1);
}

#[test]
fn a_line_from_a_corner_turns_about_it() {
    let mut s = session();
    board(&mut s);
    let (a, b) = (uv(&s, -200.0, -100.0), uv(&s, -120.0, -60.0));
    s.execute("line", &json!({"a": a.to_array(), "b": b.to_array()})).unwrap();
    let edge = front_edge(&s, 20.0);
    side_angle(&mut s, 0, edge, 40.0).unwrap();
    let to = DVec2::from_angle(40f64.to_radians()) * 80f64.hypot(40.0);
    assert_end(&s, 0, 0, -200.0, -100.0);
    assert_end(&s, 0, 1, -200.0 + to.x, -100.0 + to.y);
}

#[test]
fn a_line_linked_at_one_end_turns_about_that_end() {
    // (Drawn from the corner, and to it.)
    for held in [0, 1] {
        let mut s = session();
        board(&mut s);
        let mut ends = [[-200.0, 100.0], [-120.0, 40.0]];
        ends.rotate_left(held);
        draw(&mut s, ends[0], ends[1]);
        assert_eq!(links(&s), 1);
        let edge = front_edge(&s, 20.0);
        side_angle(&mut s, 0, edge, 50.0).unwrap();
        let to = DVec2::from_angle(-50f64.to_radians()) * 100.0;
        assert_eq!(end(&s, 0, held), DVec2::new(-200.0, 100.0));
        assert_end(&s, 0, 1 - held, -200.0 + to.x, 100.0 + to.y);
        s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 100})).unwrap();
        let sk = s.active_sketch().unwrap();
        assert_eq!(fully_defined(&sk.entities, &sk.constraints), [true]);
        let was = sk.clone();
        rebuild_unchanged(&mut s);
        assert_same(&s, &was);
        grow(&mut s);
        assert_end(&s, 0, held, -250.0, 100.0);
        assert_end(&s, 0, 1 - held, -250.0 + to.x, 100.0 + to.y);
    }
}

#[test]
fn an_angle_off_the_plane_uses_a_linked_line() {
    let (mut s, edge) = line_and_side(true);
    let (body, sketch) = (s.doc.bodies[0].id, s.active_sketch.unwrap());
    let middle = end_uv(&s, 0, 0).midpoint(end_uv(&s, 0, 1));
    let picks = [shapecraft_doc::Pick::Edge { body, edge }, shapecraft_doc::Pick::SketchEntity { sketch, entity: 0 }];
    s.execute("select", &json!({ "picks": picks })).unwrap();
    s.execute("constrain", &json!({"kind": "angle", "value": 30})).unwrap();
    assert_eq!((s.active_sketch().unwrap().entities.len(), linked(&s), links(&s), angles(&s)), (2, vec![1], 1, vec![30.0]));
    assert_heading(&s, 0, -30.0);
    assert!(middle.distance(end_uv(&s, 0, 0).midpoint(end_uv(&s, 0, 1))) < 1e-6);
    delete(&mut s, |c| matches!(c, Constraint::Angle { .. }));
    rebuild_unchanged(&mut s);
    assert_eq!((linked(&s), angles(&s)), (vec![1], vec![]));

    side_angle(&mut s, 0, edge, 40.0).unwrap();
    assert_eq!((s.active_sketch().unwrap().entities.len(), linked(&s)), (2, vec![1]));
    delete_curve(&mut s, 0);
    rebuild_unchanged(&mut s);
    assert_eq!((s.active_sketch().unwrap().entities.len(), linked(&s), angles(&s)), (1, vec![0], vec![]));

    let (mut s, edge) = line_and_side(false);
    side_angle(&mut s, 0, edge, 30.0).unwrap();
    assert_eq!((s.active_sketch().unwrap().entities.len(), linked(&s), links(&s)), (1, vec![], 1));
}

#[test]
fn changing_the_line_takes_the_new_angle() {
    for across in [false, true] {
        let (mut s, edge) = line_and_side(across);
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        let a = end_uv(&s, 0, 0);
        let b = a + DVec2::from_angle(45f64.to_radians()) * 20.0;
        let line = json!({"type": "line", "a": a.to_array(), "b": b.to_array()});
        s.execute("set_entity", &json!({"sketch": s.active_sketch.unwrap().0, "entity": 0, "value": line})).unwrap();
        let took = |s: &Session| {
            assert!(matches!(angles(s)[..], [v] if (v - 45.0).abs() < 1e-6), "{across}: {:?}", angles(s));
            assert_heading(s, 0, 45.0);
        };
        took(&s);
        // Also once the side's shape is another.
        grow(&mut s);
        took(&s);
        assert_eq!(links(&s), 1);
    }
}

#[test]
fn the_linked_line_never_turns() {
    let sides = |a, b| [a, b].map(|entity| Element::Segment { entity, index: 0 });
    for (order, by_elements) in [([0, 1], false), ([1, 0], false), ([0, 1], true), ([1, 0], true)] {
        let (mut s, edge) = line_and_side(true);
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        delete(&mut s, |c| matches!(c, Constraint::Angle { .. }));
        let side = [end_uv(&s, 1, 0), end_uv(&s, 1, 1)];
        let mut params = json!({"kind": "angle", "value": 40});
        if by_elements {
            params["elements"] = json!(sides(order[0], order[1]));
        } else {
            params["entities"] = json!(order);
        }
        s.execute("constrain", &params).unwrap();
        assert_heading(&s, 0, -40.0);
        assert_eq!([end_uv(&s, 1, 0), end_uv(&s, 1, 1)], side);
        // Moved itself, it goes back, and the angle keeps its value.
        let by = DVec2::new(3.0, 9.0);
        let moved = json!({"type": "line", "a": side[0].to_array(), "b": (side[1] + by).to_array()});
        s.execute("set_entity", &json!({"sketch": s.active_sketch.unwrap().0, "entity": 1, "value": moved})).unwrap();
        assert_uv(&s, 1, 0, side[0].x, side[0].y);
        assert_uv(&s, 1, 1, side[1].x, side[1].y);
        assert_eq!(angles(&s), [40.0]);
        assert_heading(&s, 0, -40.0);

        // Two linked lines, or one and an edge, have nothing to turn.
        let upright = left_edge(&s);
        side_angle(&mut s, 0, upright, 50.0).unwrap();
        assert_eq!(linked(&s), [1, 2]);
        let was = s.active_sketch().unwrap().clone();
        assert!(s.execute("constrain", &json!({"kind": "angle", "entities": [1, 2], "value": 80})).is_err());
        assert!(side_angle(&mut s, 1, upright, 80.0).is_err());
        assert!(side_angle(&mut s, 2, upright, 80.0).is_err());
        assert_same(&s, &was);
    }
}

/// The board turned by `angle` degrees, in the plane of a sketch on its top or across it, with a line there at `line`
/// degrees, and the board's front top edge.
fn turned_board(across: bool, angle: f64, line: f64) -> (Session, u32) {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    let axis = if across { [0, -1, 0] } else { [0, 0, 1] };
    let turn = json!({"items": [s.doc.bodies[0].id.0], "origin": [0, 0, 0], "axis": axis, "angle": angle});
    s.execute("rotate", &turn).unwrap();
    if across {
        s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
    } else {
        s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
    }
    let along = DVec2::from_angle(line.to_radians()) * 30.0;
    s.execute("line", &json!({"a": [-20, 5], "b": (DVec2::new(-20.0, 5.0) + along).to_array()})).unwrap();
    let (sin, cos) = angle.to_radians().sin_cos();
    let edge = edges_where(&s, 0, |p| {
        let (x, y, z) = (f64::from(p[0]), f64::from(p[1]), f64::from(p[2]));
        let (front, up) = if across { (y, z * cos - x * sin) } else { (y * cos - x * sin, z) };
        (front + 100.0).abs() < 1e-3 && (up - 20.0).abs() < 1e-3
    })[0];
    (s, edge)
}

fn turn_to(s: &mut Session, angle: f64) {
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 1, "params": {"angle": angle}})).unwrap();
}

#[test]
fn an_angle_with_a_side_follows_it() {
    for across in [false, true] {
        for value in [30.0, 150.0] {
            let (mut s, edge) = turned_board(across, 10.0, 25.0);
            side_angle(&mut s, 0, edge, value).unwrap();
            let from = heading(&s, 0);
            let middle = end_uv(&s, 0, 0).midpoint(end_uv(&s, 0, 1));
            for angle in [20.0, 50.0, 5.0] {
                turn_to(&mut s, angle);
                no_errors(&s);
                reopen(&mut s);
                assert_eq!((links(&s), angles(&s)), (1, vec![value]), "{across} {angle}");
                let to = (heading(&s, 0) - from - (angle - 10.0)).rem_euclid(360.0);
                assert!(to.min(360.0 - to) < 1e-5, "{across} {value} {angle}: from {from} to {}", heading(&s, 0));
                assert!(middle.distance(end_uv(&s, 0, 0).midpoint(end_uv(&s, 0, 1))) < 1e-5, "{across} {value} {angle}");
            }
        }
    }
}

#[test]
fn typing_an_angle_with_a_side_again_replaces_it() {
    for across in [false, true] {
        let (mut s, edge) = line_and_side(across);
        let (body, sketch) = (s.doc.bodies[0].id, s.active_sketch.unwrap());
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        let picks = [shapecraft_doc::Pick::Edge { body, edge }, shapecraft_doc::Pick::SketchEntity { sketch, entity: 0 }];
        s.execute("select", &json!({ "picks": picks })).unwrap();
        s.execute("constrain", &json!({"kind": "angle", "value": 40})).unwrap();
        assert_eq!((angles(&s), links(&s)), (vec![40.0], 1), "{across}");
        let kept = s.active_sketch().unwrap().constraints.iter().find(|c| matches!(c, Constraint::Angle { .. })).unwrap().elements();
        assert_eq!(kept[0].on_body(), !across);
        for value in [150.0, 35.0, 120.0] {
            s.execute("constrain", &json!({"kind": "angle", "elements": kept, "value": value})).unwrap();
            assert_eq!((angles(&s), links(&s)), (vec![value], 1), "{across}");
            // A rebuild leaves the line where it is.
            let was = s.active_sketch().unwrap().clone();
            rebuild_unchanged(&mut s);
            assert_same(&s, &was);
        }
        grow(&mut s);
        assert_eq!((angles(&s), links(&s)), (vec![120.0], 1), "{across}");
    }
}

#[test]
fn an_angle_with_a_removed_side_lets_go() {
    let mut s = suppressed(round_right_edge);
    draw(&mut s, [100.0, -40.0], [130.0, 40.0]);
    let edge = right_edge(&s)[0];
    side_angle(&mut s, 0, edge, 35.0).unwrap();
    let was = s.active_sketch().unwrap().clone();
    turn_step_1(&mut s, true);
    assert_eq!((links(&s), angles(&s)), (0, vec![]));
    assert_same_curves(&s, &was);
    turn_step_1(&mut s, false);
    assert_same(&s, &was);

    // Off the plane it stays, on a plain line.
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    let edge = front_edge(&s, 20.0);
    s.execute("fillet", &json!({"body": s.doc.bodies[0].id.0, "edges": [edge], "radius": 5})).unwrap();
    s.execute("suppress_step", &json!({"step": 1, "suppressed": true})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
    s.execute("line", &json!({"a": [-50, 5], "b": [-10, 11]})).unwrap();
    let edge = front_edge(&s, 20.0);
    side_angle(&mut s, 0, edge, 35.0).unwrap();
    let was = s.active_sketch().unwrap().clone();
    turn_step_1(&mut s, true);
    assert_eq!((links(&s), angles(&s)), (0, vec![35.0]));
    assert_same_curves(&s, &was);
    turn_step_1(&mut s, false);
    assert_same(&s, &was);
}

#[test]
fn a_removed_angle_with_a_side_stays_removed() {
    for (across, by_index) in [(false, false), (false, true), (true, false), (true, true)] {
        let (mut s, edge) = line_and_side(across);
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        grow(&mut s);
        let cs = &s.active_sketch().unwrap().constraints;
        let index = cs.iter().position(|c| matches!(c, Constraint::Angle { .. })).unwrap();
        let elements = cs[index].elements();
        let params = if by_index { json!({"index": index}) } else { json!({"kind": "angle", "elements": elements}) };
        s.execute("delete_constraint", &params).unwrap();
        assert!(angles(&s).is_empty());
        edit_first_step(&mut s, json!({"length": 440}));
        assert_eq!((angles(&s), linked(&s).len()), (vec![], usize::from(across)), "{across} {by_index}");
    }
}

#[test]
fn an_angle_that_cannot_be_added_leaves_no_line() {
    let refused = |s: &mut Session, edge: u32| {
        let was = s.active_sketch().unwrap().clone();
        let err = side_angle(s, 0, edge, 70.0).unwrap_err().to_string();
        assert!(err.contains("conflicts"), "{err}");
        assert_same(s, &was);
    };
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-200.0, 100.0], [200.0, -100.0]);
    assert_eq!(links(&s), 2);
    let edge = front_edge(&s, 20.0);
    refused(&mut s, edge);
    // Both ends locked, and the whole line.
    let ends = [0, 1].map(|index| Element::Point { entity: 0, index });
    for (across, lock) in [false, true].into_iter().flat_map(|on| {
        [json!({"kind": "lock", "entities": [], "elements": ends}), json!({"kind": "lock", "entities": [0]})].map(|lock| (on, lock))
    }) {
        let (mut s, edge) = line_and_side(across);
        s.execute("constrain", &lock).unwrap();
        refused(&mut s, edge);
    }
}

#[test]
fn a_round_or_end_on_edge_takes_no_angle() {
    let mut s = session();
    circle_beside_hole(&mut s);
    s.execute("line", &json!({"a": [-20, 5], "b": [-50, 12]})).unwrap();
    let rim = hole_rim(&s);
    let err = side_angle(&mut s, 1, rim, 30.0).unwrap_err().to_string();
    assert!(err.contains("pick a straight body edge"), "{err}");
    let (mut s, _) = line_and_side(true);
    let edge = top_left_edge(&s);
    let err = side_angle(&mut s, 0, edge, 30.0).unwrap_err().to_string();
    assert!(err.contains("pick a straight body edge"), "{err}");
}

/// A level line at 10 degrees to the top of a board turned by 10, which is then turned by 20: the angle is left out.
/// Typed to the edge, or (`to_line`) to the linked line that is there already.
fn an_angle_left_out(to_line: bool) -> Session {
    let (mut s, edge) = turned_board(true, 10.0, 0.0);
    s.execute("constrain", &json!({"kind": "horizontal_vertical", "entities": [0]})).unwrap();
    side_angle(&mut s, 0, edge, 10.0).unwrap();
    if to_line {
        delete(&mut s, |c| matches!(c, Constraint::Angle { .. }));
        s.execute("constrain", &json!({"kind": "angle", "entities": [0, 1], "value": 10})).unwrap();
    }
    turn_to(&mut s, 20.0);
    assert!(conflict(&s));
    reopen(&mut s);
    assert_eq!((linked(&s), angles(&s)), (vec![1], vec![]));
    assert_heading(&s, 0, 0.0);
    s
}

#[test]
fn an_angle_left_out_is_reported_until_it_fits_or_is_typed_anew() {
    for (to_line, by_line) in [(false, false), (false, true), (true, false), (true, true)] {
        let mut s = an_angle_left_out(to_line);
        turn_to(&mut s, 10.0);
        no_errors(&s);

        let mut s = an_angle_left_out(to_line);
        if by_line {
            s.execute("constrain", &json!({"kind": "angle", "entities": [0, 1], "value": 20})).unwrap();
        } else {
            let Some(Element::BodyEdge { edge, .. }) =
                s.active_sketch().unwrap().constraints.iter().find_map(|c| c.elements().into_iter().find(|e| e.on_body()))
            else {
                panic!()
            };
            side_angle(&mut s, 0, edge, 20.0).unwrap();
        }
        assert_eq!((linked(&s), angles(&s)), (vec![1], vec![20.0]));
        s.execute("exit_sketching", &json!({})).unwrap();
        no_errors(&s);
        s.replayed = Default::default();
        s.execute("edit_step", &json!({"step": 0, "params": {"length": 420}})).unwrap();
        no_errors(&s);
    }
}

/// Picked by the edge, an angle typed anew runs to the line it already had, not to another one on that edge.
#[test]
fn an_angle_typed_anew_by_the_edge_keeps_its_line() {
    let mut s = a_distance_to_each_half();
    s.execute("line", &json!({"a": [150, 3], "b": [180, 9]})).unwrap();
    s.execute("constrain", &json!({"kind": "angle", "entities": [3, 4], "value": 30})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 1, "params": {"at": [-90, -100, 10]}})).unwrap();
    reopen(&mut s);
    let on = |s: &Session, k: u32| {
        s.active_sketch().unwrap().constraints.iter().find_map(|c| match *c {
            Constraint::Projected { a, b: Element::BodyEdge { edge, .. } } if a.entity() == k => Some(edge),
            _ => None,
        })
    };
    assert_eq!(on(&s, 2), on(&s, 3));
    let edge = on(&s, 3).unwrap();
    side_angle(&mut s, 4, edge, 40.0).unwrap();
    assert_eq!((linked(&s), angles(&s)), (vec![2, 3], vec![40.0]));
}

/// The steps say so too, when the sketch holds nothing of it any more.
#[test]
fn a_step_with_an_angle_to_a_side_needs_file_version_9() {
    for across in [false, true] {
        let (mut s, edge) = line_and_side(across);
        assert!(file_version(&mut s, "no-angle") < 9);
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        let logged = last_logged(&s);
        assert_eq!((&logged["holds"][0]["kind"], &logged["holds"][1]["edge"]), (&json!("segment"), &json!(edge)));
        assert_eq!(logged["line"], if across { json!(1) } else { json!(null) });
        assert_eq!(file_version(&mut s, "angle"), 9);
        delete_curve(&mut s, if across { 1 } else { 0 });
        assert!(s.active_sketch().unwrap().constraints.is_empty());
        assert_eq!(file_version(&mut s, "angle-step"), 9);
    }
}

/// Turns that a side's link follows from one to the next, from a board not turned at first.
const TURNS: [f64; 5] = [45.0, 90.0, 100.0, 135.0, 180.0];

/// How far line `k` turned from the direction `from`, less `by`: 0 when they turned together.
fn off_turn(s: &Session, k: usize, from: f64, by: f64) -> f64 {
    let off = (heading(s, k) - from - by).rem_euclid(360.0);
    off.min(360.0 - off)
}

#[test]
fn a_line_turns_as_far_as_its_side() {
    for (across, value, locked) in
        [false, true].into_iter().flat_map(|on| [(on, 30.0, None), (on, 150.0, None), (on, 30.0, Some(0)), (on, 30.0, Some(1))])
    {
        let (mut s, edge) = turned_board(across, 0.0, 25.0);
        if let Some(index) = locked {
            let end = Element::Point { entity: 0, index };
            s.execute("constrain", &json!({"kind": "lock", "entities": [], "elements": [end]})).unwrap();
        }
        side_angle(&mut s, 0, edge, value).unwrap();
        let (from, was) = (heading(&s, 0), [end_uv(&s, 0, 0), end_uv(&s, 0, 1)]);
        for angle in TURNS.into_iter().chain([135.0, 90.0, 45.0, 0.0]) {
            turn_to(&mut s, angle);
            no_errors(&s);
            reopen(&mut s);
            let case = format!("{across} {value} {locked:?} turned {angle}");
            assert_eq!((links(&s), angles(&s)), (1, vec![value]), "{case}");
            assert!(off_turn(&s, 0, from, angle) < 1e-5, "{case}: from {from} to {}", heading(&s, 0));
            let stays = |e: [DVec2; 2]| locked.map_or(e[0].midpoint(e[1]), |k| e[k as usize]);
            let now = [end_uv(&s, 0, 0), end_uv(&s, 0, 1)];
            assert!(stays(now).distance(stays(was)) < 1e-5, "{case}: {now:?}");
            assert!((now[0].distance(now[1]) - 30.0).abs() < 1e-5, "{case}: {now:?}");
        }
    }
}

/// From the corner on the front edge, and from the one opposite.
#[test]
fn a_line_from_a_linked_corner_stays_inside_the_turned_board() {
    for (corner, to) in [([-200.0, -100.0], 50f64), ([-200.0, 100.0], -50f64)] {
        let (mut s, edge) = turned_board(false, 0.0, 25.0);
        let from = DVec2::from(corner);
        draw(&mut s, corner, (from + DVec2::from_angle((to * 0.8).to_radians()) * 80.0).to_array());
        side_angle(&mut s, 1, edge, 50.0).unwrap();
        s.execute("constrain", &json!({"kind": "distance", "entities": [1], "value": 80})).unwrap();
        assert_heading(&s, 1, to);
        for angle in TURNS {
            turn_to(&mut s, angle);
            no_errors(&s);
            reopen(&mut s);
            assert_eq!((links(&s), angles(&s)), (2, vec![50.0]), "{corner:?} turned {angle}");
            assert!(off_turn(&s, 1, to, angle) < 1e-4, "{corner:?} turned {angle}: {}", heading(&s, 1));
            let at = DVec2::from_angle(angle.to_radians()).rotate(from);
            assert_end(&s, 1, 0, at.x, at.y);
        }
    }
}

#[test]
fn a_line_joined_to_a_linked_line_stays_on_its_end() {
    for index in [0, 1] {
        let (mut s, edge) = turned_board(true, 0.0, 25.0);
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        let from = end_uv(&s, 1, index);
        s.execute("line", &json!({"a": from.to_array(), "b": [10, 90], "hold": true})).unwrap();
        for angle in TURNS {
            turn_to(&mut s, angle);
            no_errors(&s);
            reopen(&mut s);
            assert_joined(&s, [1, index], [2, 0]);
            let at = DVec2::from_angle(angle.to_radians()).rotate(from);
            assert!(end_uv(&s, 2, 0).distance(at) < 1e-4, "end {index} turned {angle}: {:?}, not {at:?}", end_uv(&s, 2, 0));
        }
    }
}

#[test]
fn a_turned_side_is_followed_after_undo_and_in_a_reopened_project() {
    for across in [false, true] {
        let (mut s, edge) = turned_board(across, 0.0, 25.0);
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        let (from, id) = (heading(&s, 0), s.active_sketch.unwrap());
        let sketch = |s: &Session| s.doc.sketch(id).unwrap().clone();
        let turn = |s: &mut Session, angle: f64| drop(s.execute("edit_step", &json!({"step": 1, "params": {"angle": angle}})).unwrap());
        turn_to(&mut s, 45.0);
        turn(&mut s, 90.0);
        turn(&mut s, 100.0);
        let at_100 = sketch(&s);
        turn(&mut s, 135.0);
        let at_135 = sketch(&s);
        s.execute("undo", &json!({})).unwrap();
        assert_eq!((&sketch(&s).entities, &sketch(&s).constraints), (&at_100.entities, &at_100.constraints));

        let name = if across { "turned-off" } else { "turned-on" };
        let mut loaded = saved_and_loaded(&mut s, name);
        for s in [&mut s, &mut loaded] {
            turn(s, 135.0);
            no_errors(s);
            assert_eq!((&sketch(s).entities, &sketch(s).constraints), (&at_135.entities, &at_135.constraints));
            reopen(s);
            assert!(off_turn(s, 0, from, 135.0) < 1e-5, "{across}: {}", heading(s, 0));
        }
    }
}

/// Turned all at once, the side may not be told from another: then the line stays, or is at its angle to the edge there.
#[test]
fn a_side_turned_far_at_once_never_turns_the_line_the_wrong_way() {
    for across in [false, true] {
        for angle in [80.0, 90.0, 100.0, 135.0, 180.0] {
            let (mut s, edge) = turned_board(across, 0.0, 25.0);
            side_angle(&mut s, 0, edge, 30.0).unwrap();
            let from = heading(&s, 0);
            turn_to(&mut s, angle);
            no_errors(&s);
            reopen(&mut s);
            let still = off_turn(&s, 0, from, 0.0) < 1e-5;
            assert!(still || off_turn(&s, 0, from, angle) < 1e-5, "{across} {angle}: from {from} to {}", heading(&s, 0));
        }
    }
}

/// An end on the origin, or locked in place, is what a line turns about.
#[test]
fn a_line_held_on_the_origin_or_by_a_lock_turns_about_that_end() {
    for (across, on_origin, held) in [false, true].into_iter().flat_map(|on| [(on, true, 0), (on, true, 1), (on, false, 0), (on, false, 1)])
    {
        let mut s = session();
        if across {
            sketch_across(&mut s);
        } else {
            board(&mut s);
        }
        let at = if on_origin { DVec2::ZERO } else { DVec2::new(-30.0, 8.0) };
        let mut ends = [at, at + DVec2::new(40.0, 10.0)];
        ends.rotate_left(held);
        s.execute("line", &json!({"a": ends[0].to_array(), "b": ends[1].to_array()})).unwrap();
        let end = Element::Point { entity: 0, index: held as u32 };
        let hold = if on_origin {
            json!({"kind": "coincident", "elements": [end, Element::Origin { u: 0, v: 0 }]})
        } else {
            json!({"kind": "lock", "entities": [], "elements": [end]})
        };
        let on = s.active_sketch().unwrap().constraints.len();
        // (Drawn from the origin, it's held there already.)
        if let Err(e) = s.execute("constrain", &hold) {
            assert!(on == 1 && e.to_string().contains("already"), "{e}");
        }
        let edge = front_edge(&s, 20.0);
        side_angle(&mut s, 0, edge, 60.0).unwrap();
        let now = [end_uv(&s, 0, 0), end_uv(&s, 0, 1)];
        let case = format!("{across} {on_origin} {held}: {now:?}");
        assert!(now[held].distance(at) < 1e-6, "{case}");
        assert!((now[0].distance(now[1]) - 40f64.hypot(10.0)).abs() < 1e-6, "{case}");
    }
}

#[test]
fn an_angle_needs_a_line() {
    let (mut s, edge) = line_and_side(false);
    let body = s.doc.bodies[0].id;
    let back = edges_where(&s, 0, |p| (p[1] - 100.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3)[0];
    for picks in [vec![edge], vec![edge, back]] {
        s.selection = picks.into_iter().map(|edge| shapecraft_doc::Pick::Edge { body, edge }).collect();
        let err = s.execute("constrain", &json!({"kind": "angle", "value": 30})).unwrap_err().to_string();
        assert!(err.contains("select two lines first"), "{err}");
    }
}

/// Changes step `step` with the sketch closed, and opens the sketch again.
fn edit_a_step(s: &mut Session, step: usize, params: serde_json::Value) {
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": step, "params": params})).unwrap();
    no_errors(s);
    reopen(s);
}

/// Line `k`'s direction in the world, seen from above or (`across`) from the front, in degrees.
fn world_heading(s: &Session, k: usize, across: bool) -> f64 {
    let sk = s.active_sketch().unwrap();
    let [a, b] = [0, 1].map(|i| sk.plane.to_world(points(&sk.entities[k])[i]));
    let d = b - a;
    if across { d.z.atan2(d.x).to_degrees() } else { d.y.atan2(d.x).to_degrees() }
}

fn apart(a: f64, b: f64) -> f64 {
    let off = (a - b).rem_euclid(360.0);
    off.min(360.0 - off)
}

/// The sketch's plane turned in itself, by a step before the sketch: the body stays, and so does the line beside it.
#[test]
fn a_turned_construction_plane_does_not_turn_the_side() {
    for from_corner in [false, true] {
        for angle in [80.0, 95.0, 100.0, 135.0, 180.0] {
            let mut s = session();
            s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
            s.execute("offset_plane", &json!({"from": "xy", "distance": 20})).unwrap();
            let plane = s.doc.planes[0].id;
            let turn = json!({"items": [plane.0], "origin": [0, 0, 20], "axis": [0, 0, 1], "angle": 1});
            s.execute("rotate", &turn).unwrap();
            s.execute("sketch", &json!({"construction": plane.0})).unwrap();
            let from = if from_corner { DVec2::new(-200.0, -100.0) } else { DVec2::new(-60.0, -40.0) };
            draw(&mut s, from.to_array(), (from + DVec2::from_angle(40f64.to_radians()) * 80.0).to_array());
            let edge = front_edge(&s, 20.0);
            side_angle(&mut s, 0, edge, 50.0).unwrap();
            s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": 80})).unwrap();
            assert!(apart(world_heading(&s, 0, false), 50.0) < 1e-5);
            edit_a_step(&mut s, 2, json!({"angle": angle}));
            assert_eq!((links(&s), angles(&s)), (1 + usize::from(from_corner), vec![50.0]), "{from_corner} {angle}");
            assert!(apart(world_heading(&s, 0, false), 50.0) < 1e-4, "{from_corner} {angle}: {}", world_heading(&s, 0, false));
            if from_corner {
                assert_end(&s, 0, 0, from.x, from.y);
            }
        }
    }
}

/// The sketch's own axes turned.
#[test]
fn turned_sketch_axes_do_not_turn_the_side() {
    for across in [false, true] {
        for angle in [80f64, 100.0, 135.0, 180.0] {
            let mut s = session();
            s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
            let (origin, normal) = if across { ([0, 0, 0], [0, -1, 0]) } else { ([0, 0, 20], [0, 0, 1]) };
            s.execute("sketch", &json!({"origin": origin, "normal": normal, "x_dir": [1, 0, 0]})).unwrap();
            s.execute("line", &json!({"a": [-30, 5], "b": [0, 14]})).unwrap();
            let edge = front_edge(&s, 20.0);
            side_angle(&mut s, 0, edge, 50.0).unwrap();
            let from = world_heading(&s, 0, across);
            let (sin, cos) = angle.to_radians().sin_cos();
            let x_dir = if across { [cos, 0.0, sin] } else { [cos, sin, 0.0] };
            edit_a_step(&mut s, 1, json!({"x_dir": x_dir}));
            assert_eq!((links(&s), angles(&s)), (1, vec![50.0]), "{across} {angle}");
            assert!(apart(world_heading(&s, 0, across), from) < 1e-5, "{across} {angle}: {from}, {}", world_heading(&s, 0, across));
        }
    }
}

/// A post with two round sides that meet at sharp edges, and beside it (or through its edges) a sketch seen from the
/// front, with a line at an angle to its edge at the right.
fn beside_a_lens(origin: [f64; 3], y: f64) -> Session {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("arc", &json!({"a": [-20, 0], "mid": [0, -8], "b": [20, 0]})).unwrap();
    s.execute("arc", &json!({"a": [20, 0], "mid": [0, 8], "b": [-20, 0]})).unwrap();
    let profile = s.active_sketch.unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("extrude", &json!({"sketch": profile.0, "region": 0, "distance": 30})).unwrap();
    let turn = json!({"items": [s.doc.bodies[0].id.0], "origin": origin, "axis": [0, -1, 0], "angle": 1});
    s.execute("rotate", &turn).unwrap();
    s.execute("sketch", &json!({"origin": [0, y, 0], "normal": [0, -1, 0]})).unwrap();
    s.execute("line", &json!({"a": [40, 5], "b": [55, 30]})).unwrap();
    let mesh = &s.doc.bodies[0].mesh;
    let right = |line: &[[f32; 3]]| line.iter().all(|p| p[0] > 15.0 && p[1].abs() < 1e-3);
    let edge = mesh.edges.iter().zip(&mesh.edge_ids).find(|(line, _)| right(line)).map(|(_, e)| *e).unwrap();
    side_angle(&mut s, 0, edge, 30.0).unwrap();
    s
}

/// It turns with its edge, or the link lets go and it stays.
#[test]
fn a_line_beside_a_round_sided_post_never_turns_the_wrong_way() {
    for y in [0.0, -50.0] {
        for origin in [[0.0, 0.0, 0.0], [0.0, 0.0, 15.0], [20.0, 0.0, 0.0], [300.0, 0.0, 40.0]] {
            for jump in [30.0, 100.0, 130.0, 150.0, 180.0, 181.0] {
                let mut s = beside_a_lens(origin, y);
                let from = heading(&s, 0);
                let step = s.doc.history.iter().position(|h| h.kind == "rotate").unwrap();
                let sketch = s.doc.history.iter().rposition(|h| h.kind == "sketch").unwrap();
                // (And some more, and back again.)
                for angle in [jump, jump + 20.0, 1.0, 30.0] {
                    s.execute("exit_sketching", &json!({})).unwrap();
                    s.execute("edit_step", &json!({"step": step, "params": {"angle": angle}})).unwrap();
                    no_errors(&s);
                    s.execute("edit_sketch_step", &json!({"step": sketch})).unwrap();
                    let turned = off_turn(&s, 0, from, angle - 1.0) < 1e-4;
                    let let_go = links(&s) == 0 && off_turn(&s, 0, from, 0.0) < 1e-5;
                    let to = heading(&s, 0);
                    assert!(turned || let_go, "{y} {origin:?} {jump}, {angle}: from {from} to {to}, {} links", links(&s));
                }
            }
        }
    }
}

/// Turned about the vertical axis, the board's front edge is seen end-on on the way. What is joined to an end of its line
/// stays at that corner of the board.
#[test]
fn a_line_joined_to_a_side_that_tilts_through_end_on_stays_at_its_corner() {
    for index in [0, 1] {
        let mut s = session();
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
        let turn = json!({"items": [s.doc.bodies[0].id.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 0});
        s.execute("rotate", &turn).unwrap();
        s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
        s.execute("circle", &json!({"center": [-100, 10], "radius": 3})).unwrap();
        let edge = front_edge(&s, 20.0);
        side_distance(&mut s, center_of(0), edge, 5.0).unwrap();
        let from = end_uv(&s, 1, index);
        s.execute("line", &json!({"a": from.to_array(), "b": [10, 90], "hold": true})).unwrap();
        for angle in [40f64, 80.0, 100.0, 130.0] {
            edit_a_step(&mut s, 1, json!({"angle": angle}));
            assert_eq!(linked(&s), [1], "{angle}");
            assert_joined(&s, [1, index], [2, 0]);
            // (The corner of the board, seen from the front.)
            let corner = DVec2::from_angle(angle.to_radians()).rotate(DVec2::new(from.x, -100.0));
            assert_uv(&s, 1, index, corner.x, 20.0);
        }
    }
}

/// Where the side was, as a file has it, can be anything: the step then goes by the shape it recorded.
#[test]
fn a_bad_record_of_where_the_side_was_is_not_used() {
    let ends = |x: f64| json!([[x, 0.0, 0.0], [x, 0.0, 0.0]]);
    let on = json!({"line": [0, 0, 1_000_000, 0]});
    for across in [false, true] {
        for bad in [
            json!("x"),
            json!({"edge": 1}),
            json!({"edge": 1, "ends": ends(1.0), "on": on}),
            json!({"edge": 1, "ends": [[0, 0, 0], [1e300, 0, 0]], "on": on}),
            json!({"edge": 1, "ends": [[0, 0, null], [1, 0, 0]], "on": on}),
        ] {
            let (mut s, edge) = line_and_side(across);
            side_angle(&mut s, 0, edge, 30.0).unwrap();
            let was = s.active_sketch().unwrap().clone();
            let params = &mut s.doc.history.last_mut().unwrap().entries.last_mut().unwrap().params;
            assert_eq!(params["side"]["edge"], edge);
            params["side"] = bad;
            rebuild_unchanged(&mut s);
            assert_same(&s, &was);
            assert_eq!(s.doc.history.last().unwrap().entries.last().unwrap().params["side"]["edge"], edge);
        }
    }
}

/// Changes step `step` with the sketch closed, and opens the last sketch again.
fn change(s: &mut Session, step: usize, params: serde_json::Value) {
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": step, "params": params})).unwrap();
    no_errors(s);
    let sketch = s.doc.history.iter().rposition(|h| h.kind == "sketch").unwrap();
    s.execute("edit_sketch_step", &json!({"step": sketch})).unwrap();
}

/// What `outline` draws from above, extruded up by 30 (step 1), turned about `axis` (step 2), moved (step 3) and scaled (step
/// 4) by nothing so far, and a sketch seen from the front at `y`.
fn post(outline: impl Fn(&mut Session), axis: [f64; 3], y: f64) -> Session {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    outline(&mut s);
    let profile = s.active_sketch.unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("extrude", &json!({"sketch": profile.0, "region": 0, "distance": 30})).unwrap();
    let turn = json!({"items": [s.doc.bodies[0].id.0], "origin": [0, 0, 0], "axis": axis, "angle": 0});
    s.execute("rotate", &turn).unwrap();
    s.execute("translate", &json!({"items": [s.doc.bodies[0].id.0], "by": [0, 0, 0]})).unwrap();
    s.execute("scale", &json!({"items": [s.doc.bodies[0].id.0], "center": [0, 0, 0], "factor": 1})).unwrap();
    s.execute("sketch", &json!({"origin": [0, y, 0], "normal": [0, -1, 0], "x_dir": [1, 0, 0]})).unwrap();
    s
}

const FRONT: [f64; 3] = [0.0, -1.0, 0.0];

/// Extruded the other way by as much, or by some other length, a box still has the edge.
#[test]
fn a_line_keeps_its_angle_to_a_box_extruded_the_other_way() {
    for y in [-10.0, -50.0] {
        let mut s = post(|s| drop(s.execute("rectangle", &json!({"corner": [-20, -10], "opposite": [20, 10]})).unwrap()), FRONT, y);
        s.execute("line", &json!({"a": [40, 5], "b": [55, 30]})).unwrap();
        let edge = edges_where(&s, 0, |p| (p[0] - 20.0).abs() < 1e-3 && (p[1] + 10.0).abs() < 1e-3)[0];
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        let from = heading(&s, 0);
        for distance in [-30.0, -30.5, -45.0, 45.0, 30.0] {
            change(&mut s, 1, json!({"distance": distance}));
            assert_eq!((links(&s), angles(&s)), (1, vec![30.0]), "{y} {distance}");
            assert!(off_turn(&s, 0, from, 0.0) < 1e-5, "{y} {distance}: from {from} to {}", heading(&s, 0));
        }
    }
}

/// The outlines whose top edge at the front is each kind of curve, by name.
fn outlines() -> [(&'static str, fn(&mut Session)); 6] {
    [
        ("straight", |s| drop(s.execute("rectangle", &json!({"corner": [-20, -10], "opposite": [20, 10]})).unwrap())),
        ("circle", |s| drop(s.execute("circle", &json!({"center": [0, 0], "radius": 20})).unwrap())),
        ("arc", |s| {
            s.execute("arc", &json!({"a": [-20, 0], "mid": [0, -20], "b": [20, 0]})).unwrap();
            s.execute("line", &json!({"a": [20, 0], "b": [-20, 0]})).unwrap();
        }),
        ("open", |s| {
            s.execute("spline", &json!({"points": [[-20, 0], [-10, -25], [8, -21], [20, 0]]})).unwrap();
            s.execute("line", &json!({"a": [20, 0], "b": [-20, 0]})).unwrap();
        }),
        ("s-shaped", |s| {
            s.execute("spline", &json!({"points": [[-20, 0], [-10, -8], [0, 0], [10, 8], [20, 0]]})).unwrap();
            for (a, b) in [([20, 0], [20, 30]), ([20, 30], [-20, 30]), ([-20, 30], [-20, 0])] {
                s.execute("line", &json!({"a": a, "b": b})).unwrap();
            }
        }),
        ("closed", |s| drop(s.execute("ellipse", &json!({"center": [0, 0], "rx": 20, "ry": 12})).unwrap())),
    ]
}

/// The front edge at the top of a [`post`] 30 high, with a line at 30 degrees to it and another joined to its left end.
fn angle_to_the_top(s: &mut Session) {
    s.execute("line", &json!({"a": [40, 45], "b": [70, 55]})).unwrap();
    let mesh = &s.doc.bodies[0].mesh;
    let at_top = mesh.edges.iter().zip(&mesh.edge_ids).filter(|(line, _)| line.iter().all(|p| (p[2] - 30.0).abs() < 1e-3));
    let y = |line: &[[f32; 3]]| line.iter().map(|p| p[1]).sum::<f32>() / line.len() as f32;
    let edge = at_top.min_by(|a, b| y(a.0).total_cmp(&y(b.0))).map(|(_, e)| *e).unwrap();
    side_angle(s, 0, edge, 30.0).unwrap();
    join_left_end(s);
}

/// Joins a line, number 2, to the left end of the linked line 1.
fn join_left_end(s: &mut Session) {
    let left = left_end(s);
    s.execute("line", &json!({"a": end_uv(s, 1, left).to_array(), "b": [-40, 90], "hold": true})).unwrap();
    assert_joined(s, [1, left], [2, 0]);
}

fn left_end(s: &Session) -> usize {
    usize::from(end_uv(s, 1, 0).x > end_uv(s, 1, 1).x)
}

/// Each kind of edge that is a side, through all that can happen to it: the line at an angle to it and the one joined to
/// its line's left end turn with it, or the link lets go and they stay.
#[test]
fn every_kind_of_side_keeps_its_direction() {
    for (kind, outline) in outlines() {
        let start = |axis| {
            let mut s = post(outline, axis, -50.0);
            angle_to_the_top(&mut s);
            let left = left_end(&s);
            let (from, at) = (heading(&s, 0), end_uv(&s, 1, left));
            (s, from, left, at)
        };
        let (mut s, from, left, at) = start(FRONT);
        for (step, params, by, to) in [
            (1, json!({"distance": 45}), 0f64, at + DVec2::new(0.0, 15.0)),
            (1, json!({"distance": 20}), 0.0, at - DVec2::new(0.0, 10.0)),
            (1, json!({"distance": 30}), 0.0, at),
            (3, json!({"by": [70, 0, 25]}), 0.0, at + DVec2::new(70.0, 25.0)),
            (3, json!({"by": [0, 0, 0]}), 0.0, at),
            (4, json!({"factor": 1.5}), 0.0, at * 1.5),
            (4, json!({"factor": 0.5}), 0.0, at * 0.5),
            (4, json!({"factor": 1}), 0.0, at),
        ]
        .into_iter()
        .chain(
            [41f64, 81.0, 121.0, 161.0, 181.0, 141.0, 101.0, 61.0, 21.0, 0.0]
                .map(|a| (2, json!({"angle": a}), a, DVec2::from_angle(a.to_radians()).rotate(at))),
        ) {
            let case = format!("{kind} {params}");
            change(&mut s, step, params);
            assert_eq!((links(&s), angles(&s)), (1, vec![30.0]), "{case}");
            assert!(off_turn(&s, 0, from, by) < 1e-4, "{case}: from {from} to {}", heading(&s, 0));
            assert!(end_uv(&s, 1, left).distance(to) < 1e-4, "{case}: {:?}, not {to:?}", end_uv(&s, 1, left));
            assert_joined(&s, [1, left], [2, 0]);
        }
        // Extruded the other way, a face at the top may not be told from the one at the bottom.
        for distance in [-30.0, -30.5, -45.0, 45.0, 30.0] {
            change(&mut s, 1, json!({"distance": distance}));
            assert!(off_turn(&s, 0, from, 0.0) < 1e-4, "{kind} {distance}: from {from} to {}", heading(&s, 0));
            assert_joined(&s, [1, left], [2, 0]);
            let height = if links(&s) == 1 { distance } else { 30.0 };
            assert_uv(&s, 1, left, at.x, height);
        }
        // Seen from all around, a straight edge is seen end-on on the way. A bent one keeps its left end.
        let (mut s, from, left, at) = start([0.0, 0.0, 1.0]);
        for angle in [40f64, 80.0, 100.0, 140.0, 180.0, 220.0, 260.0, 280.0, 320.0, 360.0] {
            change(&mut s, 2, json!({"angle": angle}));
            let case = format!("{kind} seen from {angle}");
            assert_eq!((links(&s), angles(&s)), (1, vec![30.0]), "{case}");
            assert_joined(&s, [1, left], [2, 0]);
            let by = if kind == "straight" {
                let corner = DVec2::from_angle(angle.to_radians()).rotate(DVec2::new(at.x, -10.0));
                assert_uv(&s, 1, left, corner.x, 30.0);
                if angle.to_radians().cos() < 0.0 { 180.0 } else { 0.0 }
            } else {
                assert_eq!(left_end(&s), left, "{case}");
                0.0
            };
            assert!(off_turn(&s, 0, from, by) < 1e-4, "{case}: from {from} to {}", heading(&s, 0));
        }
    }
}

/// A cylinder cut at a slant, its rim seen side-on.
#[test]
fn a_line_turns_as_far_as_a_slanted_rim() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 40, "height": 60})).unwrap();
    let body = s.doc.bodies[0].id.0;
    s.execute("split_body", &json!({"items": [body], "origin": [0, 0, 30], "normal": [-0.3, 0, 1]})).unwrap();
    let kept = s.doc.bodies.iter().position(|b| b.mesh.edges.iter().flatten().any(|p| p[2].abs() < 1e-3)).unwrap();
    let id = s.doc.bodies[kept].id;
    for b in s.doc.bodies.iter().map(|b| b.id).filter(|b| *b != id).collect::<Vec<_>>() {
        s.execute("delete", &json!({"items": [b.0]})).unwrap();
    }
    s.execute("rotate", &json!({"items": [id.0], "origin": [0, 0, 0], "axis": FRONT, "angle": 1})).unwrap();
    s.execute("sketch", &json!({"origin": [0, -50, 0], "normal": FRONT, "x_dir": [1, 0, 0]})).unwrap();
    s.execute("line", &json!({"a": [40, 45], "b": [70, 60]})).unwrap();
    let mesh = &s.doc.bodies[0].mesh;
    let rim = mesh.edges.iter().zip(&mesh.edge_ids).find(|(line, _)| line.iter().all(|p| p[2] > 15.0)).map(|(_, e)| *e).unwrap();
    side_angle(&mut s, 0, rim, 30.0).unwrap();
    join_left_end(&mut s);
    let (from, left) = (heading(&s, 0), left_end(&s));
    let at = end_uv(&s, 1, left);
    let step = s.doc.history.iter().position(|h| h.kind == "rotate").unwrap();
    for angle in [41.0, 81.0, 121.0, 161.0, 181.0, 141.0, 101.0, 61.0, 21.0, 1.0] {
        change(&mut s, step, json!({"angle": angle}));
        assert_eq!((links(&s), angles(&s)), (1, vec![30.0]), "{angle}");
        assert!(off_turn(&s, 0, from, angle - 1.0) < 1e-4, "{angle}: from {from} to {}", heading(&s, 0));
        let at = DVec2::from_angle((angle - 1.0f64).to_radians()).rotate(at);
        assert!(end_uv(&s, 2, 0).distance(at) < 1e-4, "{angle}: {:?}, not {at:?}", end_uv(&s, 2, 0));
    }
}

/// The sketch's own axes turned, with a line from a corner of the board.
#[test]
fn turned_sketch_axes_leave_a_line_from_a_corner_there() {
    for angle in [80f64, 100.0, 135.0, 180.0] {
        let mut s = session();
        s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
        s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
        let from = DVec2::new(-200.0, -100.0);
        draw(&mut s, from.to_array(), (from + DVec2::from_angle(40f64.to_radians()) * 80.0).to_array());
        let edge = front_edge(&s, 20.0);
        side_angle(&mut s, 0, edge, 50.0).unwrap();
        edit_a_step(&mut s, 1, json!({"x_dir": [angle.to_radians().cos(), angle.to_radians().sin(), 0.0]}));
        assert_eq!((links(&s), angles(&s)), (2, vec![50.0]), "{angle}");
        assert!(apart(world_heading(&s, 0, false), 50.0) < 1e-4, "{angle}: {}", world_heading(&s, 0, false));
        assert_end(&s, 0, 0, from.x, from.y);
    }
}

/// Past end-on, a side runs the other way on the sketch, and a line at an angle to it with it.
#[test]
fn a_side_that_tilts_past_end_on_turns_its_line_end_for_end() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    let turn = json!({"items": [s.doc.bodies[0].id.0], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 0});
    s.execute("rotate", &turn).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0], "x_dir": [1, 0, 0]})).unwrap();
    s.execute("line", &json!({"a": [0, 0], "b": [-62, 36], "hold": true})).unwrap();
    let edge = front_edge(&s, 20.0);
    side_angle(&mut s, 0, edge, 30.0).unwrap();
    let to = end_uv(&s, 0, 1);
    assert!(to.distance(DVec2::new(-62.0, 36.0)) < 1.0, "{to:?}");
    for (angle, to) in [(40, to), (80, to), (100, -to), (130, -to)] {
        edit_a_step(&mut s, 1, json!({"angle": angle}));
        assert_eq!((linked(&s), angles(&s)), (vec![1], vec![30.0]), "{angle}");
        assert_uv(&s, 0, 0, 0.0, 0.0);
        assert!(end_uv(&s, 0, 1).distance(to) < 1e-4, "{angle}: {:?}, not {to:?}", end_uv(&s, 0, 1));
    }
}

/// Draws lines from each of these points to the next, and back to the first.
fn closed(s: &mut Session, points: &[[f64; 2]]) {
    for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
        s.execute("line", &json!({"a": a, "b": b})).unwrap();
    }
}

/// An edge that leans is not quite opposite to what it was when its box is extruded the other way.
#[test]
fn a_line_keeps_its_angle_to_a_drafted_body_extruded_the_other_way() {
    let outlines: [(&str, fn(&mut Session)); 2] = [
        ("box", |s| drop(s.execute("rectangle", &json!({"corner": [-20, -10], "opposite": [20, 10]})).unwrap())),
        ("prism", |s| closed(s, &[[20.0, -10.0], [0.0, 20.0], [-20.0, -10.0]])),
    ];
    for (kind, outline) in outlines {
        for (draft, y) in [(1.0, -50.0), (5.0, -10.0), (5.0, -50.0), (10.0, -50.0)] {
            let mut s = post(outline, FRONT, y);
            s.execute("line", &json!({"a": [40, 5], "b": [55, 30]})).unwrap();
            change(&mut s, 1, json!({"draft": draft}));
            // (Where the profile is, the draft leaves the corner alone.)
            let mesh = &s.doc.bodies[0].mesh;
            let upright = |line: &[[f32; 3]]| {
                let at_corner = |p: &[f32; 3]| (p[0] - 20.0).abs() < 1e-3 && (p[1] + 10.0).abs() < 1e-3 && p[2].abs() < 1e-3;
                line.iter().any(at_corner) && line.iter().any(|p| p[2] > 29.0)
            };
            let edge = mesh.edges.iter().zip(&mesh.edge_ids).find(|(line, _)| upright(line)).map(|(_, e)| *e).unwrap();
            side_angle(&mut s, 0, edge, 30.0).unwrap();
            // The side's direction on the sketch, up, for the length of an extrusion.
            let lean = |s: &Session| {
                let mesh = &s.doc.bodies[0].mesh;
                let ends = mesh.edges.iter().filter_map(|line| {
                    let (p, q) = (line.first()?, line.last()?);
                    let corner = |p: &[f32; 3]| (p[0] - 20.0).abs() < 1e-3 && (p[1] + 10.0).abs() < 1e-3;
                    let (foot, top) = if corner(p) { (p, q) } else { (q, p) };
                    (corner(foot) && (top[2] - foot[2]).abs() > 10.0)
                        .then(|| DVec2::new((top[0] - foot[0]).into(), (top[2] - foot[2]).into()))
                });
                let way = ends.into_iter().next().unwrap();
                (if way.y < 0.0 { -way } else { way }).to_angle().to_degrees()
            };
            let off = heading(&s, 0) - lean(&s);
            let linked_line = y < -10.0;
            let foot = if linked_line { usize::from(end_uv(&s, 1, 0).y > 1.0) } else { 0 };
            if linked_line {
                s.execute("line", &json!({"a": end_uv(&s, 1, 1 - foot).to_array(), "b": [-40, 90], "hold": true})).unwrap();
                assert_joined(&s, [1, 1 - foot], [2, 0]);
            }
            for distance in [-30.0, -30.5, -45.0, 45.0, 30.0, -45.0, -30.0, 30.0] {
                change(&mut s, 1, json!({"distance": distance}));
                let case = format!("{kind} {draft} {y} {distance}");
                assert_eq!((links(&s), angles(&s)), (1, vec![30.0]), "{case}");
                assert!(off_turn(&s, 0, lean(&s), off) < 1e-3, "{case}: {} beside {}", heading(&s, 0), lean(&s));
                if linked_line {
                    assert_joined(&s, [1, 1 - foot], [2, 0]);
                    assert!(end_uv(&s, 1, 1 - foot).y > end_uv(&s, 1, foot).y, "{case}: turned end for end");
                }
            }
        }
    }
}

/// Faces that are nearly square to the axis turn little about it, their edge as far as the body.
#[test]
fn a_line_turns_as_far_as_the_edge_of_a_triangular_prism() {
    let h = 300f64.sqrt();
    let triangle = |s: &mut Session| closed(s, &[[20.0, 0.0], [-10.0, h], [-10.0, -h]]);
    for jump in [50.0, 80.0, 100.0, 125.0, 130.0, 135.0, 140.0, 145.0, 160.0, 180.0] {
        let mut s = post(triangle, FRONT, -50.0);
        s.execute("line", &json!({"a": [40, 5], "b": [55, 30]})).unwrap();
        let edge = edges_where(&s, 0, |p| (p[0] - 20.0).abs() < 1e-3 && p[1].abs() < 1e-3)[0];
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        let from = heading(&s, 0);
        for angle in [jump, 0.0] {
            change(&mut s, 2, json!({"angle": angle}));
            let let_go = links(&s) == 0 && off_turn(&s, 0, from, 0.0) < 1e-5;
            assert!(let_go || off_turn(&s, 0, from, angle) < 1e-4, "{jump} {angle}: from {from} to {}", heading(&s, 0));
            assert!(links(&s) == 1 || ![50.0, 130.0, 140.0].contains(&jump), "{jump} {angle}");
        }
    }
}

/// A corner that is pushed in runs the other way about its faces, and the same way up.
#[test]
fn a_line_keeps_its_angle_to_a_corner_that_is_pushed_in() {
    let outline = |s: &mut Session| closed(s, &[[-60.0, 0.0], [0.0, -3.0], [60.0, 0.0], [60.0, 40.0], [-60.0, 40.0]]);
    let mut s = post(outline, FRONT, -50.0);
    s.execute("line", &json!({"a": [40, 5], "b": [55, 30]})).unwrap();
    let edge = edges_where(&s, 0, |p| p[0].abs() < 1e-3 && (p[1] + 3.0).abs() < 1e-3)[0];
    side_angle(&mut s, 0, edge, 30.0).unwrap();
    let from = heading(&s, 0);
    let profile = s.doc.sketches[0].id.0;
    for y in [3.0, -3.0] {
        s.execute("exit_sketching", &json!({})).unwrap();
        s.execute("edit_sketch_step", &json!({"step": 0})).unwrap();
        for (entity, a, b) in [(0, [-60.0, 0.0], [0.0, y]), (1, [0.0, y], [60.0, 0.0])] {
            s.execute("set_entity", &json!({"sketch": profile, "entity": entity, "value": {"type": "line", "a": a, "b": b}})).unwrap();
        }
        change(&mut s, 3, json!({"by": [0, 0, 0]}));
        assert!(s.doc.bodies[0].mesh.edges.iter().flatten().any(|p| p[0].abs() < 1e-3 && (f64::from(p[1]) - y).abs() < 1e-3), "{y}");
        assert_eq!((links(&s), angles(&s)), (1, vec![30.0]), "{y}");
        assert!(off_turn(&s, 0, from, 0.0) < 1e-5, "{y}: from {from} to {}", heading(&s, 0));
    }
}

/// Draws an arc through three points.
fn bow(s: &mut Session, a: [f64; 2], mid: [f64; 2], b: [f64; 2]) {
    s.execute("arc", &json!({"a": a, "mid": mid, "b": b})).unwrap();
}

/// A post of this outline, tapered by `draft`, and an angle of 30 degrees between a line and its upright edge at `at`.
fn angle_to_an_upright(outline: impl Fn(&mut Session), at: [f64; 2], draft: f64, y: f64) -> Session {
    let mut s = post(outline, FRONT, y);
    s.execute("line", &json!({"a": [40, 5], "b": [55, 30]})).unwrap();
    change(&mut s, 1, json!({"draft": draft}));
    let mesh = &s.doc.bodies[0].mesh;
    let there = |p: &[f32; 3]| DVec3::from(p.map(f64::from)).distance(DVec3::new(at[0], at[1], 0.0)) < 1e-3;
    let upright = |line: &[[f32; 3]]| line.iter().any(there) && line.iter().any(|p| p[2] > 29.0);
    let edge = mesh.edges.iter().zip(&mesh.edge_ids).find(|(line, _)| upright(line)).map(|(_, e)| *e).unwrap();
    side_angle(&mut s, 0, edge, 30.0).unwrap();
    s
}

/// One flat face beside an edge tells its direction: a tapered inner corner is a cone, and a rounded one is round anyway.
#[test]
fn a_line_keeps_its_angle_to_an_edge_beside_a_round_face() {
    let k = 5.0 * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let ell = |s: &mut Session| closed(s, &[[-20.0, -10.0], [20.0, -10.0], [20.0, 0.0], [5.0, 0.0], [5.0, 20.0], [-20.0, 20.0]]);
    let rounded = |s: &mut Session| {
        for (a, b) in [([-20, -10], [15, -10]), ([20, -5], [20, 10]), ([20, 10], [-20, 10]), ([-20, 10], [-20, -10])] {
            s.execute("line", &json!({"a": a, "b": b})).unwrap();
        }
        bow(s, [15.0, -10.0], [20.0 - k, k - 10.0], [20.0, -5.0]);
    };
    // (And how far each edge leans on the sketch when it's tapered by 3 degrees.)
    let outlines: [(&str, &dyn Fn(&mut Session), [f64; 2], f64); 2] =
        [("inner corner", &ell, [5.0, 0.0], 3.0), ("rounded corner", &rounded, [15.0, -10.0], 0.0)];
    for (kind, outline, at, leans) in outlines {
        for (draft, y) in [(0.0, at[1]), (0.0, -50.0), (3.0, at[1]), (3.0, -50.0)] {
            let mut s = angle_to_an_upright(outline, at, draft, y);
            let lean = if draft == 0.0 { 0.0 } else { leans };
            assert_heading_near(&s, 60.0 + lean, &format!("{kind} {draft} {y}"));
            for distance in [-30f64, 30.0, -30.5, -45.0, 30.0] {
                change(&mut s, 1, json!({"distance": distance}));
                let case = format!("{kind} {draft} {y} {distance}");
                assert_eq!((links(&s), angles(&s)), (1, vec![30.0]), "{case}");
                // Leaning out as it goes down as it did going up.
                assert_heading_near(&s, 60.0 + lean * distance.signum(), &case);
            }
        }
    }
}

fn assert_heading_near(s: &Session, degrees: f64, case: &str) {
    assert!(off_turn(s, 0, degrees, 0.0) < 1e-3, "{case}: runs at {}, not {degrees}", heading(s, 0));
}

/// Between two round faces nothing tells an edge that leans the other way from one that was turned: the link lets go.
#[test]
fn a_line_beside_two_round_faces_never_turns_end_for_end() {
    // A flat bottom, unlike round ends and a round top, tangent where they meet.
    let (p, q) = (DVec2::new(-15.0, 5.0), DVec2::new(15.0, 8.0));
    let along = (q - p).normalize();
    let x = (35f64.powi(2) - 32f64.powi(2) + p.distance_squared(q)) / (2.0 * p.distance(q));
    let c = p + along * x - along.perp() * (35f64.powi(2) - x * x).sqrt();
    let [left, right] = [p, q].map(|end| c + (end - c).normalize() * 40.0);
    let outline = |s: &mut Session| {
        s.execute("line", &json!({"a": [-15, 0], "b": [15, 0]})).unwrap();
        bow(s, [15.0, 0.0], [23.0, 8.0], right.to_array());
        bow(s, right.to_array(), (c + DVec2::Y * 40.0).to_array(), left.to_array());
        bow(s, left.to_array(), [-20.0, 5.0], [-15.0, 0.0]);
    };
    for draft in [0.0, 3.0] {
        let mut s = angle_to_an_upright(outline, right.to_array(), draft, -50.0);
        let from = heading(&s, 0);
        for distance in [-30.0, 30.0, -30.5, -45.0, 30.0] {
            change(&mut s, 1, json!({"distance": distance}));
            // (It leans by up to 3 degrees either way.)
            assert!(off_turn(&s, 0, from, 0.0) < 6.1, "{draft} {distance}: from {from} to {}", heading(&s, 0));
            assert!(distance < 0.0 || links(&s) == 1, "{draft} {distance}");
        }
    }
}

/// The rim between a cylinder and its rounded top has a round face on either side, and is followed when it's turned.
#[test]
fn a_line_turns_as_far_as_a_rim_between_round_faces() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 40, "height": 60})).unwrap();
    let body = s.doc.bodies[0].id.0;
    let top = edges_where(&s, 0, |p| (p[2] - 60.0).abs() < 1e-3)[0];
    s.execute("fillet", &json!({"body": body, "edges": [top], "radius": 5})).unwrap();
    s.execute("rotate", &json!({"items": [body], "origin": [0, 0, 0], "axis": FRONT, "angle": 0})).unwrap();
    let step = s.doc.history.iter().rposition(|h| h.kind == "rotate").unwrap();
    s.execute("sketch", &json!({"origin": [0, -50, 0], "normal": FRONT, "x_dir": [1, 0, 0]})).unwrap();
    s.execute("line", &json!({"a": [40, 45], "b": [70, 60]})).unwrap();
    let rim = edges_where(&s, 0, |p| (p[2] - 55.0).abs() < 1e-3)[0];
    side_angle(&mut s, 0, rim, 30.0).unwrap();
    let from = heading(&s, 0);
    for angle in [50.0, 0.0, 130.0, 0.0, 150.0, 0.0] {
        change(&mut s, step, json!({"angle": angle}));
        assert_eq!((links(&s), angles(&s)), (1, vec![30.0]), "{angle}");
        assert!(off_turn(&s, 0, from, angle) < 1e-4, "{angle}: from {from} to {}", heading(&s, 0));
    }
}

/// Which way a side ran along its faces, as a file has it, can be missing or anything: no harm is done, and the next
/// rebuild that keeps the link writes it again.
#[test]
fn a_bad_record_of_how_a_side_ran_along_its_faces_is_put_right() {
    for bad in [None, Some(json!(null)), Some(json!(true)), Some(json!(false)), Some(json!("up"))] {
        let (mut s, edge) = line_and_side(true);
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        let was = s.active_sketch().unwrap().clone();
        let side = &mut s.doc.history.last_mut().unwrap().entries.last_mut().unwrap().params["side"];
        let right = side["with_faces"].clone();
        assert!(right.is_boolean());
        match &bad {
            Some(bad) => side["with_faces"] = bad.clone(),
            None => drop(side.as_object_mut().unwrap().remove("with_faces")),
        }
        rebuild_unchanged(&mut s);
        assert_same(&s, &was);
        assert_eq!(s.doc.history.last().unwrap().entries.last().unwrap().params["side"]["with_faces"], right, "{bad:?}");
    }
}

/// A ring's cap edge that points the other way after a bigger revolve, and runs the same way along its faces, is another
/// edge: the link lets go instead of turning the line round.
#[test]
fn a_rings_cap_edge_lets_go_instead_of_turning_its_line_round() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xz"})).unwrap();
    closed(&mut s, &[[10.0, 0.0], [20.0, 0.0], [20.0, 15.0], [10.0, 15.0]]);
    let profile = s.active_sketch.unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("revolve", &json!({"sketch": profile.0, "region": 0, "axis": "v", "angle": 90})).unwrap();
    s.execute("sketch", &json!({"origin": [0, -80, 0], "normal": FRONT, "x_dir": [1, 0, 0]})).unwrap();
    s.execute("line", &json!({"a": [60, 5], "b": [75, 30]})).unwrap();
    let edge = edges_where(&s, 0, |p| (p[0] - 20.0).abs() < 1e-3 && p[1].abs() < 1e-3)[0];
    side_angle(&mut s, 0, edge, 30.0).unwrap();
    let from = heading(&s, 0);
    change(&mut s, 1, json!({"angle": 200}));
    let off = off_turn(&s, 0, from, 0.0);
    assert!(off < 1e-2 || links(&s) == 0, "from {from} to {}, {} links", heading(&s, 0), links(&s));
}

/// World (x, z) of the points where the open sketch's plane, square to y, cuts the bodies' edges.
fn crossings_xz(s: &Session) -> Vec<DVec2> {
    let plane = s.active_sketch().unwrap().plane;
    let found = crate::links::crossings_on(s, &s.doc.bodies, &plane);
    found.iter().map(|c| plane.to_world(c.at)).map(|w| DVec2::new(w.x, w.z)).collect()
}

fn assert_each_once(found: &[DVec2], want: &[[f64; 2]]) {
    assert_eq!(found.len(), want.len(), "{found:?}");
    for w in want {
        assert_eq!(found.iter().filter(|p| p.distance(DVec2::from(*w)) < 1e-6).count(), 1, "{w:?} in {found:?}");
    }
}

#[test]
fn a_plane_through_a_board_crosses_its_edges() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
    let want = [[-200.0, 0.0], [200.0, 0.0], [-200.0, 20.0], [200.0, 20.0], [45.0, 0.0], [55.0, 0.0], [45.0, 20.0], [55.0, 20.0]];
    assert_each_once(&crossings_xz(&s), &want);
}

#[test]
fn a_plane_through_a_cylinder_crosses_its_rims() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 20, "height": 20})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
    assert_each_once(&crossings_xz(&s), &[[-10.0, 0.0], [10.0, 0.0], [-10.0, 20.0], [10.0, 20.0]]);
}

#[test]
fn an_edge_that_ends_on_the_plane_or_lies_in_it_has_no_crossing() {
    let mut s = session();
    board(&mut s);
    let plane = s.active_sketch().unwrap().plane;
    assert!(crate::links::crossings_on(&s, &s.doc.bodies, &plane).is_empty());
}

/// A plate 5 high from a closed profile drawn on the ground by `draw`, then a sketch on the plane through `origin`
/// square to `normal`.
fn plate_cut_by(draw: impl Fn(&mut Session), origin: [f64; 3], normal: [f64; 3]) -> Session {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    draw(&mut s);
    s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 5})).unwrap();
    s.execute("sketch", &json!({"origin": origin, "normal": normal})).unwrap();
    s
}

/// The crossings on the open sketch's plane, in the world.
fn crossings_world(s: &Session) -> Vec<(DVec3, u32)> {
    let plane = s.active_sketch().unwrap().plane;
    crate::links::crossings_on(s, &s.doc.bodies, &plane).iter().map(|c| (plane.to_world(c.at), c.edge)).collect()
}

fn slot(s: &mut Session) {
    s.execute("slot", &json!({"a": [0, 0], "b": [30, 0], "radius": 10})).unwrap();
}

#[test]
fn a_plane_through_a_slots_end_crosses_only_the_near_arc() {
    let s = plate_cut_by(slot, [-5.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    let found: Vec<DVec2> = crossings_world(&s).iter().map(|(w, _)| DVec2::new(w.y, w.z)).collect();
    let y = 75f64.sqrt();
    assert_each_once(&found, &[[-y, 0.0], [y, 0.0], [-y, 5.0], [y, 5.0]]);
}

/// The slot's left arc runs from (0, 10) round to (0, -10); the plane x - y/2 = -5 meets it at that end and at (-8, -6).
#[test]
fn an_arc_ending_on_the_plane_crosses_it_only_elsewhere() {
    let s = plate_cut_by(slot, [0.0, 10.0, 0.0], [2.0, -1.0, 0.0]);
    let found: Vec<DVec3> = crossings_world(&s).iter().map(|(w, _)| *w).collect();
    assert_eq!(found.len(), 2, "{found:?}");
    for z in [0.0, 5.0] {
        assert_eq!(found.iter().filter(|w| w.distance(DVec3::new(-8.0, -6.0, z)) < 1e-6).count(), 1, "{found:?}");
    }
}

/// A free-form edge is crossed between its samples: a spline arch, closed by a line, cut through its top.
#[test]
fn a_plane_crosses_a_free_form_edge_between_its_samples() {
    let arch = |s: &mut Session| {
        s.execute("spline", &json!({"points": [[0, 0], [5, 5], [10, 8], [15, 5], [20, 0]]})).unwrap();
        s.execute("line", &json!({"a": [20, 0], "b": [0, 0]})).unwrap();
    };
    let s = plate_cut_by(arch, [10.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    let found = crossings_world(&s);
    let shape = &s.doc.bodies[0].shape;
    let free: Vec<DVec3> = found
        .iter()
        .filter(|(_, edge)| matches!(s.kernel.edge_curve(shape, *edge), Ok(shapecraft_kernel::EdgeCurve::Other { .. })))
        .map(|(w, _)| *w)
        .collect();
    assert_eq!((found.len(), free.len()), (4, 2), "{found:?}");
    for z in [0.0, 5.0] {
        assert!(free.iter().any(|w| w.distance(DVec3::new(10.0, 8.0, z)) < 1e-2), "{free:?}");
        assert!(found.iter().any(|(w, _)| w.distance(DVec3::new(10.0, 0.0, z)) < 1e-6), "{found:?}");
    }
}

/// An ellipse's rim is a closed free-form edge: cut along either axis, it crosses the plane at both ends of that axis,
/// its seam among them, at both heights.
#[test]
fn a_closed_free_form_edge_is_crossed_at_its_seam_too() {
    let ellipse = |s: &mut Session| drop(s.execute("ellipse", &json!({"center": [0, 0], "rx": 20, "ry": 10})).unwrap());
    for (normal, x, y) in [([0.0, 1.0, 0.0], 20.0, 0.0), ([1.0, 0.0, 0.0], 0.0, 10.0)] {
        let s = plate_cut_by(ellipse, [0.0, 0.0, 0.0], normal);
        let found: Vec<DVec3> = crossings_world(&s).iter().map(|(w, _)| *w).collect();
        assert_eq!(found.len(), 4, "{normal:?}: {found:?}");
        for w in [[x, y, 0.0], [-x, -y, 0.0], [x, y, 5.0], [-x, -y, 5.0]] {
            assert!(found.iter().any(|p| p.distance(DVec3::from(w)) < 1e-2), "{w:?} in {found:?}");
        }
    }
}

/// A sampled curve that dips to the plane at one sample and turns back crosses it there once, not once per side.
#[test]
fn a_sample_on_the_plane_between_two_below_is_one_crossing() {
    let plane = shapecraft_doc::SketchPlane { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Y };
    let points = vec![DVec3::new(0.0, 0.0, -1.0), DVec3::new(1.0, 0.0, 0.0), DVec3::new(2.0, 0.0, -1.0)];
    let found = crate::links::crossings_of(&shapecraft_kernel::EdgeCurve::Other { points }, &plane);
    assert_eq!(found, [DVec2::new(1.0, 0.0)]);
}

/// `project` with "linked" for the board's left side.
fn project_linked(s: &mut Session, edge: u32) -> crate::Result<crate::Outcome> {
    let body = s.doc.bodies[0].id;
    s.execute("project", &json!({"edges": [{"body": body.0, "edge": edge}], "linked": true}))
}

#[test]
fn project_linked_brings_a_side_in_once() {
    let mut s = session();
    sketch_across(&mut s);
    let edge = left_edge(&s);
    for _ in 0..2 {
        assert_eq!(project_linked(&mut s, edge).unwrap().value["entity"], 0);
    }
    assert_eq!((s.active_sketch().unwrap().entities.len(), linked(&s)), (1, vec![0]));
    let [a, b] = span(&s, 0);
    assert!(a.x == b.x && (a.x + 200.0).abs() < 1e-6 && (a.y.min(b.y), a.y.max(b.y)) == (0.0, 20.0), "{a} {b}");
    grow(&mut s);
    no_errors(&s);
    assert_eq!(linked(&s), vec![0]);
    assert!(span(&s, 0).iter().all(|p| (p.x + 250.0).abs() < 1e-6), "{:?}", span(&s, 0));
    // Without "linked": a free copy.
    let body = s.doc.bodies[0].id;
    s.execute("project", &json!({"edges": [{"body": body.0, "edge": left_edge(&s)}]})).unwrap();
    assert_eq!((s.active_sketch().unwrap().entities.len(), linked(&s)), (2, vec![0]));
    // Refused: a face, two edges, an edge seen end-on.
    let face = top_face(&mut s);
    assert!(s.execute("project", &json!({"faces": [{"body": body.0, "face": face}], "linked": true})).is_err());
    let two = json!([{"body": body.0, "edge": left_edge(&s)}, {"body": body.0, "edge": front_edge(&s, 0.0)}]);
    assert!(s.execute("project", &json!({"edges": two, "linked": true})).is_err());
    let end_on = edges_where(&s, 0, |p| p[0] < -199.0 && (p[2] - 20.0).abs() < 1e-3)[0];
    assert!(project_linked(&mut s, end_on).is_err());
    assert_eq!(s.active_sketch().unwrap().entities.len(), 2);
}

#[test]
fn project_linked_refuses_an_edge_on_the_plane() {
    let mut s = session();
    board(&mut s);
    let on = top_left_edge(&s);
    assert!(project_linked(&mut s, on).is_err());
    assert!(s.active_sketch().unwrap().entities.is_empty());
}

#[test]
fn an_end_drawn_on_a_linked_side_slides_along_it() {
    let mut s = session();
    let sketch = sketch_across(&mut s);
    let edge = left_edge(&s);
    project_linked(&mut s, edge).unwrap();
    s.execute("line", &json!({"a": [-200, 5], "b": [-150, 40], "hold": true})).unwrap();
    let held = |s: &Session| {
        let sk = s.active_sketch().unwrap();
        sk.constraints.iter().any(|c| c.elements().contains(&Element::Point { entity: 1, index: 0 }) && c.entities().contains(&0))
    };
    assert!(held(&s));
    // Pulled away from the side, it slides along it.
    let line = json!({"type": "line", "a": [-190, 12], "b": [-150, 40]});
    s.execute("set_entity", &json!({"sketch": sketch.0, "entity": 1, "value": line})).unwrap();
    let a = end_uv(&s, 1, 0);
    assert!((a.x + 200.0).abs() < 1e-6 && (a.y - 5.0).abs() > 1.0, "{a}");
    // The board gets thicker, then longer: the end keeps to the side.
    edit_first_step(&mut s, json!({"height": 30}));
    assert!(held(&s));
    let [p, q] = span(&s, 0);
    assert!((p.y.min(q.y), p.y.max(q.y)) == (0.0, 30.0), "{p} {q}");
    assert!((end_uv(&s, 1, 0).x + 200.0).abs() < 1e-6, "{}", end_uv(&s, 1, 0));
    grow(&mut s);
    assert!(held(&s));
    assert!((end_uv(&s, 1, 0).x + 250.0).abs() < 1e-6, "{}", end_uv(&s, 1, 0));
}

/// An end dropped on a side off the plane, as the app sends it: the side comes in, the end is dropped there with "hold"
/// and held on the linked line. A rebuild keeps it on the side.
#[test]
fn an_end_dropped_on_a_linked_side_stays_on_it_when_rebuilt() {
    let mut s = session();
    let sketch = sketch_across(&mut s);
    s.execute("line", &json!({"a": [-150, 8], "b": [-120, 30]})).unwrap();
    let edge = left_edge(&s);
    assert_eq!(project_linked(&mut s, edge).unwrap().value["entity"], 1);
    let line = json!({"type": "line", "a": [-200, 8], "b": [-120, 30]});
    s.execute("set_entity", &json!({"sketch": sketch.0, "entities": [[0, line]], "keep_sizes": true, "hold": [0, 0]})).unwrap();
    let on = [Element::Point { entity: 0, index: 0 }, Element::Segment { entity: 1, index: 0 }];
    s.execute("constrain", &json!({"sketch": sketch.0, "kind": "coincident", "elements": on})).unwrap();
    let held = |s: &Session| {
        let sk = s.active_sketch().unwrap();
        sk.constraints.iter().any(|c| c.elements().contains(&on[0]) && c.entities().contains(&1))
    };
    assert!(held(&s));
    assert_uv(&s, 0, 0, -200.0, 8.0);
    edit_first_step(&mut s, json!({"height": 30}));
    assert!(held(&s) && linked(&s) == vec![1]);
    assert!((end_uv(&s, 0, 0).x + 200.0).abs() < 1e-6, "{}", end_uv(&s, 0, 0));
    grow(&mut s);
    assert!(held(&s) && linked(&s) == vec![1]);
    assert!((end_uv(&s, 0, 0).x + 250.0).abs() < 1e-6, "{}", end_uv(&s, 0, 0));
}

#[test]
fn an_end_on_a_holes_center_links_and_follows_it() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_on_top(&mut s);
    draw(&mut s, [50.0, 0.0], [90.0, 40.0]);
    assert!(matches!(links_of(&s, 0, 0)[..], [Constraint::Coincident { b: Element::BodyPoint { at: BodySpot::Center, .. }, .. }]));
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 1, "params": {"at": [80, 0, -5]}})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_end(&s, 0, 0, 80.0, 0.0);
    assert_eq!(links(&s), 1);
}

/// A line from world (x, z) `a` to `b` on the open sketch's plane, square to y, drawn with "hold".
fn draw_xz(s: &mut Session, a: [f64; 2], b: [f64; 2]) {
    let pl = s.active_sketch().unwrap().plane;
    let (a, b) = (pl.to_local(DVec3::new(a[0], 0.0, a[1])), pl.to_local(DVec3::new(b[0], 0.0, b[1])));
    s.execute("line", &json!({"a": [a.x, a.y], "b": [b.x, b.y], "hold": true})).unwrap();
}

/// End `index` of line `k` is at world (x, z).
fn assert_end_xz(s: &Session, k: usize, index: usize, x: f64, z: f64) {
    let sk = s.active_sketch().unwrap();
    let w = sk.plane.to_world(points(&sk.entities[k])[index]);
    assert!(DVec2::new(w.x, w.z).distance(DVec2::new(x, z)) < 1e-4, "line {k}, end {index}: {w:?}, not ({x}, {z})");
}

#[test]
fn an_end_on_a_crossing_links_and_follows_it() {
    let mut s = session();
    sketch_across(&mut s);
    draw_xz(&mut s, [-200.0, 20.0], [-100.0, 60.0]);
    assert!(matches!(links_of(&s, 0, 0)[..], [Constraint::Coincident { b: Element::BodyPoint { at: BodySpot::Crossing, .. }, .. }]));
    grow(&mut s);
    assert_end_xz(&s, 0, 0, -250.0, 20.0);
    assert_eq!(links(&s), 1);
}

#[test]
fn a_link_stays_on_its_side_of_a_round_edge() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
    draw_xz(&mut s, [55.0, 20.0], [100.0, 60.0]);
    assert!(matches!(links_of(&s, 0, 0)[..], [Constraint::Coincident { b: Element::BodyPoint { at: BodySpot::Crossing, .. }, .. }]));
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 1, "params": {"at": [80, 0, -5]}})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_end_xz(&s, 0, 0, 85.0, 20.0);
    assert_eq!(links(&s), 1);
}

#[test]
fn an_end_on_a_removed_holes_center_lets_go() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    // (On a plane of its own: a sketch on the top would move with the face's middle.)
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
    draw(&mut s, [50.0, 0.0], [90.0, 40.0]);
    assert_eq!(links(&s), 1);
    turn_step_1(&mut s, false);
    no_errors(&s);
    assert_eq!(links(&s), 0);
    assert_end(&s, 0, 0, 50.0, 0.0);
}

#[test]
fn an_unlinked_center_stays_unlinked() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    let id = sketch_on_top(&mut s);
    draw(&mut s, [50.0, 0.0], [90.0, 40.0]);
    assert_eq!(links(&s), 1);
    s.selection = vec![shapecraft_doc::Pick::SketchPoint { sketch: id, entity: 0, index: 0 }];
    assert_eq!(s.execute("disconnect", &json!({})).unwrap().value["removed"], 1);
    assert_eq!(links(&s), 0);
    rebuild_unchanged(&mut s);
    assert_eq!(links(&s), 0);
}

#[test]
fn a_corner_or_middle_wins_over_a_center() {
    // A block standing on the board, which comes before it, with its corner or the middle of its front edge on the hole's center.
    for (at, length) in [(75.0, 50.0), (50.0, 10.0)] {
        let mut s = session();
        holed_board(&mut s, &[50.0]);
        solid(&mut s, json!({"kind": "box", "at": [at, 25, 20], "length": length, "width": 50, "height": 10}));
        assert_eq!(s.doc.bodies.len(), 2);
        s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
        draw(&mut s, [50.0, 0.0], [20.0, -40.0]);
        let found = links_of(&s, 0, 0);
        let want = if length > 20.0 {
            matches!(found[..], [Constraint::Coincident { b: Element::BodyCorner { .. }, .. }])
        } else {
            matches!(found[..], [Constraint::Midpoint { .. }])
        };
        assert!(want, "{found:?}");
    }
}

#[test]
fn an_end_dropped_on_a_crossing_links_and_stays_on_its_side() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
    let id = s.active_sketch.unwrap();
    let pl = s.active_sketch().unwrap().plane;
    let at = |x: f64, z: f64| pl.to_local(DVec3::new(x, 0.0, z));
    let (a, b) = (at(120.0, 40.0), at(100.0, 60.0));
    s.execute("line", &json!({"a": [a.x, a.y], "b": [b.x, b.y], "hold": true})).unwrap();
    assert_eq!(links(&s), 0);
    let a = at(55.0, 20.0);
    let value = json!({"type": "line", "a": [a.x, a.y], "b": [b.x, b.y]});
    s.execute("set_entity", &json!({"sketch": id.0, "entity": 0, "value": value, "hold": [0, 0]})).unwrap();
    assert!(matches!(links_of(&s, 0, 0)[..], [Constraint::Coincident { b: Element::BodyPoint { at: BodySpot::Crossing, .. }, .. }]));
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 1, "params": {"at": [80, 0, -5]}})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_end_xz(&s, 0, 0, 85.0, 20.0);
    assert_eq!(links(&s), 1);
}

/// The board with holes at x = 50 and x = -100, a sketch with an unlinked line on the plane through `origin` square to
/// `normal`, and after it a pocket cut over the hole at x = 50; the sketch is open again, in the past.
fn pocket_after_sketch(origin: [f64; 3], normal: [f64; 3]) -> Session {
    let mut s = session();
    holed_board(&mut s, &[50.0, -100.0]);
    s.execute("sketch", &json!({"origin": origin, "normal": normal})).unwrap();
    s.execute("line", &json!({"a": [150, 150], "b": [160, 170]})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    solid(&mut s, json!({"kind": "box", "at": [50, 0, 10], "length": 30, "width": 30, "height": 20, "result": "subtract"}));
    assert_eq!(s.doc.bodies.len(), 1);
    reopen(&mut s);
    assert!(s.editing_past());
    s
}

#[test]
fn a_past_sketch_links_only_to_centers_and_crossings_still_shown() {
    let mut s = pocket_after_sketch([0.0, 0.0, 20.0], [0.0, 0.0, 1.0]);
    draw(&mut s, [50.0, 0.0], [90.0, 40.0]);
    assert!(links_of(&s, 1, 0).is_empty(), "{:?}", links_of(&s, 1, 0));
    draw(&mut s, [-100.0, 0.0], [-60.0, 40.0]);
    assert!(matches!(links_of(&s, 2, 0)[..], [Constraint::Coincident { b: Element::BodyPoint { at: BodySpot::Center, .. }, .. }]));
    let mut s = pocket_after_sketch([0.0, 0.0, 0.0], [0.0, -1.0, 0.0]);
    draw_xz(&mut s, [55.0, 20.0], [100.0, 60.0]);
    assert!(links_of(&s, 1, 0).is_empty(), "{:?}", links_of(&s, 1, 0));
    draw_xz(&mut s, [-95.0, 20.0], [-60.0, 60.0]);
    assert!(matches!(links_of(&s, 2, 0)[..], [Constraint::Coincident { b: Element::BodyPoint { at: BodySpot::Crossing, .. }, .. }]));
}

#[test]
fn a_crossing_recorded_without_its_place_in_space_goes_to_the_nearest() {
    let mut s = session();
    sketch_across(&mut s);
    draw_xz(&mut s, [-200.0, 20.0], [-100.0, 60.0]);
    let line = s.doc.history.last_mut().unwrap().entries.iter_mut().find(|e| e.command == "line").unwrap();
    assert!(line.params.as_object_mut().unwrap().remove("crossings").is_some());
    grow(&mut s);
    assert_end_xz(&s, 0, 0, -250.0, 20.0);
    assert_eq!(links(&s), 1);
}

#[test]
fn a_crossing_is_found_again_on_a_hidden_body() {
    let mut s = session();
    sketch_across(&mut s);
    let body = s.doc.bodies[0].id;
    draw_xz(&mut s, [-200.0, 20.0], [-100.0, 60.0]);
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("show_hide", &json!({"items": [body], "visible": false})).unwrap();
    // The body is hidden before the sketch is made now.
    let hide = s.doc.history.len() - 1;
    s.execute("move_step", &json!({"step": hide, "before": 1})).unwrap();
    assert!(!s.doc.body(body).unwrap().visible);
    assert_eq!(s.doc.sketches[0].constraints.iter().filter(|c| c.on_body()).count(), 1);
}

#[test]
fn a_later_bodys_corner_wins_over_an_edge() {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    // A block standing on the board's front edge, its corner partway along it.
    let block = solid(&mut s, json!({"kind": "box", "at": [75, -75, 20], "length": 50, "width": 50, "height": 10}));
    assert_eq!(s.doc.bodies.len(), 2);
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
    draw(&mut s, [50.0, -100.0], [20.0, -40.0]);
    let found = links_of(&s, 0, 0);
    assert!(matches!(found[..], [Constraint::Coincident { b: Element::BodyCorner { body, .. }, .. }] if body == block), "{found:?}");
}

#[test]
fn a_crossing_keeps_its_side_when_its_edge_is_numbered_anew() {
    let mut s = session();
    holed_board(&mut s, &[-100.0, 50.0]);
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
    draw_xz(&mut s, [55.0, 20.0], [100.0, 60.0]);
    let edge = |s: &Session| match links_of(s, 0, 0)[..] {
        [Constraint::Coincident { b: Element::BodyPoint { edge, .. }, .. }] => edge,
        _ => panic!("{:?}", links_of(s, 0, 0)),
    };
    let was = edge(&s);
    // Without the first hole the edges get other numbers; then the second hole moves.
    turn_step_1(&mut s, false);
    assert_ne!(edge(&s), was, "the edge has another number now");
    assert_end_xz(&s, 0, 0, 55.0, 20.0);
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 2, "params": {"at": [80, 0, -5]}})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_end_xz(&s, 0, 0, 85.0, 20.0);
}

/// Links the sketch point `el` to the body point under it.
fn link_point(s: &mut Session, el: Element) -> crate::Result<crate::Outcome> {
    s.execute("constrain", &json!({"kind": "coincident", "elements": [el], "on_body": true}))
}

/// A sketch on a fixed plane at z = 20, where (u, v) is world (x, y), with a circle of radius 8 at (x, y).
fn circle_on_plane(s: &mut Session, x: f64, y: f64) {
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
    s.execute("circle", &json!({"center": [x, y], "radius": 8})).unwrap();
}

/// Circle 0's center in the world, and its radius.
fn circle_0(s: &Session) -> (DVec3, f64) {
    let sk = s.active_sketch().unwrap();
    let SketchEntity::Circle { center, radius } = sk.entities[0] else { panic!("{:?}", sk.entities[0]) };
    (sk.plane.to_world(center), radius)
}

fn assert_circle_at(s: &Session, at: DVec3) {
    let (center, radius) = circle_0(s);
    assert!(center.distance(at) < 1e-4, "center {center:?}, not {at:?}");
    assert!((radius - 8.0).abs() < 1e-6, "radius {radius}");
}

fn refused(r: crate::Result<crate::Outcome>) {
    assert!(matches!(&r, Err(crate::EngineError::NotAvailable(m)) if m == "no body point there"), "{:?}", r.map(|o| o.value));
}

#[test]
fn a_center_links_to_the_body_point_under_it() {
    // A hole's center: the hole moves.
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    circle_on_plane(&mut s, 50.0, 0.0);
    link_point(&mut s, center_of(0)).unwrap();
    assert!(matches!(links_of(&s, 0, 0)[..], [Constraint::Coincident { b: Element::BodyPoint { at: BodySpot::Center, .. }, .. }]));
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 1, "params": {"at": [80, 0, -5]}})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_eq!(links(&s), 1);
    assert_circle_at(&s, DVec3::new(80.0, 0.0, 20.0));

    // A corner and an edge's middle: the board grows.
    for (at, change, now) in [
        ([-200.0, -100.0], json!({"length": 500}), DVec3::new(-250.0, -100.0, 20.0)),
        ([0.0, -100.0], json!({"width": 300}), DVec3::new(0.0, -150.0, 20.0)),
    ] {
        let mut s = session();
        solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
        circle_on_plane(&mut s, at[0], at[1]);
        link_point(&mut s, center_of(0)).unwrap();
        let found = links_of(&s, 0, 0);
        let want = if at[0] < 0.0 {
            matches!(found[..], [Constraint::Coincident { b: Element::BodyCorner { .. }, .. }])
        } else {
            matches!(found[..], [Constraint::Midpoint { b: Element::BodyEdge { .. }, .. }])
        };
        assert!(want, "{found:?}");
        edit_first_step(&mut s, change);
        assert_eq!(links(&s), 1);
        assert_circle_at(&s, now);
    }

    // Where the plane cuts an edge: the board grows.
    let mut s = session();
    sketch_across(&mut s);
    let c = s.active_sketch().unwrap().plane.to_local(DVec3::new(-200.0, 0.0, 20.0));
    s.execute("circle", &json!({"center": c.to_array(), "radius": 8})).unwrap();
    link_point(&mut s, center_of(0)).unwrap();
    assert!(matches!(links_of(&s, 0, 0)[..], [Constraint::Coincident { b: Element::BodyPoint { at: BodySpot::Crossing, .. }, .. }]));
    grow(&mut s);
    assert_eq!(links(&s), 1);
    assert_circle_at(&s, DVec3::new(-250.0, 0.0, 20.0));
}

#[test]
fn a_center_beside_a_body_point_or_along_an_edge_is_refused() {
    // Along the front edge, half a millimetre from the corner, and nowhere near the board's edges.
    for at in [[-150.0, -100.0], [-199.5, -100.0], [-100.0, 0.0]] {
        let mut s = session();
        solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
        circle_on_plane(&mut s, at[0], at[1]);
        refused(link_point(&mut s, center_of(0)));
        assert_eq!(links(&s), 0);
        assert_circle_at(&s, DVec3::new(at[0], at[1], 20.0));
    }
}

#[test]
fn a_held_center_is_not_linked_again() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    circle_on_plane(&mut s, 50.0, 0.0);
    link_point(&mut s, center_of(0)).unwrap();
    refused(link_point(&mut s, center_of(0)));
    assert_eq!(links(&s), 1);
    // Nor one locked where it is.
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    circle_on_plane(&mut s, 50.0, 0.0);
    s.execute("constrain", &json!({"kind": "lock", "entities": [], "elements": [center_of(0)]})).unwrap();
    refused(link_point(&mut s, center_of(0)));
    assert_eq!(links(&s), 0);
}

#[test]
fn a_deleted_center_link_stays_deleted() {
    let circle = |s: &mut Session| {
        s.execute("circle", &json!({"center": [50, 0], "radius": 8})).unwrap();
        center_of(0)
    };
    let rectangle = |s: &mut Session| {
        s.execute("rectangle", &json!({"corner": [40, -10], "opposite": [60, 10]})).unwrap();
        Element::Center { lines: [0, 1, 2, 3] }
    };
    for shape in [circle, rectangle] {
        let mut s = session();
        holed_board(&mut s, &[50.0]);
        s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
        let center = shape(&mut s);
        link_point(&mut s, center).unwrap();
        assert_eq!(links(&s), 1);
        let index = s.active_sketch().unwrap().constraints.iter().position(Constraint::on_body).unwrap();
        s.execute("delete_constraint", &json!({"index": index})).unwrap();
        assert_eq!(links(&s), 0);
        s.execute("exit_sketching", &json!({})).unwrap();
        s.execute("edit_step", &json!({"step": 1, "params": {"at": [80, 0, -5]}})).unwrap();
        no_errors(&s);
        reopen(&mut s);
        assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
        // The link moved it before it was deleted.
        let sk = s.active_sketch().unwrap();
        let at = sk.plane.to_world(shapecraft_doc::constraints::point_of(&sk.entities, center).unwrap());
        assert!(at.distance(DVec3::new(80.0, 0.0, 20.0)) < 1e-4, "{at:?}");
    }
}

#[test]
fn a_center_on_a_holes_rim_already_is_not_linked_again() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    let id = sketch_on_top(&mut s);
    s.execute("circle", &json!({"center": uv(&s, 50.0, 0.0).to_array(), "radius": 8})).unwrap();
    let rim = edges_where(&s, 0, |p| (p[0] - 50.0).hypot(p[1]) < 5.01 && (p[2] - 20.0).abs() < 1e-3)[0];
    s.selection = vec![
        shapecraft_doc::Pick::SketchEntity { sketch: id, entity: 0 },
        shapecraft_doc::Pick::Edge { body: s.doc.bodies[0].id, edge: rim },
    ];
    s.execute("constrain", &json!({"kind": "concentric"})).unwrap();
    assert_eq!(links(&s), 1);
    refused(link_point(&mut s, center_of(0)));
    assert_eq!(links(&s), 1);
    // A rectangle's middle held on an edge's middle.
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
    s.execute("rectangle", &json!({"corner": [-10, -110], "opposite": [10, -90]})).unwrap();
    let middle = Element::Center { lines: [0, 1, 2, 3] };
    link_point(&mut s, middle).unwrap();
    assert!(matches!(s.active_sketch().unwrap().constraints.last(), Some(Constraint::Midpoint { .. })));
    refused(link_point(&mut s, middle));
    assert_eq!(links(&s), 1);
}

#[test]
fn a_center_on_a_removed_holes_center_lets_go() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    circle_on_plane(&mut s, 50.0, 0.0);
    link_point(&mut s, center_of(0)).unwrap();
    turn_step_1(&mut s, false);
    assert_eq!(links(&s), 0);
    assert_circle_at(&s, DVec3::new(50.0, 0.0, 20.0));
    turn_step_1(&mut s, true);
    assert_eq!(links(&s), 1);
}

#[test]
fn a_linked_center_is_saved_and_loaded() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    circle_on_plane(&mut s, 50.0, 0.0);
    link_point(&mut s, center_of(0)).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    assert_eq!(file_version(&mut s, "center"), 9);
    let mut loaded = saved_and_loaded(&mut s, "center");
    reopen(&mut loaded);
    assert_eq!(links(&loaded), 1);
    loaded.execute("exit_sketching", &json!({})).unwrap();
    loaded.execute("edit_step", &json!({"step": 1, "params": {"at": [80, 0, -5]}})).unwrap();
    no_errors(&loaded);
    reopen(&mut loaded);
    assert_eq!(links(&loaded), 1);
    assert_circle_at(&loaded, DVec3::new(80.0, 0.0, 20.0));
}

#[test]
fn a_disconnected_rectangle_middle_stays_free() {
    for picked in [false, true] {
        let mut s = session();
        holed_board(&mut s, &[50.0]);
        s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
        let id = s.active_sketch.unwrap();
        s.execute("rectangle", &json!({"corner": [40, -10], "opposite": [60, 10]})).unwrap();
        link_point(&mut s, Element::Center { lines: [0, 1, 2, 3] }).unwrap();
        let before = s.active_sketch().unwrap().entities.clone();
        let freed = if picked {
            s.selection = vec![shapecraft_doc::Pick::SketchCenter { sketch: id, entity: 2 }];
            s.execute("disconnect", &json!({})).unwrap()
        } else {
            s.execute("disconnect", &json!({"centers": [[3, 2, 1, 0]]})).unwrap()
        };
        assert_eq!(freed.value["removed"], 1);
        assert_eq!(links(&s), 0);
        assert_eq!(s.active_sketch().unwrap().entities, before);
        rebuild_unchanged(&mut s);
        assert_eq!(links(&s), 0);
    }
}

/// A sketch on a fixed plane at z = 20, where (u, v) is world (x, y).
fn sketch_at_20(s: &mut Session) -> ItemId {
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
    s.active_sketch.unwrap()
}

/// A 400 x 200 x 20 board with its top's middle at (100, 0, 20), off the origin (step 0).
fn board_off_middle(s: &mut Session) -> ItemId {
    solid(s, json!({"kind": "box", "at": [100, 0, 0], "length": 400, "width": 200, "height": 20}))
}

/// The middles of body 0's faces on the open sketch's plane, in the world, by face.
fn face_middles(s: &Session) -> Vec<(u32, DVec2)> {
    let plane = s.active_sketch().unwrap().plane;
    let world = |p: DVec2| {
        let w = plane.to_world(p);
        DVec2::new(w.x, w.y)
    };
    crate::links::face_centers_on(&s.doc.bodies[0], &plane).into_iter().map(|(f, p)| (f, world(p))).collect()
}

/// The middle of body 0's top face, in the world.
fn top_middle(s: &mut Session) -> DVec2 {
    let face = u32::try_from(top_face(s)).unwrap();
    face_middles(s).into_iter().find(|(f, _)| *f == face).unwrap().1
}

/// The face that end `index` of line 0 is linked to the middle of.
fn linked_face_of(s: &Session, index: u32) -> u32 {
    match links_of(s, 0, index)[..] {
        [Constraint::Coincident { b: Element::BodyFace { face, .. }, .. }] => face,
        _ => panic!("{:?}", links_of(s, 0, index)),
    }
}

fn linked_face(s: &Session) -> u32 {
    linked_face_of(s, 0)
}

#[test]
fn an_end_or_center_on_a_faces_center_links_and_follows_it() {
    let mut s = session();
    board_off_middle(&mut s);
    sketch_at_20(&mut s);
    draw(&mut s, [100.0, 0.0], [160.0, 30.0]);
    assert_eq!(u64::from(linked_face(&s)), top_face(&mut s));
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 0, "params": {"at": [30, 40, 0]}})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_end(&s, 0, 0, 30.0, 40.0);
    assert_eq!(links(&s), 1);

    let mut s = session();
    board_off_middle(&mut s);
    sketch_at_20(&mut s);
    s.execute("circle", &json!({"center": [100, 0], "radius": 8})).unwrap();
    link_point(&mut s, center_of(0)).unwrap();
    assert!(matches!(links_of(&s, 0, 0)[..], [Constraint::Coincident { b: Element::BodyFace { .. }, .. }]));
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": 0, "params": {"at": [30, 40, 0]}})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_eq!(links(&s), 1);
    assert_circle_at(&s, DVec3::new(30.0, 40.0, 20.0));
}

#[test]
fn the_origin_wins_over_a_faces_center_there() {
    // The board's top has its middle on the origin.
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    sketch_at_20(&mut s);
    s.execute("circle", &json!({"center": [0, 0], "radius": 8})).unwrap();
    assert_eq!(origin_holds(&s), 1);
    refused(link_point(&mut s, center_of(0)));
    assert_eq!((origin_holds(&s), links(&s)), (1, 0));
    // A line's end drawn there with "hold" stays on the origin too.
    draw(&mut s, [0.0, 0.0], [60.0, 30.0]);
    assert_eq!((origin_holds(&s), links(&s)), (2, 0));
    // The face's middle is still a point there.
    assert!(face_middles(&s).iter().any(|(_, p)| p.length() < 1e-6), "{:?}", face_middles(&s));
}

#[test]
fn the_origin_wins_over_a_faces_center_a_hair_off_it() {
    // The board's top has its middle 0.0001 off the origin, well inside the reach of a link.
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0.0001, 0, 0], "length": 400, "width": 200, "height": 20}));
    sketch_at_20(&mut s);
    s.execute("circle", &json!({"center": [0, 0], "radius": 8})).unwrap();
    assert_eq!(origin_holds(&s), 1);
    refused(link_point(&mut s, center_of(0)));
    assert_eq!((origin_holds(&s), links(&s)), (1, 0));
    assert!(face_middles(&s).iter().any(|(_, p)| (p.length() - 1e-4).abs() < 1e-5), "{:?}", face_middles(&s));
}

#[test]
fn a_faces_center_link_follows_a_new_hole() {
    let mut s = session();
    board_off_middle(&mut s);
    solid(&mut s, json!({"kind": "cylinder", "at": [150, 0, -5], "diameter": 10, "height": 40, "result": "subtract"}));
    s.execute("suppress_step", &json!({"step": 1, "suppressed": true})).unwrap();
    sketch_at_20(&mut s);
    draw(&mut s, [100.0, 0.0], [160.0, 30.0]);
    let was = linked_face(&s);
    turn_step_1(&mut s, true);
    assert_eq!(links(&s), 1);
    let now = linked_face(&s);
    assert_ne!(now, was, "the cut gives the top another number");
    assert_eq!(u64::from(now), top_face(&mut s));
    let middle = top_middle(&mut s);
    // The hole, 10 wide at x = 150, pulls the face's middle about 0.049 the other way.
    assert!((middle.x - 100.0 + 0.049).abs() < 2e-3 && middle.y.abs() < 1e-4, "{middle:?}");
    assert_end(&s, 0, 0, middle.x, middle.y);
}

#[test]
fn a_link_to_a_removed_face_lets_go() {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    // A block beside the board, its top level with the board's.
    solid(&mut s, json!({"kind": "box", "at": [300, 0, 0], "length": 50, "width": 50, "height": 20}));
    assert_eq!(s.doc.bodies.len(), 2);
    sketch_at_20(&mut s);
    draw(&mut s, [300.0, 0.0], [260.0, 30.0]);
    assert!(matches!(links_of(&s, 0, 0)[..], [Constraint::Coincident { b: Element::BodyFace { .. }, .. }]));
    turn_step_1(&mut s, false);
    no_errors(&s);
    assert_eq!(links(&s), 0);
    assert_end(&s, 0, 0, 300.0, 0.0);
}

/// The step that drew line 0, with its faces and edges.
fn line_step(s: &Session) -> shapecraft_doc::LogEntry {
    s.doc.history.iter().flat_map(|h| &h.entries).find(|e| e.command == "line").unwrap().clone()
}

#[test]
fn a_link_to_a_face_gone_from_its_body_lets_go() {
    let mut s = session();
    // A pointed cone and a block on it (step 1): the block's top is the body's only face looking up.
    solid(&mut s, json!({"kind": "cone", "at": [100, 0, 0], "base_diameter": 40, "top_diameter": 0, "height": 15}));
    solid(&mut s, json!({"kind": "box", "at": [100, 0, 10], "length": 50, "width": 50, "height": 10, "result": "union"}));
    assert_eq!(s.doc.bodies.len(), 1);
    sketch_at_20(&mut s);
    draw(&mut s, [100.0, 0.0], [160.0, 30.0]);
    let face = linked_face(&s);
    turn_step_1(&mut s, false);
    no_errors(&s);
    assert_eq!(s.doc.bodies.len(), 1, "the body stays");
    assert_eq!(links(&s), 0);
    assert_end(&s, 0, 0, 100.0, 0.0);
    // No face of the cone passes for the block's top.
    let (_, lost) = crate::refs::remap(&s, &mut line_step(&s));
    assert_eq!(lost.into_iter().collect::<Vec<_>>(), [(s.doc.bodies[0].id, face)]);
}

#[test]
fn a_lost_face_whose_number_another_face_took_gets_a_free_one() {
    let mut s = session();
    // A groove across the board's middle (step 1) parts its top in two.
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 10], "length": 20, "width": 300, "height": 20, "result": "subtract"}));
    sketch_at_20(&mut s);
    let middles = face_middles(&s);
    assert_eq!(middles.len(), 2, "{middles:?}");
    draw(&mut s, middles[0].1.to_array(), middles[1].1.to_array());
    let (left, right) = (linked_face_of(&s, 0), linked_face_of(&s, 1));
    let mut entry = line_step(&s);
    let at = |entry: &shapecraft_doc::LogEntry, n: u32| entry.refs.iter().position(|r| !r.edge && r.index == n).unwrap();
    let (l, r) = (at(&entry, left), at(&entry, right));
    // As if the first face had been number 77, and the second one, which no face passes for any more, had the first's.
    entry.refs[l].index = 77;
    entry.refs[r].index = left;
    entry.refs[r].kind = "curved".into();
    let holds = entry.params["holds"].to_string();
    let (from, to) = (format!("\"face\":{left},"), format!("\"face\":{right},"));
    assert!(holds.contains(&from) && holds.contains(&to), "{holds}");
    let holds = holds.replace(&from, "\"face\":77,").replace(&to, &from);
    entry.params["holds"] = serde_json::from_str(&holds).unwrap();
    let (edges, lost) = crate::refs::remap(&s, &mut entry);
    assert!(edges.is_empty(), "{edges:?}");
    let [(_, free)] = lost.iter().copied().collect::<Vec<_>>()[..] else { panic!("{lost:?}") };
    assert!(free != left && free > 1000, "{free}");
    assert_eq!((entry.refs[l].index, entry.refs[r].index), (left, free));
    let holds = entry.params["holds"].to_string();
    assert!(holds.contains(&from) && holds.contains(&format!("\"face\":{free},")), "{holds}");
}

#[test]
fn an_unlinked_face_center_stays_unlinked() {
    let mut s = session();
    board_off_middle(&mut s);
    let id = sketch_at_20(&mut s);
    draw(&mut s, [100.0, 0.0], [160.0, 30.0]);
    assert_eq!(links(&s), 1);
    s.selection = vec![shapecraft_doc::Pick::SketchPoint { sketch: id, entity: 0, index: 0 }];
    assert_eq!(s.execute("disconnect", &json!({})).unwrap().value["removed"], 1);
    assert_eq!(links(&s), 0);
    rebuild_unchanged(&mut s);
    assert_eq!(links(&s), 0);
}

#[test]
fn a_hole_center_wins_over_a_faces_center() {
    let mut s = session();
    board_off_middle(&mut s);
    solid(&mut s, json!({"kind": "cylinder", "at": [100, 0, -5], "diameter": 10, "height": 40, "result": "subtract"}));
    sketch_at_20(&mut s);
    draw(&mut s, [100.0, 0.0], [160.0, 30.0]);
    let found = links_of(&s, 0, 0);
    assert!(matches!(found[..], [Constraint::Coincident { b: Element::BodyPoint { at: BodySpot::Center, .. }, .. }]), "{found:?}");
}

#[test]
fn a_center_on_a_corner_at_the_origin_lets_go_of_the_origin() {
    let mut s = session();
    // The board's front left corner on the origin.
    solid(&mut s, json!({"kind": "box", "at": [200, 100, 0], "length": 400, "width": 200, "height": 20}));
    sketch_at_20(&mut s);
    s.execute("circle", &json!({"center": [0, 0], "radius": 8})).unwrap();
    assert_eq!(origin_holds(&s), 1);
    link_point(&mut s, center_of(0)).unwrap();
    assert!(matches!(links_of(&s, 0, 0)[..], [Constraint::Coincident { b: Element::BodyCorner { .. }, .. }]));
    assert_eq!(origin_holds(&s), 0);
    edit_first_step(&mut s, json!({"length": 500}));
    assert_eq!((origin_holds(&s), links(&s)), (0, 1));
    assert_circle_at(&s, DVec3::new(-50.0, 0.0, 20.0));
}
