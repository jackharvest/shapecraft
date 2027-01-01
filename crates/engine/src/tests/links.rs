//! Ends drawn with "hold" on a body's edge link to it.

use glam::{DVec2, DVec3};
use serde_json::json;
use shapecraft_doc::constraints::{fully_defined, points, residuals};
use shapecraft_doc::{BodySpot, Constraint, EdgeShape, Element, ItemId, SketchEntity};

use super::{edges_where, session, top_face};
use crate::Session;

/// A 400 x 200 x 20 board around the world's middle (step 0), and a sketch open on its top.
pub(super) fn board(s: &mut Session) -> ItemId {
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    sketch_on_top(s)
}

pub(super) fn sketch_on_top(s: &mut Session) -> ItemId {
    let (body, top) = (s.doc.bodies[0].id, top_face(s));
    s.execute("sketch", &json!({"body": body.0, "face": top})).unwrap();
    s.active_sketch.unwrap()
}

/// World (x, y) on the sketch's plane, in the sketch.
pub(super) fn uv(s: &Session, x: f64, y: f64) -> DVec2 {
    let pl = s.active_sketch().unwrap().plane;
    pl.to_local(DVec3::new(x, y, pl.origin.z))
}

pub(super) fn draw(s: &mut Session, a: [f64; 2], b: [f64; 2]) {
    let (a, b) = (uv(s, a[0], a[1]), uv(s, b[0], b[1]));
    s.execute("line", &json!({"a": [a.x, a.y], "b": [b.x, b.y], "hold": true})).unwrap();
}

/// End `index` of line `k`, in the world.
fn end(s: &Session, k: usize, index: usize) -> DVec2 {
    let sk = s.active_sketch().unwrap();
    let w = sk.plane.to_world(points(&sk.entities[k])[index]);
    DVec2::new(w.x, w.y)
}

pub(super) fn links(s: &Session) -> usize {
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
fn nothing_links_without_hold_or_at_the_center() {
    let mut s = session();
    board(&mut s);
    let (a, b) = (uv(&s, -200.0, 30.0), uv(&s, -50.0, 10.0));
    s.execute("line", &json!({"a": [a.x, a.y], "b": [b.x, b.y]})).unwrap();
    assert_eq!(links(&s), 0);
    draw(&mut s, [0.0, 0.0], [50.0, 30.0]);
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

#[test]
fn body_links_stay_out_of_shapr() {
    let dir = std::env::temp_dir().join(format!("shapecraft-links-shapr-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut s = session();
    board(&mut s);
    draw(&mut s, [0.0, 100.0], [-200.0, -100.0]);
    assert_eq!(links(&s), 2);
    s.execute("exit_sketching", &json!({})).unwrap();
    s.doc.history.clear();
    s.execute("export_shapr", &json!({"path": dir.join("a.shapr")})).unwrap();
    let read = shapecraft_shapr::Project::read(&shapecraft_shapr::ShaprFile::read(&dir.join("a.shapr")).unwrap()).unwrap();
    assert!(read.sketches[0].constraints.is_empty(), "{:?}", read.sketches[0].constraints);
    let _ = std::fs::remove_dir_all(&dir);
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

pub(super) fn origin_holds(s: &Session) -> usize {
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
pub(super) fn no_errors(s: &Session) {
    for h in &s.doc.history {
        assert!(h.error.is_none(), "{}: {:?}", h.label, h.error);
    }
}

/// Opens the History's first sketch step again.
pub(super) fn reopen(s: &mut Session) {
    let step = s.doc.history.iter().position(|h| h.kind == "sketch").unwrap();
    s.execute("edit_sketch_step", &json!({"step": step})).unwrap();
}

/// Leaves the sketch, changes the first step and opens the sketch again.
pub(super) fn edit_first_step(s: &mut Session, params: serde_json::Value) {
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
pub(super) fn assert_end(s: &Session, k: usize, index: usize, x: f64, y: f64) {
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
pub(super) fn turn_step_1(s: &mut Session, on: bool) {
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
pub(super) fn saved_and_loaded(s: &mut Session, name: &str) -> Session {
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

pub(super) fn solid(s: &mut Session, params: serde_json::Value) -> ItemId {
    s.execute("primitive", &params).unwrap();
    s.doc.bodies.last().unwrap().id
}

/// The board, and through it a hole 10 wide at each of these places along its middle (a step each, from step 1).
pub(super) fn holed_board(s: &mut Session, holes: &[f64]) -> ItemId {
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
pub(super) fn last_logged(s: &Session) -> serde_json::Value {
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
pub(super) fn rebuild_unchanged(s: &mut Session) {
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

pub(super) fn assert_same_curves(s: &Session, was: &shapecraft_doc::Sketch) {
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
    let pick = Element::BodyEdge { body, edge, shape, far: false };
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

/// A sketch 60 above the ground, over the board.
fn above(s: &mut Session) -> ItemId {
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 60], "normal": [0, 0, 1]})).unwrap();
    s.active_sketch.unwrap()
}

fn draw_far(s: &mut Session, a: [f64; 2], b: [f64; 2]) {
    let (a, b) = (uv(s, a[0], a[1]), uv(s, b[0], b[1]));
    s.execute("line", &json!({"a": [a.x, a.y], "b": [b.x, b.y], "hold": true, "far": true})).unwrap();
}

/// Ends drawn straight above a corner and an edge of the board stay above them when it grows, also in a reopened file.
#[test]
fn ends_link_to_edges_off_the_plane_when_asked() {
    let mut s = session();
    above(&mut s);
    draw(&mut s, [200.0, 100.0], [-200.0, 30.0]);
    assert_eq!(links(&s), 0, "only when asked");
    s.execute("undo", &json!({})).unwrap();
    draw_far(&mut s, [200.0, 100.0], [-200.0, 30.0]);
    let made = s.active_sketch().unwrap().constraints.clone();
    assert!(
        matches!(
            made[..],
            [
                Constraint::Coincident { b: Element::BodyCorner { far: true, .. }, .. },
                Constraint::Coincident { b: Element::BodyEdge { far: true, .. }, .. }
            ]
        ),
        "{made:?}"
    );
    grow(&mut s);
    assert_eq!(links(&s), 2);
    assert_end(&s, 0, 1, -250.0, 30.0);
    assert!((end(&s, 0, 0).x - 250.0).abs() < 1e-5);
    let mut s = saved_and_loaded(&mut s, "far-links");
    reopen(&mut s);
    edit_first_step(&mut s, json!({"length": 600}));
    assert_eq!(links(&s), 2);
    assert_end(&s, 0, 1, -300.0, 30.0);
}

/// A point's distance to a body's edge, on the plane or off it, holds and follows the edge.
#[test]
fn a_point_keeps_its_distance_to_a_body_edge() {
    for on in [true, false] {
        let mut s = session();
        if on {
            board(&mut s)
        } else {
            above(&mut s)
        };
        let (a, b) = (uv(&s, 100.0, 0.0), uv(&s, 0.0, 40.0));
        s.execute("line", &json!({"a": a.to_array(), "b": b.to_array()})).unwrap();
        let edge = edges_where(&s, 0, |p| (p[0] - 200.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3)[0];
        s.selection = vec![
            shapecraft_doc::Pick::SketchPoint { sketch: s.active_sketch.unwrap(), entity: 0, index: 0 },
            shapecraft_doc::Pick::Edge { body: s.doc.bodies[0].id, edge },
        ];
        s.execute("constrain", &json!({"kind": "point_distance", "value": 30})).unwrap();
        assert!((end(&s, 0, 0).x - 170.0).abs() < 1e-5, "{on}: {:?}", end(&s, 0, 0));
        assert_eq!(links(&s), 1);
        grow(&mut s);
        assert_eq!(links(&s), 1);
        assert!((end(&s, 0, 0).x - 220.0).abs() < 1e-5, "{on}: {:?}", end(&s, 0, 0));
    }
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

/// The crossings of a free-form edge lie on the edge itself, wherever the plane cuts it: ellipses cut away from their
/// axes, and a spline cut at a point it was drawn through.
#[test]
fn crossings_of_free_form_edges_lie_on_the_edge() {
    for (rx, ry, y) in [(20.0, 10.0, 8.338), (200.0, 100.0, 83.263), (200.0, 100.0, -99.9)] {
        let ellipse = |s: &mut Session| drop(s.execute("ellipse", &json!({"center": [0, 0], "rx": rx, "ry": ry})).unwrap());
        let s = plate_cut_by(ellipse, [0.0, y, 0.0], [0.0, 1.0, 0.0]);
        let x = rx * (1.0 - (y / ry) * (y / ry)).sqrt();
        let found: Vec<DVec2> = crossings_world(&s).iter().map(|(w, _)| DVec2::new(w.x, w.z)).collect();
        assert_each_once(&found, &[[-x, 0.0], [x, 0.0], [-x, 5.0], [x, 5.0]]);
    }
    let arch = |s: &mut Session| {
        s.execute("spline", &json!({"points": [[0, 0], [5, 5], [10, 8], [15, 5], [20, 0]]})).unwrap();
        s.execute("line", &json!({"a": [20, 0], "b": [0, 0]})).unwrap();
    };
    let s = plate_cut_by(arch, [5.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    let found: Vec<DVec2> = crossings_world(&s).iter().map(|(w, _)| DVec2::new(w.y, w.z)).collect();
    assert_each_once(&found, &[[0.0, 0.0], [5.0, 0.0], [0.0, 5.0], [5.0, 5.0]]);
}

/// A sampled curve that dips to the plane at one sample and turns back crosses it there once, not once per side.
#[test]
fn a_sample_on_the_plane_between_two_below_is_one_crossing() {
    let plane = shapecraft_doc::SketchPlane { origin: DVec3::ZERO, x: DVec3::X, y: DVec3::Y };
    let points = vec![DVec3::new(0.0, 0.0, -1.0), DVec3::new(1.0, 0.0, 0.0), DVec3::new(2.0, 0.0, -1.0)];
    let found = crate::links::crossings_of(&shapecraft_kernel::EdgeCurve::Other { points }, &plane);
    assert_eq!(found, [DVec2::new(1.0, 0.0)]);
}

#[test]
fn a_plane_tangent_to_a_rim_has_no_crossing() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 20, "height": 20})).unwrap();
    s.execute("sketch", &json!({"origin": [10, 0, 0], "normal": [1, 0, 0]})).unwrap();
    assert!(crossings_world(&s).is_empty(), "{:?}", crossings_world(&s));
}

#[test]
fn a_hidden_body_has_no_crossings() {
    let mut s = session();
    board(&mut s);
    let body = s.doc.bodies[0].id;
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
    s.execute("show_hide", &json!({"items": [body.0], "visible": false})).unwrap();
    assert!(crossings_world(&s).is_empty());
}

#[test]
fn crossings_are_found_far_from_the_origin() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [100000, 50000, 0], "length": 40, "width": 20, "height": 10})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 50000, 0], "normal": [0, -1, 0]})).unwrap();
    assert_each_once(&crossings_xz(&s), &[[99980.0, 0.0], [100020.0, 0.0], [99980.0, 10.0], [100020.0, 10.0]]);
}

/// A sketch on a plane of its own at z = 20 where (u, v) is world (x, y): one on the board's top moves with the top's middle.
pub(super) fn sketch_at_20(s: &mut Session) -> ItemId {
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
    s.active_sketch.unwrap()
}

/// Leaves the sketch, changes step `step` and opens the sketch again.
pub(super) fn change_step(s: &mut Session, step: usize, params: serde_json::Value) {
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("edit_step", &json!({"step": step, "params": params})).unwrap();
    no_errors(s);
    reopen(s);
}

/// The hole that is step `step` moved to `x`.
pub(super) fn move_hole(s: &mut Session, step: usize, x: f64) {
    change_step(s, step, json!({"at": [x, 0, -5]}));
}

fn draw_arc(s: &mut Session, points: [[f64; 2]; 3]) {
    let [a, m, b] = points.map(|[x, y]| uv(s, x, y).to_array());
    s.execute("arc", &json!({"a": a, "mid": m, "b": b, "hold": true})).unwrap();
}

/// A sketch on the plane y = 0, looking along +y.
pub(super) fn sketch_across(s: &mut Session) -> ItemId {
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
    s.active_sketch.unwrap()
}

/// A line from world (x, z) `a` to `b` in a sketch from [`sketch_across`].
fn draw_xz(s: &mut Session, a: [f64; 2], b: [f64; 2], far: bool) {
    let pl = s.active_sketch().unwrap().plane;
    let [a, b] = [a, b].map(|[x, z]| pl.to_local(DVec3::new(x, 0.0, z)).to_array());
    s.execute("line", &json!({"a": a, "b": b, "hold": true, "far": far})).unwrap();
}

/// End `index` of line `k` is at world (x, 0, z).
fn assert_end_xz(s: &Session, k: usize, index: usize, x: f64, z: f64) {
    let sk = s.active_sketch().unwrap();
    let w = sk.plane.to_world(points(&sk.entities[k])[index]);
    assert!(w.distance(DVec3::new(x, 0.0, z)) < 1e-4, "line {k}, end {index}: {w:?}, not ({x}, 0, {z})");
}

/// What end `index` of curve `k` is linked to: "center", "crossing" or "face", and whether that's off the plane.
fn target(s: &Session, k: u32, index: u32) -> Option<(&'static str, bool)> {
    match links_of(s, k, index)[..] {
        [Constraint::Coincident { b: Element::BodyPoint { at: BodySpot::Center, far, .. }, .. }] => Some(("center", far)),
        [Constraint::Coincident { b: Element::BodyPoint { at: BodySpot::Crossing, far, .. }, .. }] => Some(("crossing", far)),
        [Constraint::Coincident { b: Element::BodyFace { .. }, .. }] => Some(("face", false)),
        _ => None,
    }
}

/// The middle of the first body's top, as `inspect` gives it.
fn top_middle(s: &mut Session) -> DVec2 {
    let top = top_face(s);
    let v = s.execute("inspect", &json!({})).unwrap().value;
    let face = v["bodies"][0]["faces"].as_array().unwrap().iter().find(|f| f["face"] == top).unwrap().clone();
    DVec2::new(face["center"][0].as_f64().unwrap(), face["center"][1].as_f64().unwrap())
}

#[test]
fn an_end_on_a_holes_center_links_and_follows_it() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    draw(&mut s, [0.0, 60.0], [50.0, 0.0]);
    assert_eq!((links(&s), target(&s, 0, 1)), (1, Some(("center", false))));
    move_hole(&mut s, 1, 80.0);
    assert_eq!(links(&s), 1);
    assert_end(&s, 0, 1, 80.0, 0.0);
    assert_end(&s, 0, 0, 0.0, 60.0);
}

#[test]
fn an_end_on_an_arcs_center_links() {
    let mut s = session();
    let body = solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    let edge = edges_where(&s, 0, |p| (p[0] - 200.0).abs() < 1e-3 && (p[1] - 100.0).abs() < 1e-3);
    s.execute("fillet", &json!({"body": body.0, "edges": edge, "radius": 20})).unwrap();
    sketch_on_top(&mut s);
    draw(&mut s, [180.0, 80.0], [100.0, 30.0]);
    assert_eq!((links(&s), target(&s, 0, 0)), (1, Some(("center", false))));
}

/// A line started on a crossing links to it, not to the edge that is cut there, whether or not edges off the plane count.
#[test]
fn a_line_drawn_onto_a_crossing_links_to_it() {
    for far in [false, true] {
        let mut s = session();
        board(&mut s);
        sketch_across(&mut s);
        draw_xz(&mut s, [200.0, 20.0], [100.0, 60.0], far);
        assert_eq!((links(&s), target(&s, 0, 0)), (1, Some(("crossing", false))), "far {far}");
        assert_end_xz(&s, 0, 0, 200.0, 20.0);
    }
}

#[test]
fn an_end_on_a_crossing_follows_it() {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    sketch_across(&mut s);
    draw_xz(&mut s, [200.0, 20.0], [100.0, 60.0], false);
    edit_first_step(&mut s, json!({"length": 600}));
    assert_eq!(links(&s), 1);
    assert_end_xz(&s, 0, 0, 300.0, 20.0);
    assert_end_xz(&s, 0, 1, 100.0, 60.0);
}

#[test]
fn a_crossing_link_stays_on_its_side_of_a_round_edge() {
    let mut s = session();
    solid(&mut s, json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 40, "height": 20}));
    sketch_across(&mut s);
    draw_xz(&mut s, [-20.0, 20.0], [-60.0, 50.0], false);
    assert_eq!((links(&s), target(&s, 0, 0)), (1, Some(("crossing", false))));
    edit_first_step(&mut s, json!({"diameter": 60}));
    assert_eq!(links(&s), 1);
    assert_end_xz(&s, 0, 0, -30.0, 20.0);
}

