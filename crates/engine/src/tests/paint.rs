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

fn decal(body: ItemId, face: u32) -> shapecraft_doc::Decal {
    shapecraft_doc::Decal {
        id: ItemId(90),
        image: ItemId(91),
        body,
        face,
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
    }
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

/// The one face of the first body that looks along `dir` and is `far` from the origin that way.
fn facing_at(s: &Session, dir: glam::DVec3, far: f64) -> u32 {
    let at = |f: &u32| s.kernel.face_plane(&s.doc.bodies[0].shape, *f).unwrap().unwrap().origin.dot(dir);
    let all: Vec<u32> = facing(s, dir).into_iter().filter(|f| (at(f) - far).abs() < 1e-6).collect();
    assert_eq!(all.len(), 1);
    all[0]
}

/// What `was` is given of a color and a decal on `face` of the model as it is.
fn carried(s: &mut Session, mut was: shapecraft_doc::Document, face: u32, moved: &[Pick]) -> (usize, usize) {
    let body = s.doc.bodies[0].id;
    s.execute("set_face_color", &json!({"body": body.0, "faces": [face], "color": RED})).unwrap();
    s.doc.decals.push(decal(body, face));
    s.carry_paint(&mut was, &s.doc, moved);
    (was.bodies[0].face_colors.len(), was.decals.len())
}

/// A face's own material: set, kept in the file, carried to an earlier model, recolored, and taken off again (#255).
#[test]
fn a_face_has_a_material_of_its_own() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
    let body = s.doc.bodies[0].id;
    let look = json!({"name": "Gold", "color": [1.0, 0.8, 0.3], "metal": 1, "roughness": 0.1});
    let faces = json!([{"body": body.0, "face": 2}, {"body": body.0, "face": 4}]);
    s.execute("set_appearance", &json!({"faces": faces, "appearance": look})).unwrap();
    for wrong in [
        json!({"faces": [{"body": body.0, "face": 99}]}),
        json!({"faces": [{"body": 99, "face": 0}]}),
        json!({"body": body.0, "faces": [99]}),
    ] {
        let mut wrong = wrong;
        wrong["appearance"] = look.clone();
        assert!(s.execute("set_appearance", &wrong).is_err(), "{wrong}");
    }
    let check = |doc: &shapecraft_doc::Document| {
        let b = &doc.bodies[0];
        assert!(b.appearance.is_none() && b.face_appearances.len() == 2 && b.face_colors.len() == 2);
        let a = b.face_look(4);
        assert_eq!((a.name.as_str(), a.color, a.metal), ("Gold", [1.0, 0.8, 0.3], 1.0));
        assert!((a.gloss - 0.9).abs() < 1e-6 && b.face_look(0) == shapecraft_doc::Appearance::default());
    };
    check(&s.doc);
    let dir = std::env::temp_dir().join(format!("sc-face-look-{}", std::process::id()));
    s.execute("save", &json!({"path": dir.to_string_lossy()})).unwrap();
    check(&shapecraft_doc::project::load(s.kernel.as_ref(), &dir).unwrap());
    let _ = std::fs::remove_dir_all(&dir);
    let mut was = s.doc.clone();
    was.bodies[0].face_appearances.clear();
    was.bodies[0].face_colors.clear();
    s.carry_paint(&mut was, &s.doc, &[]);
    check(&was);
    s.execute("set_face_color", &json!({"body": body.0, "faces": [4], "color": RED})).unwrap();
    let a = s.doc.bodies[0].face_look(4);
    assert!(a.color == RED && a.metal == 1.0, "a new color keeps the finish");
    s.execute("set_appearance", &json!({"body": body.0, "faces": [2, 4], "appearance": null})).unwrap();
    assert!(s.doc.bodies[0].face_appearances.is_empty() && s.doc.bodies[0].face_colors.is_empty());
}

