//! Paint carried to an earlier model: only on faces that are the same.

use serde_json::json;
use shapecraft_doc::{ItemId, Pick};

use super::*;

const RED: [f32; 3] = [1.0, 0.0, 0.0];

/// The first body's faces that look along `dir`.
fn facing(s: &Session, dir: glam::DVec3) -> Vec<u32> {
    let b = &s.doc.bodies[0].shape;
    let looks = |f: &u32| s.kernel.face_plane(b, *f).unwrap().is_some_and(|p| p.normal.dot(dir) > 0.99);
    (0..s.kernel.face_count(b).unwrap()).filter(looks).collect()
}

/// A 20 mm box, as it was, and as it is once `later` was cut out of it.
fn cut(later: serde_json::Value) -> (Session, shapecraft_doc::Document, ItemId) {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
    let was = s.doc.clone();
    s.execute("primitive", &later).unwrap();
    let body = was.bodies[0].id;
    (s, was, body)
}

#[test]
fn a_face_cut_in_two_since_is_painted_when_both_pieces_are() {
    let (mut s, mut was, body) =
        cut(json!({"kind": "box", "at": [0, 0, 10], "length": 4, "width": 40, "height": 40, "result": "subtract"}));
    let top = {
        let mut before = s.fork();
        before.doc = was.clone();
        facing(&before, glam::DVec3::Z)
    };
    let pieces: Vec<u32> = facing(&s, glam::DVec3::Z)
        .into_iter()
        .filter(|f| (s.kernel.face_plane(&s.doc.bodies[0].shape, *f).unwrap().unwrap().origin.z - 20.0).abs() < 1e-6)
        .collect();
    assert_eq!((top.len(), pieces.len()), (1, 2));
    s.execute("set_face_color", &json!({"body": body.0, "faces": [pieces[0]], "color": RED})).unwrap();
    s.carry_paint(&mut was, &s.doc, &[]);
    assert_eq!(was.bodies[0].face_colors, []);
    s.execute("set_face_color", &json!({"body": body.0, "faces": [pieces[1]], "color": RED})).unwrap();
    s.carry_paint(&mut was, &s.doc, &[]);
    assert_eq!(was.bodies[0].face_colors, [(top[0], RED)]);
}

#[test]
fn a_new_wall_in_place_of_a_side_is_another_face() {
    // The whole +X side is cut away, 2 mm deep.
    let (mut s, mut was, body) =
        cut(json!({"kind": "box", "at": [18, 0, -5], "length": 20, "width": 40, "height": 40, "result": "subtract"}));
    let wall = facing(&s, glam::DVec3::X);
    s.execute("set_face_color", &json!({"body": body.0, "faces": wall, "color": RED})).unwrap();
    s.carry_paint(&mut was, &s.doc, &[]);
    assert_eq!(was.bodies[0].face_colors, []);
}

#[test]
fn paint_taken_off_since_goes_from_the_earlier_model_too() {
    let (s, mut was, _) = cut(json!({"kind": "box", "at": [10, 10, 0], "length": 4, "width": 4, "height": 40, "result": "subtract"}));
    was.bodies[0].face_colors = vec![(0, RED)];
    was.bodies[0].appearance = Some(shapecraft_doc::Appearance::default());
    s.carry_paint(&mut was, &s.doc, &[]);
    assert_eq!((&was.bodies[0].face_colors[..], &was.bodies[0].appearance), (&[][..], &None));
}

#[test]
fn moved_faces_that_look_alike_are_not_taken_for_each_other() {
    // Two holes through a block, both made smaller.
    let (mut s, _, body) = cut(json!({"kind": "cylinder", "at": [-5, 0, 0], "diameter": 6, "height": 20, "result": "subtract"}));
    s.execute("primitive", &json!({"kind": "cylinder", "at": [5, 0, 0], "diameter": 6, "height": 20, "result": "subtract"})).unwrap();
    let walls = |s: &Session| -> Vec<u32> {
        let b = &s.doc.bodies[0].shape;
        (0..s.kernel.face_count(b).unwrap()).filter(|f| s.kernel.face_plane(b, *f).unwrap().is_none()).collect()
    };
    let mut was = s.doc.clone();
    let old = walls(&s);
    assert_eq!(old.len(), 2);
    let moved: Vec<Pick> = old.iter().map(|&face| Pick::Face { body, face }).collect();
    s.execute("offset_face", &json!({"body": body.0, "faces": old, "distance": 1})).unwrap();
    s.execute("set_face_color", &json!({"body": body.0, "faces": walls(&s), "color": RED})).unwrap();
    s.carry_paint(&mut was, &s.doc, &moved);
    assert_eq!(was.bodies[0].face_colors, []);
}

#[test]
fn a_decal_on_a_body_made_since_is_left_out() {
    let mut s = session();
    let was = s.doc.clone();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
    let decal = shapecraft_doc::Decal {
        id: ItemId(90),
        image: ItemId(91),
        body: s.doc.bodies[0].id,
        face: 0,
        center: glam::DVec3::ZERO,
        normal: glam::DVec3::Z,
        up: glam::DVec3::Y,
        size: 1.0,
        scale: 1.0,
        rotate: 0.0,
        opacity: 1.0,
        projection: shapecraft_doc::Projection::Planar,
        axis: None,
        extend: false,
    };
    s.doc.decals.push(decal);
    let mut earlier = was;
    s.carry_paint(&mut earlier, &s.doc, &[]);
    assert_eq!(earlier.decals, []);
}

#[test]
fn a_moved_face_keeps_its_paint() {
    for (kind, distance) in [("box", 2), ("box", -3), ("cylinder", 1), ("cylinder", -1)] {
        let mut s = session();
        s.execute("primitive", &json!({"kind": kind, "at": [0, 0, 0], "length": 20, "width": 20, "diameter": 20, "height": 20})).unwrap();
        let mut was = s.doc.clone();
        let body = was.bodies[0].id;
        // The box's top, the cylinder's wall.
        let face = |s: &Session| {
            let b = &s.doc.bodies[0].shape;
            let plane = |f: u32| s.kernel.face_plane(b, f).unwrap();
            let is = |f: &u32| if kind == "box" { plane(*f).is_some_and(|p| p.normal.z > 0.99) } else { plane(*f).is_none() };
            (0..s.kernel.face_count(b).unwrap()).find(is).unwrap()
        };
        let old = face(&s);
        s.execute("offset_face", &json!({"body": body.0, "faces": [old], "distance": distance})).unwrap();
        let new = face(&s);
        s.execute("set_face_color", &json!({"body": body.0, "faces": [new], "color": RED})).unwrap();
        s.carry_paint(&mut was, &s.doc, &[Pick::Face { body, face: old }]);
        assert_eq!(was.bodies[0].face_colors, [(old, RED)], "{kind} {distance}");
    }
}