#[test]
fn an_end_on_a_faces_middle_links_and_follows_it() {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [50, 30, 0], "length": 100, "width": 60, "height": 20}));
    // The box grows both ways; with its left end cut off at x = 20 the top's middle moves as it does.
    solid(&mut s, json!({"kind": "box", "at": [-20, 30, -5], "length": 80, "width": 60, "height": 40, "result": "subtract"}));
    sketch_at_20(&mut s);
    draw(&mut s, [60.0, 30.0], [0.0, 90.0]);
    assert_eq!((links(&s), target(&s, 0, 0)), (1, Some(("face", false))));
    edit_first_step(&mut s, json!({"length": 140}));
    let middle = top_middle(&mut s);
    assert!(middle.distance(DVec2::new(70.0, 30.0)) < 1e-3, "{middle:?}");
    assert_eq!(links(&s), 1);
    assert_end(&s, 0, 0, middle.x, middle.y);
}

/// The board's top is another face once its right quarter is cut off, and gone from the plane once it's covered.
#[test]
fn a_faces_middle_is_found_again_or_lets_go() {
    for (step, middle) in [
        (json!({"kind": "box", "at": [150, 30, -5], "length": 100, "width": 300, "height": 40, "result": "subtract"}), Some(-50.0)),
        (json!({"kind": "box", "at": [0, 30, 20], "length": 400, "width": 200, "height": 5, "result": "union"}), None),
    ] {
        let mut s = session();
        // (Off the origin, which would win.)
        solid(&mut s, json!({"kind": "box", "at": [0, 30, 0], "length": 400, "width": 200, "height": 20}));
        solid(&mut s, step);
        s.execute("suppress_step", &json!({"step": 1, "suppressed": true})).unwrap();
        sketch_at_20(&mut s);
        draw(&mut s, [0.0, 30.0], [20.0, 60.0]);
        assert_eq!((links(&s), target(&s, 0, 0)), (1, Some(("face", false))));
        turn_step_1(&mut s, true);
        assert_eq!(links(&s), usize::from(middle.is_some()));
        assert_end(&s, 0, 0, middle.unwrap_or(0.0), 30.0);
        turn_step_1(&mut s, false);
        assert_eq!(links(&s), 1);
        assert_end(&s, 0, 0, 0.0, 30.0);
    }
}