/// What a fillet elsewhere on the body does to painted faces: they stay painted, and only they are.
#[test]
fn paint_stays_on_its_faces_when_the_body_changes() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
    let body = s.doc.bodies[0].id;
    let top = facing(&s, glam::DVec3::Z)[0];
    s.execute("set_appearance", &json!({"body": body.0, "faces": [top], "appearance": "Polished Gold"})).unwrap();
    s.execute("primitive", &json!({"kind": "box", "at": [10, 10, 0], "length": 8, "width": 8, "height": 60, "result": "subtract"}))
        .unwrap();
    s.execute("fillet", &json!({"body": body.0, "edges": [0], "radius": 2})).unwrap();
    let painted = |s: &Session| -> (Vec<u32>, Vec<u32>) {
        let b = &s.doc.bodies[0];
        (b.face_appearances.iter().map(|(f, _)| *f).collect(), b.face_colors.iter().map(|(f, _)| *f).collect())
    };
    let top = facing(&s, glam::DVec3::Z);
    assert_eq!(painted(&s), (top.clone(), top));
    // Taken back, and with an earlier step changed, which rebuilds the model.
    s.execute("undo", &json!({})).unwrap();
    let top = facing(&s, glam::DVec3::Z);
    assert_eq!(painted(&s), (top.clone(), top));
    s.execute("redo", &json!({})).unwrap();
    let rebuilt = s.doc.history.len();
    s.execute("rebuild_bodies", &json!({})).unwrap();
    let top = facing(&s, glam::DVec3::Z);
    assert_eq!((painted(&s), s.doc.history.len()), ((top.clone(), top), rebuilt));
}

/// Each of a cut face's pieces has its paint, and a body joined to another brings its own along.
#[test]
fn paint_goes_along_into_pieces_and_joined_bodies() {
    let mut s = session();
    for (x, look) in [(0, "Polished Gold"), (19, "Polished Copper")] {
        s.execute("primitive", &json!({"kind": "box", "at": [x, 0, 0], "length": 20, "width": 20, "height": 20 + x})).unwrap();
        let body = s.doc.bodies.last().unwrap().id;
        let shape = s.doc.bodies.last().unwrap().shape.clone();
        let top = (0..6).find(|f| s.kernel.face_plane(&shape, *f).unwrap().unwrap().normal.z > 0.9).unwrap();
        s.execute("set_appearance", &json!({"faces": [{"body": body.0, "face": top}], "appearance": look})).unwrap();
    }
    let (a, b) = (s.doc.bodies[0].id, s.doc.bodies[1].id);
    s.execute("union", &json!({"target": a.0, "tools": [b.0]})).unwrap();
    s.execute("primitive", &json!({"kind": "box", "at": [19, 0, 30], "length": 4, "width": 90, "height": 40, "result": "subtract"}))
        .unwrap();
    let body = &s.doc.bodies[0];
    let z = |f: u32| s.kernel.face_plane(&body.shape, f).unwrap().unwrap().origin.z.round();
    let mut got: Vec<(f64, &str)> = body.face_appearances.iter().map(|(f, a)| (z(*f), a.name.as_str())).collect();
    got.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert_eq!(got, [(20.0, "Gold"), (39.0, "Copper"), (39.0, "Copper")]);
}

/// A decal stays on its face too.
#[test]
fn a_decal_stays_on_its_face_when_the_body_changes() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
    let body = s.doc.bodies[0].id;
    let mut on_top = decal(body, facing(&s, glam::DVec3::Z)[0]);
    on_top.center = glam::DVec3::new(0.0, 0.0, 20.0);
    s.doc.decals.push(on_top);
    s.execute("primitive", &json!({"kind": "box", "at": [10, 10, 0], "length": 8, "width": 8, "height": 60, "result": "subtract"}))
        .unwrap();
    s.execute("fillet", &json!({"body": body.0, "edges": [0], "radius": 2})).unwrap();
    assert_eq!([s.doc.decals[0].face], facing(&s, glam::DVec3::Z)[..]);
    s.execute("rebuild_bodies", &json!({})).unwrap();
    assert_eq!([s.doc.decals[0].face], facing(&s, glam::DVec3::Z)[..]);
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
    s.doc.decals.push(decal(s.doc.bodies[0].id, 0));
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

#[test]
fn a_new_face_level_with_one_that_is_gone_is_another_face() {
    // A boss on a plate is cut away, and one as high is added at the other end.
    let mut s = session();
    let boss = |x: i32, height: i32, result: &str| json!({"kind": "box", "at": [x, 0, if result == "subtract" { 10 } else { 0 }], "length": 10, "width": 10, "height": height, "result": result});
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 100, "width": 40, "height": 10})).unwrap();
    s.execute("primitive", &boss(-30, 20, "union")).unwrap();
    let was = s.doc.clone();
    s.execute("primitive", &boss(-30, 20, "subtract")).unwrap();
    s.execute("primitive", &boss(30, 20, "union")).unwrap();
    assert_eq!(s.doc.bodies.len(), 1);
    let top = facing_at(&s, glam::DVec3::Z, 20.0);
    assert_eq!(carried(&mut s, was, top, &[]), (0, 0));
}