/// A 200 x 100 x 10 board (step 0) with two pads on it, 20 x 20 and 10 high, at x = -20 (step 1) and 20 (step 2), and a
/// sketch on a plane of its own at the pads' tops, z = 20.
fn two_pads(s: &mut Session) {
    solid(s, json!({"kind": "box", "at": [0, 0, 0], "length": 200, "width": 100, "height": 10}));
    for x in [-20, 20] {
        solid(s, json!({"kind": "box", "at": [x, 0, 10], "length": 20, "width": 20, "height": 10, "result": "union"}));
    }
    assert_eq!(s.doc.bodies.len(), 1);
    sketch_at_20(s);
}

#[test]
fn a_removed_pads_middle_lets_go_rather_than_move_to_the_other_pad() {
    let mut s = session();
    two_pads(&mut s);
    draw(&mut s, [-20.0, 0.0], [0.0, 60.0]);
    assert_eq!((links(&s), target(&s, 0, 0)), (1, Some(("face", false))));
    turn_step_1(&mut s, false);
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
    assert_end(&s, 0, 0, -20.0, 0.0);
    // Still gone, whatever happens to the other pad.
    change_step(&mut s, 2, json!({"at": [30, 0, 10]}));
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
    assert_end(&s, 0, 0, -20.0, 0.0);
    turn_step_1(&mut s, true);
    assert_eq!((links(&s), target(&s, 0, 0)), (1, Some(("face", false))));
    assert_end(&s, 0, 0, -20.0, 0.0);
}

#[test]
fn the_other_pads_link_stays_when_one_pad_is_removed() {
    let mut s = session();
    two_pads(&mut s);
    draw(&mut s, [-20.0, 0.0], [-60.0, 60.0]);
    draw(&mut s, [20.0, 0.0], [60.0, 60.0]);
    assert_eq!(links(&s), 2);
    turn_step_1(&mut s, false);
    assert_eq!((links(&s), target(&s, 0, 0), target(&s, 1, 0)), (1, None, Some(("face", false))));
    assert_end(&s, 0, 0, -20.0, 0.0);
    assert_end(&s, 1, 0, 20.0, 0.0);
    turn_step_1(&mut s, true);
    assert_eq!(links(&s), 2);
}

/// Each pad's middle is followed beside the other one: past it, resized off its middle, and with the
/// whole body, also when that puts it where the other one was.
#[test]
fn a_pads_middle_is_followed_beside_another_pad() {
    let changes = [
        (1, json!({"at": [60, 0, 10]}), [60.0, 0.0], [20.0, 0.0]),
        (1, json!({"at": [-23, 0, 10], "length": 26}), [-23.0, 0.0], [20.0, 0.0]),
        (2, json!({"at": [20, 5, 10], "width": 30}), [-20.0, 0.0], [20.0, 5.0]),
    ];
    for (step, params, a, b) in changes {
        let mut s = session();
        two_pads(&mut s);
        draw(&mut s, [-20.0, 0.0], [-60.0, 60.0]);
        draw(&mut s, [20.0, 0.0], [60.0, 60.0]);
        change_step(&mut s, step, params);
        assert_eq!(links(&s), 2, "step {step}: {:?}", s.active_sketch().unwrap().constraints);
        assert_end(&s, 0, 0, a[0], a[1]);
        assert_end(&s, 1, 0, b[0], b[1]);
    }
    let mut s = session();
    two_pads(&mut s);
    s.execute("exit_sketching", &json!({})).unwrap();
    let body = s.doc.bodies[0].id;
    s.execute("translate", &json!({"items": [body.0], "by": [1, 0, 0]})).unwrap();
    sketch_at_20(&mut s);
    draw(&mut s, [-19.0, 0.0], [-60.0, 60.0]);
    draw(&mut s, [21.0, 0.0], [60.0, 60.0]);
    assert_eq!(links(&s), 2);
    s.execute("exit_sketching", &json!({})).unwrap();
    let moved = s.doc.history.iter().position(|h| h.entries.iter().any(|e| e.command == "translate")).unwrap();
    s.execute("edit_step", &json!({"step": moved, "params": {"by": [41, 0, 0]}})).unwrap();
    no_errors(&s);
    let sk = s.doc.sketches.last().unwrap();
    assert_eq!(sk.constraints.iter().filter(|c| c.on_body()).count(), 2, "{:?}", sk.constraints);
    for (k, x) in [(0, 21.0), (1, 61.0)] {
        assert!(points(&sk.entities[k])[0].distance(DVec2::new(x, 0.0)) < 1e-4, "{:?}", sk.entities[k]);
    }
}

/// The board's top is covered by a block that has a ledge beside the board, at the height the top was.
#[test]
fn a_covered_faces_middle_does_not_move_to_a_new_face() {
    let mut s = session();
    let board = solid(&mut s, json!({"kind": "box", "at": [0, 30, 0], "length": 100, "width": 60, "height": 20}));
    let block = solid(&mut s, json!({"kind": "box", "at": [5, 30, 20], "length": 110, "width": 60, "height": 5}));
    let ledge = json!({"kind": "box", "at": [80, 30, 0], "length": 60, "width": 60, "height": 20, "result": "union", "from": [block.0]});
    solid(&mut s, ledge);
    s.execute("union", &json!({"target": board.0, "tools": [block.0]})).unwrap();
    assert_eq!(s.doc.bodies.len(), 1);
    s.execute("suppress_step", &json!({"step": 3, "suppressed": true})).unwrap();
    sketch_at_20(&mut s);
    draw(&mut s, [0.0, 30.0], [-20.0, 80.0]);
    let on_board =
        |s: &Session| matches!(links_of(s, 0, 0)[..], [Constraint::Coincident { b: Element::BodyFace { body, .. }, .. }] if body == board);
    assert!(on_board(&s), "{:?}", s.active_sketch().unwrap().constraints);
    for joined in [true, false] {
        s.execute("exit_sketching", &json!({})).unwrap();
        s.execute("suppress_step", &json!({"step": 3, "suppressed": !joined})).unwrap();
        reopen(&mut s);
        assert_eq!((links(&s), on_board(&s)), (usize::from(!joined), !joined), "{:?}", s.active_sketch().unwrap().constraints);
        assert_end(&s, 0, 0, 0.0, 30.0);
    }
}

#[test]
fn the_origin_wins_over_a_faces_middle_but_not_over_a_holes_center() {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [0.0, 0.0], [50.0, 30.0]);
    assert_eq!((origin_holds(&s), links(&s)), (1, 0));
    let mut s = session();
    holed_board(&mut s, &[0.0]);
    sketch_on_top(&mut s);
    draw(&mut s, [0.0, 0.0], [50.0, 30.0]);
    assert_eq!((origin_holds(&s), links(&s), target(&s, 0, 0)), (0, 1, Some(("center", false))));
}

/// Dropped on the origin, an end stays held there when only a face's middle is there too.
#[test]
fn an_end_dropped_on_the_origin_at_a_faces_middle_stays_on_the_origin() {
    for held in [false, true] {
        let s = dropped_on_origin([0.0, 0.0, 0.0], held);
        assert_eq!((origin_holds(&s), links(&s)), (usize::from(held), 0));
    }
}

/// A half disc's arc has its center at the middle of the straight edge, and a quarter disc's at a corner.
#[test]
fn a_corner_or_middle_wins_over_a_center() {
    let mut half = session();
    solid(&mut half, json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 100, "height": 20}));
    solid(&mut half, json!({"kind": "box", "at": [0, -100, -5], "length": 200, "width": 200, "height": 40, "result": "subtract"}));
    let mut quarter = half.fork();
    sketch_at_20(&mut half);
    draw(&mut half, [0.0, 0.0], [20.0, 30.0]);
    let found = links_of(&half, 0, 0);
    assert!(matches!(found[..], [Constraint::Midpoint { b: Element::BodyEdge { .. }, .. }]), "{found:?}");
    solid(&mut quarter, json!({"kind": "box", "at": [-100, 0, -5], "length": 200, "width": 200, "height": 40, "result": "subtract"}));
    sketch_at_20(&mut quarter);
    draw(&mut quarter, [0.0, 0.0], [20.0, 30.0]);
    let found = links_of(&quarter, 0, 0);
    assert!(matches!(found[..], [Constraint::Coincident { b: Element::BodyCorner { .. }, .. }]), "{found:?}");
}

#[test]
fn a_center_off_the_plane_links_only_with_far() {
    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    // From below, 10 deep.
    solid(&mut s, json!({"kind": "cylinder", "at": [50, 0, -5], "diameter": 10, "height": 15, "result": "subtract"}));
    sketch_at_20(&mut s);
    draw(&mut s, [50.0, 0.0], [0.0, 60.0]);
    assert_eq!(links(&s), 0);
    s.execute("undo", &json!({})).unwrap();
    draw_far(&mut s, [50.0, 0.0], [90.0, 60.0]);
    assert_eq!((links(&s), target(&s, 0, 0)), (1, Some(("center", true))));
    // The hole's bottom is the nearer of its two rims.
    let [Constraint::Coincident { b: Element::BodyPoint { edge, .. }, .. }] = links_of(&s, 0, 0)[..] else { panic!() };
    let bottom = edges_where(&s, 0, |p| (p[2] - 10.0).abs() < 1e-3 && ((p[0] - 50.0).hypot(p[1]) - 5.0).abs() < 1e-3);
    assert_eq!(bottom, [edge]);
    move_hole(&mut s, 1, 80.0);
    assert_eq!(links(&s), 1);
    assert_end(&s, 0, 0, 80.0, 0.0);
}

/// Its center's link takes the whole arc along: it keeps its radius and its bend.
#[test]
fn an_arcs_center_on_a_hole_links_and_moves_the_whole_arc() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    draw_arc(&mut s, [[70.0, 0.0], [50.0, 20.0], [30.0, 0.0]]);
    assert_eq!((links(&s), target(&s, 0, 2)), (1, Some(("center", false))));
    let was = s.active_sketch().unwrap().entities[0].clone();
    rebuild_unchanged(&mut s);
    assert_eq!(s.active_sketch().unwrap().entities[0], was);
    move_hole(&mut s, 1, 80.0);
    assert_eq!((links(&s), target(&s, 0, 2)), (1, Some(("center", false))));
    for (index, x) in [(0, 100.0), (1, 60.0), (2, 80.0)] {
        assert_end(&s, 0, index, x, 0.0);
    }
    let SketchEntity::Arc { mid, .. } = s.active_sketch().unwrap().entities[0] else { panic!() };
    assert!(mid.distance(uv(&s, 80.0, 20.0)) < 1e-4, "{mid:?}");
}

#[test]
fn an_arcs_center_links_to_a_corner_and_an_edges_middle() {
    for (at, now) in [([200.0, 100.0], [250.0, 100.0]), ([200.0, 0.0], [250.0, 0.0])] {
        let mut s = session();
        solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
        sketch_at_20(&mut s);
        draw_arc(&mut s, [[at[0] - 20.0, at[1] - 15.0], [at[0] - 25.0, at[1]], [at[0] - 20.0, at[1] + 15.0]]);
        assert_eq!((links(&s), links_of(&s, 0, 2).len()), (1, 1), "{:?}", s.active_sketch().unwrap().constraints);
        grow(&mut s);
        assert_eq!(links(&s), 1);
        assert_end(&s, 0, 2, now[0], now[1]);
        assert_end(&s, 0, 0, now[0] - 20.0, now[1] - 15.0);
    }
}

/// On the origin, an arc's center stays there over a face's middle, and gives way to a hole's center.
#[test]
fn an_arcs_center_on_the_origin_gives_way_only_to_a_holes_center() {
    for (holes, held) in [(&[][..], (1, 0)), (&[0.0][..], (0, 1))] {
        let mut s = session();
        holed_board(&mut s, holes);
        sketch_at_20(&mut s);
        draw_arc(&mut s, [[20.0, 0.0], [0.0, 20.0], [-20.0, 0.0]]);
        assert_eq!((origin_holds(&s), links(&s)), held, "{:?}", s.active_sketch().unwrap().constraints);
    }
}

#[test]
fn hiding_the_body_between_two_held_lines_keeps_both_links_and_one_step() {
    let mut s = session();
    let id = board(&mut s);
    let body = s.doc.bodies[0].id;
    draw(&mut s, [0.0, 100.0], [-200.0, -100.0]);
    s.execute("show_hide", &json!({"items": [body.0]})).unwrap();
    s.execute("show_hide", &json!({"items": [body.0]})).unwrap();
    draw(&mut s, [0.0, 100.0], [200.0, -100.0]);
    let before = s.doc.sketch(id).unwrap().constraints.clone();
    assert_eq!(s.doc.history.iter().filter(|h| h.sketch == Some(id)).count(), 1);
    s.replayed = Default::default();
    s.rebuild_bodies().unwrap();
    no_errors(&s);
    assert_eq!(s.doc.sketch(id).unwrap().constraints, before);
}

#[test]
fn an_arcs_center_partway_along_an_edge_is_not_linked() {
    let mut s = session();
    board(&mut s);
    draw_arc(&mut s, [[180.0, 30.0], [200.0, 50.0], [220.0, 30.0]]);
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
}

/// One end on a corner and the center on a hole: both follow their own, and the free end keeps the arc round.
#[test]
fn an_arc_linked_by_an_end_and_its_center_follows_both() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    let r = 150f64.hypot(100.0);
    draw_arc(&mut s, [[200.0, 100.0], [50.0, r], [50.0 - r, 0.0]]);
    assert_eq!((links(&s), links_of(&s, 0, 0).len(), target(&s, 0, 2)), (2, 1, Some(("center", false))));
    let was = points(&s.active_sketch().unwrap().entities[0]);
    rebuild_unchanged(&mut s);
    let now = points(&s.active_sketch().unwrap().entities[0]);
    assert!(was.iter().zip(&now).all(|(p, q)| p.distance(*q) < 1e-6), "{was:?} {now:?}");
    move_hole(&mut s, 1, 80.0);
    assert_eq!(links(&s), 2);
    assert_end(&s, 0, 0, 200.0, 100.0);
    assert_end(&s, 0, 2, 80.0, 0.0);
}

/// Once the corner that its end was on is gone, the center's link takes the whole arc along.
#[test]
fn an_arc_whose_end_lets_go_moves_with_its_center() {
    let mut s = session();
    let body = holed_board(&mut s, &[50.0]);
    let corner = edges_where(&s, 0, |p| (p[0] - 200.0).abs() < 1e-3 && (p[1] - 100.0).abs() < 1e-3);
    s.execute("fillet", &json!({"body": body.0, "edges": corner, "radius": 5})).unwrap();
    s.execute("suppress_step", &json!({"step": 2, "suppressed": true})).unwrap();
    sketch_at_20(&mut s);
    let r = 150f64.hypot(100.0);
    draw_arc(&mut s, [[200.0, 100.0], [50.0, r], [50.0 - r, 0.0]]);
    assert_eq!(links(&s), 2);
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("suppress_step", &json!({"step": 2, "suppressed": false})).unwrap();
    reopen(&mut s);
    move_hole(&mut s, 1, 80.0);
    assert_eq!((links(&s), target(&s, 0, 2)), (1, Some(("center", false))));
    assert_end(&s, 0, 0, 230.0, 100.0);
    assert_end(&s, 0, 1, 80.0 - r, 0.0);
}

/// Both ends on corners leave the center only their bisector: a hole's center a hair off it is left out, and the arc
/// stays as drawn.
#[test]
fn an_arcs_center_that_cannot_hold_with_its_ends_is_left_out() {
    for (y, linked) in [(0.0, 3), (5e-4, 2)] {
        let mut s = session();
        solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
        solid(&mut s, json!({"kind": "cylinder", "at": [50, y, -5], "diameter": 10, "height": 40, "result": "subtract"}));
        sketch_at_20(&mut s);
        let r = 150f64.hypot(100.0);
        draw_arc(&mut s, [[200.0, -100.0], [50.0 + r, 0.0], [200.0, 100.0]]);
        assert_eq!(links(&s), linked, "{y}: {:?}", s.active_sketch().unwrap().constraints);
        assert_end(&s, 0, 0, 200.0, -100.0);
        assert_end(&s, 0, 1, 200.0, 100.0);
        assert_end(&s, 0, 2, 50.0, 0.0);
    }
}

/// An arc drawn from another curve's end stays joined to it when its center's link moves it.
#[test]
fn an_arc_joined_to_a_line_stays_joined_when_its_center_moves() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    draw(&mut s, [70.0, -60.0], [70.0, 0.0]);
    draw_arc(&mut s, [[70.0, 0.0], [50.0, 20.0], [30.0, 0.0]]);
    assert_eq!((links(&s), target(&s, 1, 2)), (1, Some(("center", false))));
    move_hole(&mut s, 1, 45.0);
    assert_eq!(links(&s), 1);
    assert_end(&s, 1, 2, 45.0, 0.0);
    assert_end(&s, 0, 0, 70.0, -60.0);
    assert_joined(&s, [0, 1], [1, 0]);
}

#[test]
fn an_end_on_a_removed_holes_center_lets_go() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    draw(&mut s, [50.0, 0.0], [0.0, 60.0]);
    assert_eq!(links(&s), 1);
    turn_step_1(&mut s, false);
    assert_eq!(links(&s), 0);
    assert_end(&s, 0, 0, 50.0, 0.0);
    turn_step_1(&mut s, true);
    assert_eq!((links(&s), target(&s, 0, 0)), (1, Some(("center", false))));
}

/// Hides the first body in a step before the sketch's, so that the sketch is made again with it hidden.
fn hide_before_sketch(s: &mut Session, step: usize) {
    let body = s.doc.bodies[0].id;
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("show_hide", &json!({"items": [body.0], "visible": false})).unwrap();
    let hide = s.doc.history.len() - 1;
    s.execute("move_step", &json!({"step": hide, "before": step})).unwrap();
    assert!(!s.doc.body(body).unwrap().visible);
    no_errors(s);
    reopen(s);
}

#[test]
fn links_to_points_follow_a_hidden_body() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    sketch_at_20(&mut s);
    draw(&mut s, [50.0, 0.0], [0.0, 60.0]);
    hide_before_sketch(&mut s, 2);
    move_hole(&mut s, 1, 80.0);
    assert_eq!((links(&s), target(&s, 0, 0)), (1, Some(("center", false))));
    assert_end(&s, 0, 0, 80.0, 0.0);

    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20}));
    sketch_across(&mut s);
    draw_xz(&mut s, [200.0, 20.0], [100.0, 60.0], false);
    hide_before_sketch(&mut s, 1);
    edit_first_step(&mut s, json!({"length": 600}));
    assert_eq!((links(&s), target(&s, 0, 0)), (1, Some(("crossing", false))));
    assert_end_xz(&s, 0, 0, 300.0, 20.0);

    let mut s = session();
    solid(&mut s, json!({"kind": "box", "at": [50, 30, 0], "length": 100, "width": 60, "height": 20}));
    sketch_at_20(&mut s);
    draw(&mut s, [50.0, 30.0], [0.0, 90.0]);
    hide_before_sketch(&mut s, 1);
    edit_first_step(&mut s, json!({"at": [70, 40, 0]}));
    assert_eq!((links(&s), target(&s, 0, 0)), (1, Some(("face", false))));
    assert_end(&s, 0, 0, 70.0, 40.0);
}