#[test]
fn a_side_that_grew_with_a_moved_face_keeps_its_paint() {
    // Up to more than twice as high: the middle of the side now is above the side as it was.
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
    let mut was = s.doc.clone();
    let body = was.bodies[0].id;
    let (top, side) = (facing(&s, glam::DVec3::Z)[0], facing(&s, glam::DVec3::X)[0]);
    s.execute("offset_face", &json!({"body": body.0, "faces": [top], "distance": 45})).unwrap();
    let now = facing(&s, glam::DVec3::X)[0];
    s.execute("set_face_color", &json!({"body": body.0, "faces": [now], "color": RED})).unwrap();
    s.doc.decals.push(decal(body, now));
    s.carry_paint(&mut was, &s.doc, &[Pick::Face { body, face: top }]);
    assert_eq!((&was.bodies[0].face_colors, was.decals[0].face), (&vec![(side, RED)], side));
}

#[test]
fn a_rounding_beside_a_moved_wall_is_not_taken_for_it() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 20, "height": 20})).unwrap();
    let body = s.doc.bodies[0].id;
    s.execute("fillet", &json!({"body": body.0, "edges": [0], "radius": 2})).unwrap();
    // The wall is the larger of the two round faces.
    let round = |s: &Session| {
        let b = &s.doc.bodies[0].shape;
        let area = |f: &u32| s.kernel.measure(b, shapecraft_kernel::SubShape::Face(*f)).unwrap().0;
        let mut all: Vec<u32> = (0..s.kernel.face_count(b).unwrap()).filter(|f| s.kernel.face_plane(b, *f).unwrap().is_none()).collect();
        all.sort_by(|a, b| area(b).total_cmp(&area(a)));
        assert_eq!(all.len(), 2);
        (all[0], all[1])
    };
    let mut was = s.doc.clone();
    let (wall, _) = round(&s);
    s.execute("offset_face", &json!({"body": body.0, "faces": [wall], "distance": 1})).unwrap();
    s.execute("set_face_color", &json!({"body": body.0, "faces": [round(&s).1], "color": RED})).unwrap();
    s.carry_paint(&mut was, &s.doc, &[Pick::Face { body, face: wall }]);
    assert!(was.bodies[0].face_colors.iter().all(|(f, _)| *f != wall), "{:?}", was.bodies[0].face_colors);
}

#[test]
fn a_wall_through_the_place_of_a_face_is_another_face() {
    // The box is made twice as high and halved: the middle of the cut is where the middle of the top was.
    let (mut s, was, _) = cut(json!({"kind": "box", "at": [0, 0, 20], "length": 20, "width": 20, "height": 20, "result": "union"}));
    s.execute("primitive", &json!({"kind": "box", "at": [10, 0, 0], "length": 20, "width": 40, "height": 40, "result": "subtract"}))
        .unwrap();
    let wall = facing_at(&s, glam::DVec3::X, 0.0);
    assert_eq!(carried(&mut s, was, wall, &[]), (0, 0));
}

#[test]
fn a_face_in_place_of_two_is_neither() {
    // A slot across the top is filled again.
    let slot = |result: &str| json!({"kind": "box", "at": [0, 0, 10], "length": 4, "width": 20, "height": 10, "result": result});
    let (mut s, _, _) = cut(slot("subtract"));
    let was = s.doc.clone();
    s.execute("primitive", &slot("union")).unwrap();
    let top = facing_at(&s, glam::DVec3::Z, 20.0);
    assert_eq!(carried(&mut s, was, top, &[]), (0, 0));
}

#[test]
fn a_face_that_looks_like_a_moved_one_is_another_face() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 20, "width": 20, "height": 20})).unwrap();
    let (was, body, top) = (s.doc.clone(), s.doc.bodies[0].id, facing(&s, glam::DVec3::Z)[0]);
    s.execute("offset_face", &json!({"body": body.0, "faces": [top], "distance": 2})).unwrap();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 22], "length": 5, "width": 5, "height": 5, "result": "union"})).unwrap();
    let boss = facing_at(&s, glam::DVec3::Z, 27.0);
    assert_eq!(carried(&mut s, was, boss, &[Pick::Face { body, face: top }]), (0, 0));
}