/// The board with holes at x = 50 and x = -100 and a sketch, and after it the hole at x = 50 filled; the sketch is open
/// again, in the past.
fn filled_after_sketch(sketch: impl Fn(&mut Session) -> ItemId) -> Session {
    let mut s = session();
    holed_board(&mut s, &[50.0, -100.0]);
    sketch(&mut s);
    s.execute("line", &json!({"a": [150, 150], "b": [160, 170]})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    solid(&mut s, json!({"kind": "cylinder", "at": [50, 0, 0], "diameter": 10, "height": 20, "result": "union"}));
    assert_eq!(s.doc.bodies.len(), 1);
    reopen(&mut s);
    assert!(s.editing_past());
    s
}

#[test]
fn a_past_sketch_links_only_to_points_still_there() {
    let mut s = filled_after_sketch(sketch_at_20);
    // (The top's middle at the sketch's step isn't there any more either: filling the hole moved it.)
    let middles = crate::links::face_centers_on(&s.bodies_at_sketch().unwrap()[0], &s.active_sketch().unwrap().plane);
    let [(_, middle)] = middles[..] else { panic!("{middles:?}") };
    draw(&mut s, middle.to_array(), [10.0, -60.0]);
    draw(&mut s, [50.0, 0.0], [0.0, 60.0]);
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
    draw(&mut s, [-100.0, 0.0], [0.0, 80.0]);
    assert_eq!((links(&s), target(&s, 3, 0)), (1, Some(("center", false))));

    let mut s = filled_after_sketch(sketch_across);
    draw_xz(&mut s, [55.0, 20.0], [100.0, 60.0], false);
    assert_eq!(links(&s), 0, "{:?}", s.active_sketch().unwrap().constraints);
    draw_xz(&mut s, [-95.0, 20.0], [-60.0, 60.0], false);
    assert_eq!((links(&s), target(&s, 2, 0)), (1, Some(("crossing", false))));
}

#[test]
fn links_to_points_are_saved_and_loaded() {
    let mut s = session();
    holed_board(&mut s, &[50.0]);
    // (Its top's middle is easier to tell than the holed one's.)
    solid(&mut s, json!({"kind": "box", "at": [0, 300, 0], "length": 100, "width": 60, "height": 20}));
    let id = sketch_at_20(&mut s);
    draw(&mut s, [50.0, 0.0], [0.0, 60.0]);
    draw(&mut s, [0.0, 300.0], [20.0, 200.0]);
    assert_eq!((target(&s, 0, 0), target(&s, 1, 0)), (Some(("center", false)), Some(("face", false))));
    s.execute("exit_sketching", &json!({})).unwrap();
    let across = sketch_across(&mut s);
    draw_xz(&mut s, [45.0, 20.0], [0.0, 60.0], false);
    assert_eq!(target(&s, 0, 0), Some(("crossing", false)));
    s.execute("exit_sketching", &json!({})).unwrap();
    let mut loaded = saved_and_loaded(&mut s, "points");
    for id in [id, across] {
        assert_eq!(loaded.doc.sketch(id).unwrap().constraints, s.doc.sketch(id).unwrap().constraints);
    }
    reopen(&mut loaded);
    move_hole(&mut loaded, 1, 80.0);
    assert_eq!(links(&loaded), 2);
    assert_end(&loaded, 0, 0, 80.0, 0.0);
    assert_end(&loaded, 1, 0, 0.0, 300.0);
    loaded.execute("exit_sketching", &json!({})).unwrap();
    let sk = loaded.doc.sketch(across).unwrap();
    let at = sk.plane.to_world(points(&sk.entities[0])[0]);
    assert!(at.distance(DVec3::new(75.0, 0.0, 20.0)) < 1e-4, "{at:?}");
}

/// The board's front edge at this height.
fn front_edge(s: &Session, z: f32) -> u32 {
    edges_where(s, 0, |p| (p[1] + 100.0).abs() < 1e-3 && (p[2] - z).abs() < 1e-3)[0]
}

/// The board 300 wide instead of 200: its front edge goes 50 further to the front.
fn widen(s: &mut Session) {
    edit_first_step(s, json!({"width": 300}));
}

/// Types a distance from `a` to an edge of the first body.
fn side_distance(s: &mut Session, a: Element, edge: u32, value: f64) -> crate::Result<crate::Outcome> {
    let side = Element::BodyEdge { body: s.doc.bodies[0].id, edge, shape: EdgeShape::Line([0, 0, 1, 1]), far: false };
    s.execute("constrain", &json!({"kind": "point_distance", "elements": [a, side], "value": value}))
}

/// A line on the board's top whose first end is kept 30 from the front edge, and that distance's elements.
fn an_end_kept_from_the_front() -> (Session, Vec<Element>) {
    let mut s = session();
    board(&mut s);
    draw(&mut s, [-100.0, -60.0], [-60.0, -40.0]);
    let edge = front_edge(&s, 20.0);
    side_distance(&mut s, Element::Point { entity: 0, index: 0 }, edge, 30.0).unwrap();
    let kept = s.active_sketch().unwrap().constraints.last().unwrap().elements();
    (s, kept)
}

#[test]
fn a_removed_distance_to_a_side_stays_removed() {
    let (mut s, kept) = an_end_kept_from_the_front();
    s.execute("delete_constraint", &json!({"kind": "point_distance", "elements": kept})).unwrap();
    assert_eq!(links(&s), 0);
    widen(&mut s);
    assert_eq!(links(&s), 0);
}

#[test]
fn a_moved_distance_to_a_side_keeps_its_place() {
    let (mut s, kept) = an_end_kept_from_the_front();
    s.execute("place_dimension", &json!({"kind": "point_distance", "elements": kept, "along": 0.3, "out": 12.0})).unwrap();
    widen(&mut s);
    let constraints = &s.active_sketch().unwrap().constraints;
    let Some(Constraint::PointDistance { value: 30.0, spot: Some(spot), .. }) = constraints.last() else { panic!("{constraints:?}") };
    assert_eq!((spot.along, spot.out), (0.3, 12.0));
}

#[test]
fn a_placed_distance_lets_go_with_its_side() {
    let mut s = suppressed(round_right_edge);
    draw(&mut s, [130.0, -40.0], [120.0, 40.0]);
    let edge = right_edge(&s)[0];
    side_distance(&mut s, Element::Point { entity: 0, index: 0 }, edge, 60.0).unwrap();
    let kept = s.active_sketch().unwrap().constraints.last().unwrap().elements();
    s.execute("place_dimension", &json!({"kind": "point_distance", "elements": kept, "along": 0.3, "out": 12.0})).unwrap();
    let was = s.active_sketch().unwrap().clone();
    turn_step_1(&mut s, true);
    assert_eq!(links(&s), 0);
    assert_same_curves(&s, &was);
    turn_step_1(&mut s, false);
    assert_same(&s, &was);
}

/// The board longer and wider: its front edge has other ends, and on the board's top it lies further to the front.
fn reshape(s: &mut Session) {
    edit_first_step(s, json!({"length": 500, "width": 300}));
}

/// The board with a sketch open on the plane y = 0, which cuts it in half: (u, v) is world (x, z).
fn sketch_across_box(s: &mut Session) {
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
}

/// Types an angle between line `entity` and an edge of the first body.
fn side_angle(s: &mut Session, entity: u32, edge: u32, value: f64) -> crate::Result<crate::Outcome> {
    let side = Element::BodyEdge { body: s.doc.bodies[0].id, edge, shape: EdgeShape::Line([0, 0, 1, 1]), far: false };
    s.execute("constrain", &json!({"kind": "angle", "elements": [Element::Segment { entity, index: 0 }, side], "value": value}))
}

/// The open sketch's angles.
fn kept_angles(s: &Session) -> Vec<Constraint> {
    s.active_sketch().unwrap().constraints.iter().filter(|c| matches!(c, Constraint::Angle { .. })).cloned().collect()
}

/// The values of the open sketch's angles.
fn angles(s: &Session) -> Vec<f64> {
    kept_angles(s).iter().filter_map(|c| if let Constraint::Angle { value, .. } = c { Some(*value) } else { None }).collect()
}

/// The direction of line `k` from its first end to its second, in degrees and in the sketch.
fn heading(s: &Session, k: usize) -> f64 {
    (end_uv(s, k, 1) - end_uv(s, k, 0)).to_angle().to_degrees()
}

fn assert_heading(s: &Session, k: usize, degrees: f64) {
    assert!((heading(s, k) - degrees).abs() < 1e-5, "line {k} runs at {}, not {degrees}", heading(s, k));
}

fn middle_uv(s: &Session, k: usize) -> DVec2 {
    end_uv(s, k, 0).midpoint(end_uv(s, k, 1))
}

fn pick_edge_and(s: &mut Session, edge: u32, entity: u32) {
    let (body, sketch) = (s.doc.bodies[0].id, s.active_sketch.unwrap());
    let picks = [shapecraft_doc::Pick::Edge { body, edge }, shapecraft_doc::Pick::SketchEntity { sketch, entity }];
    s.execute("select", &json!({ "picks": picks })).unwrap();
}

/// A line at 20 degrees to the board's front edge, on its top or across it, and that edge.
fn line_and_side(across: bool) -> (Session, u32) {
    let mut s = session();
    // (Away from the edge: across the board it's above the line.)
    let (from, angle) = if across {
        sketch_across_box(&mut s);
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
    let from = DVec2::new(-100.0, -90.0);
    let far = from + DVec2::from_angle(20f64.to_radians()) * 80.0;
    draw(&mut s, from.to_array(), far.to_array());
    let (body, sketch, edge) = (s.doc.bodies[0].id, s.active_sketch.unwrap(), front_edge(&s, 20.0));
    let picks = [shapecraft_doc::Pick::SketchEntity { sketch, entity: 0 }, shapecraft_doc::Pick::Edge { body, edge }];
    s.execute("select", &json!({ "picks": picks })).unwrap();
    s.execute("constrain", &json!({"kind": "angle", "value": 30})).unwrap();
    let (middle, half) = (from.midpoint(far), DVec2::from_angle(30f64.to_radians()) * 40.0);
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
        assert_end(&s, 0, held, -200.0, 100.0);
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
fn a_line_held_at_the_origin_or_by_a_lock_turns_about_that_end() {
    for held in [0, 1] {
        for locked in [false, true] {
            let mut s = session();
            board(&mut s);
            let from = if locked { [10.0, 10.0] } else { [0.0, 0.0] };
            let mut ends = [from, [from[0] + 60.0, from[1] + 20.0]];
            ends.rotate_left(held);
            draw(&mut s, ends[0], ends[1]);
            if locked {
                let end = Element::Point { entity: 0, index: held as u32 };
                s.execute("constrain", &json!({"kind": "lock", "entities": [], "elements": [end]})).unwrap();
            }
            assert_eq!(s.active_sketch().unwrap().constraints.len(), 1, "{held} {locked}");
            let edge = front_edge(&s, 20.0);
            side_angle(&mut s, 0, edge, 70.0).unwrap();
            let to = DVec2::from_angle(70f64.to_radians()) * 60f64.hypot(20.0);
            assert_end(&s, 0, held, from[0], from[1]);
            assert_end(&s, 0, 1 - held, from[0] + to.x, from[1] + to.y);
        }
    }
}

/// A line at 30 degrees to the board's front edge, which has another number once step 1 is back, and that edge.
fn side_angle_before_renumbering() -> (Session, u32) {
    let mut s = suppressed(|s, body| {
        let upright = edges_where(s, 0, |p| (p[0] - 200.0).abs() < 1e-3 && (p[1] - 100.0).abs() < 1e-3);
        s.execute("fillet", &json!({"body": body.0, "edges": upright, "radius": 5})).unwrap();
    });
    draw(&mut s, [-100.0, -60.0], [-60.0, -50.0]);
    let edge = front_edge(&s, 20.0);
    side_angle(&mut s, 0, edge, 30.0).unwrap();
    (s, edge)
}

#[test]
fn a_changed_line_keeps_its_new_angle_when_the_edges_are_numbered_afresh() {
    let (mut s, was) = side_angle_before_renumbering();
    let a = end_uv(&s, 0, 0);
    let b = a + DVec2::from_angle(45f64.to_radians()) * 40.0;
    let line = json!({"type": "line", "a": a.to_array(), "b": b.to_array()});
    s.execute("set_entity", &json!({"sketch": s.active_sketch.unwrap().0, "entity": 0, "value": line})).unwrap();
    for on in [true, false] {
        turn_step_1(&mut s, on);
        assert_eq!(front_edge(&s, 20.0) != was, on);
        assert!(matches!(angles(&s)[..], [v] if (v - 45.0).abs() < 1e-6), "{on}: {:?}", angles(&s));
        assert!(end_uv(&s, 0, 0).distance(a) < 1e-4 && end_uv(&s, 0, 1).distance(b) < 1e-4, "{on}");
    }
}

#[test]
fn a_removed_angle_stays_removed_when_the_edges_are_numbered_afresh() {
    for by_index in [false, true] {
        let (mut s, was) = side_angle_before_renumbering();
        let cs = &s.active_sketch().unwrap().constraints;
        let index = cs.iter().position(|c| matches!(c, Constraint::Angle { .. })).unwrap();
        let params = if by_index { json!({"index": index}) } else { json!({"kind": "angle", "elements": cs[index].elements()}) };
        s.execute("delete_constraint", &params).unwrap();
        for on in [true, false] {
            turn_step_1(&mut s, on);
            assert_eq!(front_edge(&s, 20.0) != was, on);
            assert!(angles(&s).is_empty(), "{by_index} {on}");
        }
    }
}

#[test]
fn an_angle_off_the_plane_is_held_on_the_edge() {
    for across in [false, true] {
        let (mut s, edge) = line_and_side(across);
        let middle = middle_uv(&s, 0);
        pick_edge_and(&mut s, edge, 0);
        s.execute("constrain", &json!({"kind": "angle", "value": 30})).unwrap();
        assert_eq!((s.active_sketch().unwrap().entities.len(), links(&s), angles(&s)), (1, 1, vec![30.0]));
        assert!(
            matches!(
                kept_angles(&s)[..],
                [Constraint::Angle { a: Element::BodyEdge { edge: e, far, .. }, b: Element::Segment { entity: 0, .. }, .. }]
                    if e == edge && far == across
            ),
            "{:?}",
            kept_angles(&s)
        );
        assert_heading(&s, 0, if across { -30.0 } else { 30.0 });
        assert!(middle.distance(middle_uv(&s, 0)) < 1e-6);
        delete(&mut s, |c| matches!(c, Constraint::Angle { .. }));
        rebuild_unchanged(&mut s);
        assert!(angles(&s).is_empty());
    }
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
        reshape(&mut s);
        took(&s);
        assert_eq!(links(&s), 1);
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
            let (from, middle) = (heading(&s, 0), middle_uv(&s, 0));
            for angle in [20.0, 50.0, 5.0] {
                turn_to(&mut s, angle);
                no_errors(&s);
                reopen(&mut s);
                assert_eq!((links(&s), angles(&s)), (1, vec![value]), "{across} {angle}");
                let to = (heading(&s, 0) - from - (angle - 10.0)).rem_euclid(360.0);
                assert!(to.min(360.0 - to) < 1e-5, "{across} {value} {angle}: from {from} to {}", heading(&s, 0));
                assert!(middle.distance(middle_uv(&s, 0)) < 1e-5, "{across} {value} {angle}");
            }
        }
    }
}

#[test]
fn typing_an_angle_with_a_side_again_replaces_it() {
    for across in [false, true] {
        let (mut s, edge) = line_and_side(across);
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        pick_edge_and(&mut s, edge, 0);
        s.execute("constrain", &json!({"kind": "angle", "value": 40})).unwrap();
        assert_eq!((angles(&s), links(&s)), (vec![40.0], 1), "{across}");
        for value in [150.0, 35.0, 120.0] {
            let kept = kept_angles(&s)[0].elements();
            s.execute("constrain", &json!({"kind": "angle", "elements": kept, "value": value})).unwrap();
            assert_eq!((angles(&s), links(&s)), (vec![value], 1), "{across}");
            // A rebuild leaves the line where it is.
            let was = s.active_sketch().unwrap().clone();
            rebuild_unchanged(&mut s);
            assert_same(&s, &was);
        }
        reshape(&mut s);
        assert_eq!((angles(&s), links(&s)), (vec![120.0], 1), "{across}");
        let kept = kept_angles(&s)[0].elements();
        s.execute("constrain", &json!({"kind": "angle", "elements": kept, "value": 60})).unwrap();
        assert_eq!((angles(&s), links(&s)), (vec![60.0], 1), "{across}");
    }
}

#[test]
fn an_angle_with_a_side_replaces_a_right_angle() {
    let (mut s, edge) = line_and_side(false);
    pick_edge_and(&mut s, edge, 0);
    s.execute("constrain", &json!({"kind": "perpendicular"})).unwrap();
    side_angle(&mut s, 0, edge, 30.0).unwrap();
    assert_eq!((angles(&s), links(&s)), (vec![30.0], 1));
}

#[test]
fn an_angle_with_a_removed_side_lets_go() {
    let lets_go = |mut s: Session, edge: u32| {
        side_angle(&mut s, 0, edge, 35.0).unwrap();
        let was = s.active_sketch().unwrap().clone();
        turn_step_1(&mut s, true);
        assert_eq!((links(&s), angles(&s)), (0, vec![]));
        assert_same_curves(&s, &was);
        turn_step_1(&mut s, false);
        assert_same(&s, &was);
    };
    let mut s = suppressed(round_right_edge);
    draw(&mut s, [100.0, -40.0], [130.0, 40.0]);
    let edge = right_edge(&s)[0];
    lets_go(s, edge);

    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 400, "width": 200, "height": 20})).unwrap();
    let edge = front_edge(&s, 20.0);
    s.execute("fillet", &json!({"body": s.doc.bodies[0].id.0, "edges": [edge], "radius": 5})).unwrap();
    s.execute("suppress_step", &json!({"step": 1, "suppressed": true})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 0], "normal": [0, -1, 0]})).unwrap();
    s.execute("line", &json!({"a": [-50, 5], "b": [-10, 11]})).unwrap();
    let edge = front_edge(&s, 20.0);
    lets_go(s, edge);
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
        reshape(&mut s);
        assert!(angles(&s).is_empty(), "{across} {by_index}");
        edit_first_step(&mut s, json!({"length": 440}));
        assert!(angles(&s).is_empty(), "{across} {by_index}");
    }
}

#[test]
fn a_moved_angle_with_a_side_keeps_its_place() {
    for across in [false, true] {
        let (mut s, edge) = line_and_side(across);
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        let kept = kept_angles(&s)[0].elements();
        s.execute("place_dimension", &json!({"kind": "angle", "elements": kept, "out": 12.0, "along": 0.3})).unwrap();
        side_angle(&mut s, 0, edge, 40.0).unwrap();
        reshape(&mut s);
        let Some(Constraint::Angle { value: 40.0, spot: Some(spot), .. }) = kept_angles(&s).pop() else { panic!("{:?}", kept_angles(&s)) };
        assert_eq!((spot.out, spot.along), (12.0, 0.3), "{across}");
    }
}

#[test]
fn an_angle_with_a_side_survives_undo_and_saving() {
    for across in [false, true] {
        let (mut s, edge) = line_and_side(across);
        let drawn = s.active_sketch().unwrap().clone();
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        let typed = s.active_sketch().unwrap().clone();
        s.execute("undo", &json!({})).unwrap();
        assert_same(&s, &drawn);
        s.execute("redo", &json!({})).unwrap();
        assert_same(&s, &typed);
        let mut s = saved_and_loaded(&mut s, if across { "angle-across" } else { "angle-on" });
        reopen(&mut s);
        assert_same(&s, &typed);
        reshape(&mut s);
        assert_eq!((links(&s), angles(&s)), (1, vec![30.0]));
    }
}

#[test]
fn an_angle_that_cannot_be_added_changes_nothing() {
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
    for across in [false, true] {
        for lock in [json!({"kind": "lock", "entities": [], "elements": ends}), json!({"kind": "lock", "entities": [0]})] {
            let (mut s, edge) = line_and_side(across);
            s.execute("constrain", &lock).unwrap();
            refused(&mut s, edge);
        }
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
    // (Across the board, the top's left edge is only a point.)
    let edge = edges_where(&s, 0, |p| (p[0] + 200.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3)[0];
    let err = side_angle(&mut s, 0, edge, 30.0).unwrap_err().to_string();
    assert!(err.contains("pick a straight body edge"), "{err}");
}

/// As a distance to a side does.
#[test]
fn an_angle_that_no_longer_fits_lets_go_until_it_does() {
    // A level line at 10 degrees to the top of a board turned by 10, which is then turned by 20.
    let (mut s, edge) = turned_board(true, 10.0, 0.0);
    s.execute("constrain", &json!({"kind": "horizontal_vertical", "entities": [0]})).unwrap();
    side_angle(&mut s, 0, edge, 10.0).unwrap();
    turn_to(&mut s, 20.0);
    no_errors(&s);
    reopen(&mut s);
    assert!(angles(&s).is_empty());
    assert_heading(&s, 0, 0.0);
    turn_to(&mut s, 10.0);
    no_errors(&s);
    reopen(&mut s);
    assert_eq!(angles(&s), [10.0]);
}

#[test]
fn a_joined_line_comes_along() {
    let (mut s, edge) = line_and_side(false);
    let (from, to) = (end_uv(&s, 0, 1), end_uv(&s, 0, 1) + DVec2::new(5.0, 30.0));
    s.execute("line", &json!({"a": from.to_array(), "b": to.to_array()})).unwrap();
    side_angle(&mut s, 0, edge, 30.0).unwrap();
    assert_eq!(angles(&s), [30.0]);
    assert_heading(&s, 0, 30.0);
    assert!(end_uv(&s, 0, 1).distance(end_uv(&s, 1, 0)) < 1e-9);
}

/// Later steps can number the edges afresh: the angle runs to the edge as it is at the sketch's own step.
#[test]
fn an_angle_typed_in_a_reopened_sketch_follows_its_edge() {
    let (mut s, was) = line_and_side(false);
    s.execute("exit_sketching", &json!({})).unwrap();
    let upright = edges_where(&s, 0, |p| (p[0] - 200.0).abs() < 1e-3 && (p[1] - 100.0).abs() < 1e-3);
    s.execute("fillet", &json!({"body": s.doc.bodies[0].id.0, "edges": upright, "radius": 5})).unwrap();
    reopen(&mut s);
    let edge = front_edge(&s, 20.0);
    assert_ne!(edge, was, "the fillet numbers it afresh");
    side_angle(&mut s, 0, edge, 30.0).unwrap();
    assert!(matches!(kept_angles(&s)[..], [Constraint::Angle { a: Element::BodyEdge { edge, .. }, .. }] if edge == was));
    reshape(&mut s);
    assert_eq!((links(&s), angles(&s)), (1, vec![30.0]));
    assert_heading(&s, 0, 30.0);
}

#[test]
fn an_angle_takes_one_line_and_one_edge() {
    use shapecraft_doc::Pick;
    let (mut s, edge) = line_and_side(false);
    s.execute("circle", &json!({"center": [0, 0], "radius": 5})).unwrap();
    let (body, sketch, other) = (s.doc.bodies[0].id, s.active_sketch.unwrap(), right_edge(&s)[0]);
    let [line, circle] = [0, 1].map(|entity| Pick::SketchEntity { sketch, entity });
    let [front, right] = [edge, other].map(|edge| Pick::Edge { body, edge });
    let was = s.active_sketch().unwrap().clone();
    for picks in [vec![line, front, right], vec![circle, front], vec![front, right], vec![line, circle, front]] {
        s.execute("select", &json!({ "picks": picks })).unwrap();
        let err = s.execute("constrain", &json!({"kind": "angle", "value": 30})).unwrap_err().to_string();
        assert!(err.contains("pick one line and one body edge"), "{picks:?}: {err}");
        assert_same(&s, &was);
    }
}

#[test]
fn an_angle_with_a_side_is_left_out_of_a_shapr_file() {
    let (mut s, edge) = line_and_side(false);
    side_angle(&mut s, 0, edge, 30.0).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    let dir = std::env::temp_dir().join(format!("shapecraft-angle-shapr-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("angle.shapr");
    s.execute("export_shapr", &json!({"path": path})).unwrap();
    let mut back = session();
    back.execute("import_file", &json!({"path": path})).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    let sketch = &back.doc.sketches[0];
    assert_eq!(sketch.entities.len(), 1);
    assert!(!sketch.constraints.iter().any(|c| matches!(c, Constraint::Angle { .. })));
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
fn a_step_with_an_angle_to_a_side_needs_file_version_9() {
    for across in [false, true] {
        let (mut s, edge) = line_and_side(across);
        assert!(file_version(&mut s, "no-angle") < 9);
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        let logged = last_logged(&s);
        assert_eq!((&logged["holds"][0]["kind"], &logged["holds"][1]["edge"]), (&json!("segment"), &json!(edge)));
        assert_eq!(file_version(&mut s, "angle"), 9);
        s.selection = vec![shapecraft_doc::Pick::SketchEntity { sketch: s.active_sketch.unwrap(), entity: 0 }];
        s.execute("delete", &json!({})).unwrap();
        assert!(s.active_sketch().unwrap().constraints.is_empty());
        assert_eq!(file_version(&mut s, "angle-step"), 9);
    }
}

/// Types an angle between line 0 and an edge of the first body as the variable `q`, which is `value`.
fn variable_angle(s: &mut Session, edge: u32, value: f64) {
    s.execute("set_variable", &json!({"name": "q", "value": value, "kind": "angle"})).unwrap();
    let side = Element::BodyEdge { body: s.doc.bodies[0].id, edge, shape: EdgeShape::Line([0, 0, 1, 1]), far: false };
    s.execute("constrain", &json!({"kind": "angle", "elements": [Element::Segment { entity: 0, index: 0 }, side], "value": "q"})).unwrap();
}

/// Leaves the sketch, gives the variable `q` another value and opens the sketch again.
fn turn_variable(s: &mut Session, value: f64) {
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("set_variable", &json!({"name": "q", "value": value, "kind": "angle"})).unwrap();
    no_errors(s);
    reopen(s);
}

#[test]
fn an_angle_with_a_side_follows_its_variable_past_90() {
    for across in [false, true] {
        let sign = if across { -1.0 } else { 1.0 };
        for (from, to) in
            [(30.0, 45.0), (30.0, 91.0), (30.0, 150.0), (150.0, 100.0), (150.0, 89.0), (150.0, 30.0), (90.0, 30.0), (90.0, 150.0)]
        {
            let (mut s, edge) = line_and_side(across);
            variable_angle(&mut s, edge, from);
            let turned = |s: &Session, to: f64| {
                assert_heading(s, 0, sign * to);
                assert_eq!((links(s), angles(s)), (1, vec![to]));
            };
            turned(&s, from);
            turn_variable(&mut s, to);
            turned(&s, to);
            widen(&mut s);
            turned(&s, to);
            turn_variable(&mut s, from);
            turned(&s, from);
        }
    }
}

#[test]
fn an_angle_with_a_side_follows_its_variable_after_saving() {
    let (mut s, edge) = line_and_side(false);
    variable_angle(&mut s, edge, 30.0);
    s.execute("exit_sketching", &json!({})).unwrap();
    let mut loaded = saved_and_loaded(&mut s, "variable-angle");
    reopen(&mut loaded);
    turn_variable(&mut loaded, 100.0);
    assert_heading(&loaded, 0, 100.0);
}

#[test]
fn an_angle_recorded_without_its_value_still_rebuilds() {
    let (mut s, edge) = line_and_side(false);
    side_angle(&mut s, 0, edge, 30.0).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    let step = s.doc.history.iter_mut().flat_map(|h| &mut h.entries).find(|e| e.command == "constrain").unwrap();
    let left = step.params.as_object_mut().unwrap().remove("left");
    assert_eq!(left, Some(json!(30.0)));
    s.execute("edit_step", &json!({"step": 0, "params": {"width": 300}})).unwrap();
    no_errors(&s);
    reopen(&mut s);
    assert_heading(&s, 0, 30.0);
    assert_eq!((links(&s), angles(&s)), (1, vec![30.0]));
}

/// What a later step does to line 0, which has an angle to `edge`.
#[derive(Clone, Copy, Debug)]
enum Later {
    Length(f64),
    Distance,
    Drag,
}

fn change_later(s: &mut Session, edge: u32, later: Later) {
    match later {
        Later::Length(value) => s.execute("constrain", &json!({"kind": "distance", "entities": [0], "value": value})).unwrap(),
        Later::Distance => side_distance(s, Element::Point { entity: 0, index: 0 }, edge, 50.0).unwrap(),
        Later::Drag => {
            let (a, b) = (end_uv(s, 0, 0), end_uv(s, 0, 1) + (end_uv(s, 0, 1) - end_uv(s, 0, 0)) * 0.8);
            let line = json!({"type": "line", "a": a.to_array(), "b": b.to_array()});
            let sketch = s.active_sketch.unwrap().0;
            s.execute("set_entity", &json!({"sketch": sketch, "entity": 0, "value": line, "keep_sizes": true})).unwrap()
        }
    };
}

const LATER: [Later; 5] = [Later::Length(10.0), Later::Length(45.0), Later::Length(90.0), Later::Distance, Later::Drag];

#[test]
fn a_line_changed_after_its_angle_follows_the_variable() {
    let mut wrong = Vec::new();
    for across in [false, true] {
        for later in LATER {
            for (from, to) in [(30.0, 80.0), (30.0, 89.0), (30.0, 100.0), (30.0, 150.0), (150.0, 30.0)] {
                let (mut s, edge) = line_and_side(across);
                variable_angle(&mut s, edge, from);
                change_later(&mut s, edge, later);
                let (long, start) = (end_uv(&s, 0, 0).distance(end_uv(&s, 0, 1)), heading(&s, 0));
                for value in [to, from] {
                    turn_variable(&mut s, value);
                    let turned = if across { from - value } else { value - from };
                    let off = (heading(&s, 0) - start - turned + 180.0).rem_euclid(360.0) - 180.0;
                    let length = end_uv(&s, 0, 0).distance(end_uv(&s, 0, 1));
                    // (A distance can stretch a line whose length isn't typed.)
                    let stretched = !matches!(later, Later::Distance) && (length - long).abs() > 1e-4;
                    if off.abs() > 1e-5 || stretched || angles(&s) != [value] {
                        wrong.push(format!("{across} {later:?} {from} to {to}, at {value}: {off:.2} off, {length:.2} long, not {long:.2}"));
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn a_line_changed_after_its_angle_follows_the_side() {
    let mut wrong = Vec::new();
    for later in LATER {
        let (mut s, edge) = turned_board(false, 10.0, 25.0);
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        change_later(&mut s, edge, later);
        let from = heading(&s, 0);
        for angle in [50.0, 5.0, 10.0] {
            turn_to(&mut s, angle);
            no_errors(&s);
            reopen(&mut s);
            let off = (heading(&s, 0) - from - (angle - 10.0) + 180.0).rem_euclid(360.0) - 180.0;
            if off.abs() > 1e-5 || angles(&s) != [30.0] {
                wrong.push(format!("{later:?} at {angle}: {off:.2} off, {:?}", angles(&s)));
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn a_joined_line_stays_joined_when_a_line_changed_after_its_angle_turns() {
    for at in [0, 1] {
        let (mut s, edge) = line_and_side(false);
        let from = end_uv(&s, 0, at);
        let to = from + DVec2::new(5.0, 30.0);
        s.execute("line", &json!({"a": from.to_array(), "b": to.to_array()})).unwrap();
        variable_angle(&mut s, edge, 30.0);
        change_later(&mut s, edge, Later::Length(45.0));
        for value in [100.0, 30.0] {
            turn_variable(&mut s, value);
            assert_heading(&s, 0, value);
            assert!(end_uv(&s, 0, at).distance(end_uv(&s, 1, 0)) < 1e-6, "{at} {value}");
        }
    }
}

/// A body step while the sketch is open shortens the edge that a dimension runs to.
#[test]
fn a_dimension_to_an_edge_cut_short_since_stays_deleted_or_moved() {
    let mut wrong = Vec::new();
    for corner in [200.0, -200.0] {
        for kind in ["angle", "point_distance"] {
            for (delete, by_index) in [(true, false), (true, true), (false, false)] {
                let (mut s, edge) = line_and_side(false);
                if kind == "angle" {
                    side_angle(&mut s, 0, edge, 30.0).unwrap();
                } else {
                    side_distance(&mut s, Element::Point { entity: 0, index: 0 }, edge, 30.0).unwrap();
                }
                let upright = edges_where(&s, 0, |p| (p[0] - corner).abs() < 1e-3 && (p[1] + 100.0).abs() < 1e-3);
                let body = s.doc.bodies[0].id.0;
                s.execute("fillet", &json!({"body": body, "edges": upright, "radius": 5})).unwrap();
                let elements = s.active_sketch().unwrap().constraints.last().unwrap().elements();
                let named = json!({"kind": kind, "elements": elements});
                if by_index {
                    let index = s.active_sketch().unwrap().constraints.len() - 1;
                    s.execute("delete_constraint", &json!({"index": index})).unwrap();
                } else if delete {
                    s.execute("delete_constraint", &named).unwrap();
                } else {
                    let mut moved = named;
                    (moved["along"], moved["out"]) = (json!(0.3), json!(12.0));
                    s.execute("place_dimension", &moved).unwrap();
                }
                // (Read off the model after every step: the change is in a step of its own, after the fillet.)
                let sketch = s.active_sketch.unwrap();
                let to_body = |s: &Session| s.doc.sketch(sketch).unwrap().constraints.iter().filter(|c| c.on_body()).count();
                let placed = |s: &Session| {
                    s.doc.sketch(sketch).unwrap().constraints.iter().any(|c| match c {
                        Constraint::PointDistance { spot: Some(at), .. } => (at.along, at.out) == (0.3, 12.0),
                        Constraint::Angle { spot: Some(at), .. } => (at.along, at.out) == (0.3, 12.0),
                        _ => false,
                    })
                };
                assert_eq!((to_body(&s), placed(&s)), if delete { (0, false) } else { (1, true) });
                s.execute("exit_sketching", &json!({})).unwrap();
                s.execute("edit_step", &json!({"step": 0, "params": {"width": 300}})).unwrap();
                no_errors(&s);
                if (to_body(&s), placed(&s)) != if delete { (0, false) } else { (1, true) } {
                    wrong.push(format!(
                        "{corner} {kind}, deleted {delete}, by index {by_index}: {} links, placed {}",
                        to_body(&s),
                        placed(&s)
                    ));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Line 0 from the board's corner has an angle to its front edge, and the free end of line 1, joined to it, is dragged.
#[test]
fn a_dragged_neighbor_keeps_the_links_when_the_board_grows() {
    let mut wrong = Vec::new();
    for [length, width] in [[600.0, 260.0], [800.0, 400.0], [600.0, 200.0], [300.0, 150.0], [400.0, 200.0]] {
        let mut s = session();
        board(&mut s);
        let turned = |degrees: f64, long: f64| DVec2::from_angle(degrees.to_radians()) * long;
        let joint = DVec2::new(-200.0, -100.0) + turned(20.0, 60.0);
        draw(&mut s, [-200.0, -100.0], joint.to_array());
        draw(&mut s, joint.to_array(), (joint + turned(70.0, 40.0)).to_array());
        let edge = front_edge(&s, 20.0);
        side_angle(&mut s, 0, edge, 30.0).unwrap();
        side_angle(&mut s, 1, edge, 70.0).unwrap();
        let (a, b) = (end_uv(&s, 1, 0), end_uv(&s, 1, 1) + DVec2::new(12.0, 25.0));
        let line = json!({"type": "line", "a": a.to_array(), "b": b.to_array()});
        let sketch = s.active_sketch.unwrap().0;
        s.execute("set_entity", &json!({"sketch": sketch, "entity": 1, "value": line, "keep_sizes": true})).unwrap();
        let (kept, was) = (links(&s), angles(&s));
        edit_first_step(&mut s, json!({"length": length, "width": width}));
        let joined = end_uv(&s, 0, 1).distance(end_uv(&s, 1, 0)) < 1e-5;
        if (links(&s), angles(&s)) != (kept, was.clone()) || !joined || (heading(&s, 0) - 30.0).abs() > 1e-5 {
            wrong.push(format!(
                "{length} x {width}: {} of {kept} links, {:?} not {was:?}, {:.2}, joined {joined}",
                links(&s),
                angles(&s),
                heading(&s, 0)
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn a_variable_that_is_no_angle_is_refused_and_drops_no_links() {
    let (mut s, edge) = line_and_side(false);
    side_distance(&mut s, Element::Point { entity: 0, index: 0 }, edge, 40.0).unwrap();
    variable_angle(&mut s, edge, 30.0);
    let sketch = s.active_sketch.unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    let was = s.doc.sketch(sketch).unwrap().clone();
    for value in [0.0, 180.0, 200.0, -30.0] {
        let error = s.execute("set_variable", &json!({"name": "q", "value": value, "kind": "angle"})).map(|_| value).unwrap_err();
        assert!(error.to_string().contains("between 0° and 180°"), "{value}: {error}");
        assert_eq!(s.doc.sketch(sketch).unwrap().constraints, was.constraints, "{value}");
        assert_eq!(s.doc.variables[0].expr, "30");
    }
}
