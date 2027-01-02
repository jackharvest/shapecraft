//! Edge and face features: fillet, chamfer, shell, offset and replace face, and project as edge.

use serde_json::json;
use shapecraft_doc::Pick;

use super::{edges_where, face_facing, holed_block, session, top_face, volume};
use crate::Session;
use shapecraft_kernel::EdgeCurve;

#[test]
fn shell_revolve_mirror_chamfer() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [10, 10]})).unwrap();
    let out = s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 10})).unwrap();
    let top = out.value["face"].as_u64().unwrap();
    // The cap is selected after extrude, so Shell opens it.
    s.execute("shell", &json!({"thickness": 1})).unwrap();
    assert!((volume(&mut s) - 424.0).abs() < 1e-3);
    let _ = top;
    s.execute("undo", &json!({})).unwrap();
    s.execute("chamfer", &json!({"body": 2, "distance": 1})).unwrap();
    assert!(volume(&mut s) < 1000.0);

    let mut s = session();
    s.execute("sketch", &json!({"plane": "xz"})).unwrap();
    s.execute("rectangle", &json!({"corner": [4, 0], "opposite": [5, 10]})).unwrap();
    s.execute("revolve", &json!({"sketch": 1, "region": 0, "axis": "v"})).unwrap();
    let v = volume(&mut s);
    assert!((v - std::f64::consts::PI * 9.0 * 10.0).abs() < 1e-3, "{v}");
    s.execute("mirror", &json!({"items": [2], "origin": [20, 0, 0], "normal": [1, 0, 0]})).unwrap();
    assert_eq!(s.doc.bodies.len(), 2);
    assert!((volume(&mut s) - 2.0 * v).abs() < 1e-3);
    s.execute("rotate", &json!({"items": [3], "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 90})).unwrap();
}

#[test]
fn project_a_face_with_a_hole() {
    use shapecraft_doc::SketchEntity;
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"center": [0, 0], "size": [20, 20]})).unwrap();
    s.execute("circle", &json!({"center": [0, 0], "radius": 3})).unwrap();
    let sk = s.active_sketch.unwrap();
    let ring = s.active_sketch().unwrap().regions().iter().max_by(|a, b| a.area.total_cmp(&b.area)).unwrap().index;
    s.execute("extrude", &json!({"sketch": sk.0, "region": ring, "distance": 5})).unwrap();
    let v = s.execute("inspect", &json!({})).unwrap().value;
    let body = &v["bodies"][0];
    let top = body["faces"].as_array().unwrap().iter().find(|f| f["normal"][2].as_f64() == Some(1.0)).unwrap()["face"].as_u64().unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 20], "normal": [0, 0, 1]})).unwrap();
    s.execute("project", &json!({"faces": [{"body": body["id"], "face": top}]})).unwrap();
    let ents = &s.active_sketch().unwrap().entities;
    assert_eq!(ents.iter().filter(|e| matches!(e, SketchEntity::Line { .. })).count(), 4);
    assert!(ents.iter().any(|e| matches!(e, SketchEntity::Circle { radius, .. } if (radius - 3.0).abs() < 1e-9)));
    assert_eq!(s.active_sketch().unwrap().regions().len(), 2, "projected outline closes regions");
}

#[test]
fn offsetting_faces_keeps_fillets_and_chamfers() {
    let mut s = session();
    let body = holed_block(&mut s);
    let faces_before = s.doc.bodies[0].mesh.triangle_faces.iter().max().copied().unwrap();
    let v0 = volume(&mut s);
    // Pull the top up 3 mm: the filleted rim rides along, the chamfer's plane stays and its face grows.
    let top = top_face(&mut s);
    s.execute("offset_face", &json!({"body": body.0, "faces": [top], "distance": 3})).unwrap();
    let faces_after = s.doc.bodies[0].mesh.triangle_faces.iter().max().copied().unwrap();
    // Known: re-applying the fillet comes back with the hole wall and the fillet in two halves each.
    assert!(faces_after >= faces_before, "{faces_before} → {faces_after}");
    // The fillet's outer rim is at the new top with the same radius (hole 4 + fillet 1.5).
    let rim = edges_where(&s, 0, |p| {
        (p[2] - 23.0).abs() < 1e-3
            && ((p[0] - 10.0).powi(2) + (p[1] - 10.0).powi(2)).sqrt() > 5.4
            && ((p[0] - 10.0).powi(2) + (p[1] - 10.0).powi(2)).sqrt() < 5.6
    });
    assert!(!rim.is_empty(), "fillet rides along");
    // The chamfer keeps its plane (45° through y = 2 at the old top) and grows: its top edge is now at y = 5.
    let chamfer_top = edges_where(&s, 0, |p| (p[2] - 23.0).abs() < 1e-3 && (p[1] - 5.0).abs() < 1e-3);
    assert!(!chamfer_top.is_empty(), "the chamfer's face extends in its plane");
    let bb = s.kernel.bounds(&s.doc.bodies[0].shape).unwrap();
    assert!((bb.max.z - 23.0).abs() < 1e-6, "{bb:?}");
    assert!(volume(&mut s) > v0);
}

#[test]
fn a_fillet_face_finds_its_step() {
    let mut s = session();
    let body = holed_block(&mut s);
    let b = &s.doc.bodies[0];
    let faces = b.mesh.triangle_faces.iter().max().copied().unwrap();
    let found: Vec<_> = (0..=faces).filter_map(|f| crate::history::fillet_step_for(&s, body, f).map(|x| (f, x))).collect();
    assert_eq!(found.len(), 1, "only the rim's fillet is a fillet (the hole's wall isn't): {found:?}");
    let (face, (step, r, convex)) = found[0];
    assert!((r - 1.5).abs() < 1e-9 && convex);
    assert_eq!(s.doc.history[step].label, "Fillet 01");
    // Changing the radius edits that step; zero removes it.
    s.execute("edit_step", &json!({"step": step, "params": {"radius": 2.5}})).unwrap();
    assert!(crate::history::fillet_step_for(&s, body, face).is_some_and(|(_, r, _)| (r - 2.5).abs() < 1e-9));
    s.execute("delete_step", &json!({"step": step})).unwrap();
    assert!(!s.doc.history.iter().any(|h| h.kind == "fillet"));
}

#[test]
fn pulling_a_chamfer_face_out_shrinks_it_then_removes_it() {
    let mut s = session();
    let body = holed_block(&mut s);
    let v = s.execute("inspect", &json!({})).unwrap().value;
    let chamfer = v["bodies"][0]["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["normal"][1].as_f64().is_some_and(|y| (y + 0.7071).abs() < 1e-3))
        .unwrap()["face"]
        .as_u64()
        .unwrap();
    let v0 = volume(&mut s);
    s.execute("offset_face", &json!({"body": body.0, "faces": [chamfer], "distance": 0.5})).unwrap();
    assert!(volume(&mut s) > v0);
    s.execute("undo", &json!({})).unwrap();
    // Past the corner (2 / √2 ≈ 1.41 mm) the chamfer is gone: a sharp edge again (observed 367–368).
    s.execute("offset_face", &json!({"body": body.0, "faces": [chamfer], "distance": 1.6})).unwrap();
    let bb = s.kernel.bounds(&s.doc.bodies[0].shape).unwrap();
    assert!(bb.min.y.abs() < 1e-6 && (bb.max.z - 20.0).abs() < 1e-6, "{bb:?}");
    let sharp = edges_where(&s, 0, |p| p[1].abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3);
    assert_eq!(sharp.len(), 1, "the front top edge is sharp again");
}

#[test]
fn shell_with_every_face_picked_hollows_the_body() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [10, 10]})).unwrap();
    let out = s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10})).unwrap();
    let body = out.value["body"].as_u64().unwrap();
    s.execute("shell", &json!({"body": body, "faces": [0, 1, 2, 3, 4, 5], "thickness": 1})).unwrap();
    assert!((volume(&mut s) - (1000.0 - 512.0)).abs() < 1e-3, "{}", volume(&mut s));
}

#[test]
fn refilleting_after_a_face_move_keeps_whole_faces() {
    let mut s = session();
    let body = holed_block(&mut s);
    let count = |s: &Session| {
        let mut f = s.doc.bodies[0].mesh.triangle_faces.clone();
        f.sort_unstable();
        f.dedup();
        f.len()
    };
    let top = top_face(&mut s);
    s.execute("offset_face", &json!({"body": body.0, "faces": [top], "distance": 1.3})).unwrap();
    let after_move = count(&s);
    let b = &s.doc.bodies[0];
    let max = b.mesh.triangle_faces.iter().max().copied().unwrap();
    let face = (0..=max).find(|f| crate::history::fillet_step_for(&s, body, *f).is_some()).expect("the rim's fillet is still found");
    let (step, _, _) = crate::history::fillet_step_for(&s, body, face).unwrap();
    s.execute("edit_step", &json!({"step": step, "params": {"radius": 2.5}})).unwrap();
    assert_eq!(count(&s), after_move, "the hole wall and fillet stay whole");
}

#[test]
fn inside_corners_of_merged_bodies_fillet_and_chamfer() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 10]})).unwrap();
    let a = s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 10})).unwrap().value["body"]
        .as_u64()
        .unwrap();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [5, 5], "opposite": [15, 20]})).unwrap();
    let b = s.execute("extrude", &json!({"sketch": s.active_sketch.unwrap().0, "region": 0, "distance": 6})).unwrap().value["body"]
        .as_u64()
        .unwrap();
    s.execute("union", &json!({"target": a, "tools": [b]})).unwrap();
    let shape = s.doc.bodies[0].shape.clone();
    let n = s.kernel.edge_count(&shape).unwrap();
    // Every edge takes a small round and a small bevel, the inside ones where the parts meet included.
    for e in 0..n {
        assert!(s.kernel.fillet_edges(&shape, &[e], 0.5).is_ok(), "fillet edge {e}");
        assert!(s.kernel.chamfer_edges(&shape, &[e], 0.5).is_ok(), "chamfer edge {e}");
    }
}

#[test]
fn replace_face_meets_a_parallel_or_tilted_plane() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 20})).unwrap();
    let body = s.doc.bodies[0].id;
    let top = top_face(&mut s);
    // A parallel plane 25 mm up: the top rises to it.
    let up = s.execute("offset_plane", &json!({"from": "xy", "distance": 25})).unwrap().value["plane"].as_u64().unwrap();
    s.execute("replace_face", &json!({"body": body.0, "faces": [top], "to": {"plane": up}})).unwrap();
    let bb = s.kernel.bounds(&s.doc.bodies[0].shape).unwrap();
    assert!((bb.max.z - 25.0).abs() < 1e-6, "{bb:?}");
    assert!((volume(&mut s) - 20.0 * 20.0 * 25.0).abs() < 1e-3);
    s.execute("undo", &json!({})).unwrap();
    // A plane tilted along X through z = 15 at x = 0 and z = 25 at x = 20: half cut away, half added.
    let tilt =
        s.execute("plane_3points", &json!({"points": [[0, 0, 15], [0, 1, 15], [20, 0, 25]]})).unwrap().value["plane"].as_u64().unwrap();
    let top = top_face(&mut s);
    s.execute("replace_face", &json!({"body": body.0, "faces": [top], "to": {"plane": tilt}})).unwrap();
    let bb = s.kernel.bounds(&s.doc.bodies[0].shape).unwrap();
    assert!((bb.max.z - 25.0).abs() < 1e-6, "{bb:?}");
    assert!((volume(&mut s) - 20.0 * 20.0 * 20.0).abs() < 1e-3, "the wedge added equals the wedge cut");
    assert_eq!(s.doc.bodies.len(), 1);
    // A tilted plane wholly above the top: only added material.
    s.execute("undo", &json!({})).unwrap();
    let high =
        s.execute("plane_3points", &json!({"points": [[0, 0, 25], [0, 1, 25], [20, 0, 30]]})).unwrap().value["plane"].as_u64().unwrap();
    let top = top_face(&mut s);
    s.execute("replace_face", &json!({"body": body.0, "faces": [top], "to": {"plane": high}})).unwrap();
    assert!((volume(&mut s) - 20.0 * 20.0 * 27.5).abs() < 1e-3, "{}", volume(&mut s));
    // A side face can't be put on a horizontal plane.
    s.execute("undo", &json!({})).unwrap();
    let v = s.execute("inspect", &json!({})).unwrap().value;
    let side =
        v["bodies"][0]["faces"].as_array().unwrap().iter().find(|f| f["normal"][0].as_f64().is_some_and(|x| x > 0.999)).unwrap()["face"]
            .as_u64()
            .unwrap();
    let err = s.execute("replace_face", &json!({"body": body.0, "faces": [side], "to": {"plane": up}})).unwrap_err();
    assert!(err.to_string().contains("can't be replaced"), "{err}");
}

#[test]
fn project_as_edge_imprints_a_region_on_a_face() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 10})).unwrap();
    let body = s.doc.bodies[0].id;
    let v0 = volume(&mut s);
    let faces0 = s.kernel.face_count(&s.doc.bodies[0].shape).unwrap();
    // A circle on a plane 30 mm up, over the block's top.
    let up = s.execute("offset_plane", &json!({"from": "xy", "distance": 30})).unwrap().value["plane"].as_u64().unwrap();
    let sk = s.execute("sketch", &json!({"construction": up})).unwrap().value["sketch"].as_u64().unwrap();
    s.execute("circle", &json!({"center": [10, 10], "radius": 4})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    let top = top_face(&mut s);
    s.execute("project_edge", &json!({"to": {"body": body.0, "face": top}, "items": [{"sketch": sk, "region": 0}]})).unwrap();
    let shape = &s.doc.bodies[0].shape;
    assert_eq!(s.kernel.face_count(shape).unwrap(), faces0 + 1, "the top splits into a disc and a holed square");
    assert!((volume(&mut s) - v0).abs() < 1e-6, "the volume stays");
    let ring =
        edges_where(&s, 0, |p| (p[2] - 10.0).abs() < 1e-6 && (((p[0] - 10.0).powi(2) + (p[1] - 10.0).powi(2)).sqrt() - 4.0).abs() < 1e-3);
    assert!(!ring.is_empty(), "a circle edge on the top");
    // Nothing that lands on the face: refused.
    let side = s.execute("inspect", &json!({})).unwrap().value["bodies"][0]["faces"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["normal"][0].as_f64().is_some_and(|x| x > 0.999))
        .unwrap()["face"]
        .as_u64()
        .unwrap();
    assert!(s.execute("project_edge", &json!({"to": {"body": body.0, "face": side}, "items": [{"sketch": sk, "region": 0}]})).is_err());
}

/// The spline vase (radius 38 at both rims, 200 tall, axis Z). Returns the body.
fn vase(s: &mut Session) -> shapecraft_doc::ItemId {
    s.execute("sketch", &json!({"plane": "xz"})).unwrap();
    s.execute("line", &json!({"a": [0, 0], "b": [0, 200]})).unwrap();
    s.execute("spline", &json!({"control": true, "points": [[38, 200], [10, 140], [97.87290299967658, 56.661278000095976], [38, 0]]}))
        .unwrap();
    s.execute("line", &json!({"a": [0, 200], "b": [38, 200]})).unwrap();
    s.execute("line", &json!({"a": [0, 0], "b": [38, 0]})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("revolve", &json!({"sketch": 1, "region": 0, "axis": {"line": 0}, "angle": 360})).unwrap();
    s.doc.bodies[0].id
}

/// Faces of the first body that aren't flat, with their areas, smallest first.
fn curved_faces(s: &mut Session) -> Vec<(u64, f64)> {
    let body = s.doc.bodies[0].id;
    let v = s.execute("inspect", &json!({})).unwrap().value;
    let ids: Vec<u64> =
        v["bodies"][0]["faces"].as_array().unwrap().iter().filter(|f| f["planar"] == false).map(|f| f["face"].as_u64().unwrap()).collect();
    let mut out: Vec<(u64, f64)> = ids
        .into_iter()
        .map(|f| {
            let m = s.execute("measure", &json!({"picks": [{"kind": "face", "body": body.0, "face": f}]})).unwrap().value;
            (f, m["items"][0]["area_mm2"].as_f64().unwrap())
        })
        .collect();
    out.sort_by(|a, b| a.1.total_cmp(&b.1));
    out
}

/// A 2 mm wide rectangle (v from -300 to 300, past both rims whichever way the sketch is turned) on the plane through `origin` with `normal`, projected onto the
/// body's largest face that isn't flat. Returns the sketch id.
fn strip_on_vase(s: &mut Session, body: shapecraft_doc::ItemId, origin: [f64; 3], normal: [f64; 3]) -> u64 {
    let wall = curved_faces(s).last().unwrap().0;
    let x_dir = if normal[0].abs() > 0.5 { [0.0, 1.0, 0.0] } else { [1.0, 0.0, 0.0] };
    let sk = s.execute("sketch", &json!({"origin": origin, "normal": normal, "x_dir": x_dir})).unwrap().value["sketch"].as_u64().unwrap();
    s.execute("rectangle", &json!({"corner": [-1.0, -300.0], "opposite": [1.0, 300.0]})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("project_edge", &json!({"to": {"body": body.0, "face": wall}, "items": [{"sketch": sk, "region": 0}]})).unwrap();
    sk
}

/// How many edges of the first body run at x = ±1 on the y < 0 side over more than 150 mm of height.
fn side_lines(s: &Session) -> usize {
    let m = &s.doc.bodies[0].mesh;
    m.edges
        .iter()
        .filter(|l| {
            let (lo, hi) = l.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| (lo.min(p[2]), hi.max(p[2])));
            hi - lo > 150.0 && l.iter().all(|p| (p[0].abs() - 1.0).abs() < 1e-3 && p[1] < 0.0)
        })
        .count()
}

#[test]
fn a_sketch_projects_straight_onto_a_revolved_wall() {
    let mut s = session();
    let body = vase(&mut s);
    let v0 = volume(&mut s);
    strip_on_vase(&mut s, body, [0.0, -63.3, 0.0], [0.0, -1.0, 0.0]);
    // The strip, and the rest of the wall (in two pieces where the wall's own seam runs through it).
    let faces = s.kernel.face_count(&s.doc.bodies[0].shape).unwrap();
    assert!(faces == 4 || faces == 5, "{faces}");
    assert!((volume(&mut s) - v0).abs() < 1.0, "the volume stays (1.39e6 mm³, to rounding)");
    // Two lines from rim to rim at x = ±1 on the near side.
    assert_eq!(side_lines(&s), 2);
    // Nothing on the far side between the rims.
    let back = edges_where(&s, 0, |p| p[1] > 0.5 && p[2] > 1.0 && p[2] < 199.0);
    assert!(back.is_empty(), "{back:?}");
    // 2 mm by the meridian's 210.33 mm.
    let strip = curved_faces(&mut s)[0].1;
    assert!((strip - 420.7).abs() < 3.0, "{strip}");
}

#[test]
fn a_strip_across_the_seam_is_still_one_strips_worth() {
    let mut s = session();
    let body = vase(&mut s);
    let v0 = volume(&mut s);
    strip_on_vase(&mut s, body, [70.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    assert!((volume(&mut s) - v0).abs() < 1.0);
    let small: f64 = curved_faces(&mut s).iter().filter(|f| f.1 < 1000.0).map(|f| f.1).sum();
    assert!((small - 420.7).abs() < 3.0, "{small}");
    assert!(edges_where(&s, 0, |p| p[0] < -0.5 && p[2] > 1.0 && p[2] < 199.0).is_empty());
}

#[test]
fn a_line_wider_than_the_body_lands_on_the_near_side_only() {
    let mut s = session();
    let body = vase(&mut s);
    let v0 = volume(&mut s);
    let wall = curved_faces(&mut s)[0].0;
    let sk = s
        .execute("sketch", &json!({"origin": [0.0, -63.3, 0.0], "normal": [0.0, -1.0, 0.0], "x_dir": [1.0, 0.0, 0.0]}))
        .unwrap()
        .value["sketch"]
        .as_u64()
        .unwrap();
    s.execute("rectangle", &json!({"corner": [-100, 90], "opposite": [100, 110]})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("project_edge", &json!({"to": {"body": body.0, "face": wall}, "items": [{"sketch": sk, "region": 0}]})).unwrap();
    assert!((volume(&mut s) - v0).abs() < 1.0);
    assert!(!edges_where(&s, 0, |p| p[1] < 0.5 && (p[2] - 90.0).abs() < 1e-3).is_empty(), "the lower line, near side");
    assert!(edges_where(&s, 0, |p| p[1] > 0.5 && p[2] > 1.0 && p[2] < 199.0).is_empty(), "nothing on the far side");
}

#[test]
fn a_tilted_sketch_projects_along_its_own_normal() {
    let mut s = session();
    let body = vase(&mut s);
    let v0 = volume(&mut s);
    let wall = curved_faces(&mut s)[0].0;
    // 20° up from -Y, 80 mm out from the point (0, 0, 100) on the axis: a 2 mm square about the sketch's origin.
    let (sin, cos) = 20f64.to_radians().sin_cos();
    let sk = s
        .execute("sketch", &json!({"origin": [0.0, -80.0 * cos, 100.0 + 80.0 * sin], "normal": [0.0, -cos, sin], "x_dir": [1.0, 0.0, 0.0]}))
        .unwrap()
        .value["sketch"]
        .as_u64()
        .unwrap();
    s.execute("rectangle", &json!({"corner": [-1, -1], "opposite": [1, 1]})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("project_edge", &json!({"to": {"body": body.0, "face": wall}, "items": [{"sketch": sk, "region": 0}]})).unwrap();
    assert!((volume(&mut s) - v0).abs() < 1.0);
    // The square lands within 1 mm of the line from the sketch's origin along its normal (seen from the side); straight
    // along -Y it would land 10 mm off that line.
    let m = &s.doc.bodies[0].mesh;
    let landed: Vec<[f32; 3]> = m
        .edges
        .iter()
        .filter(|l| l.iter().all(|p| p[0].abs() < 1.001 && p[1] < 0.0 && p[2] > 1.0 && p[2] < 199.0))
        .flatten()
        .copied()
        .collect();
    assert!(landed.len() >= 8, "{}", landed.len());
    for p in landed {
        let off = (p[1] as f64 * sin + (p[2] as f64 - 100.0) * cos).abs();
        assert!(off < 1.01, "{p:?} is {off} mm off the line");
    }
}

#[test]
fn a_ring_on_the_wall_offsets_though_its_middle_is_a_hole() {
    let mut s = session();
    let body = vase(&mut s);
    let wall = curved_faces(&mut s)[0].0;
    let sk = s
        .execute("sketch", &json!({"origin": [0.0, -63.3, 0.0], "normal": [0.0, -1.0, 0.0], "x_dir": [1.0, 0.0, 0.0]}))
        .unwrap()
        .value["sketch"]
        .as_u64()
        .unwrap();
    s.execute("circle", &json!({"center": [0, 100], "radius": 8})).unwrap();
    s.execute("circle", &json!({"center": [0, 100], "radius": 4})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    let v = s.execute("inspect", &json!({"sketch": sk})).unwrap().value;
    let ring = v["sketches"][0]["regions"].as_array().unwrap().iter().find(|r| r["holes"] == 1).unwrap()["region"].as_u64().unwrap();
    s.execute("project_edge", &json!({"to": {"body": body.0, "face": wall}, "items": [{"sketch": sk, "region": ring}]})).unwrap();
    let v0 = volume(&mut s);
    // π(8² − 4²) = 150.8 mm² flat, a little more on the wall.
    let face = curved_faces(&mut s).into_iter().find(|(_, a)| (140.0..170.0).contains(a)).map(|(f, _)| f).unwrap();
    s.execute("offset_face", &json!({"body": body.0, "faces": [face], "distance": 1})).unwrap();
    let grown = volume(&mut s) - v0;
    assert!((135.0..180.0).contains(&grown), "{grown}");
}

#[test]
fn a_sketch_plane_through_the_wall_is_refused() {
    let mut s = session();
    let body = vase(&mut s);
    let wall = curved_faces(&mut s)[0].0;
    let sk = s.execute("sketch", &json!({"plane": "xz"})).unwrap().value["sketch"].as_u64().unwrap();
    s.execute("rectangle", &json!({"corner": [-1, 50], "opposite": [1, 150]})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    let err =
        s.execute("project_edge", &json!({"to": {"body": body.0, "face": wall}, "items": [{"sketch": sk, "region": 0}]})).unwrap_err();
    assert!(err.to_string().contains("move the sketch off the body to project it"), "{err}");
}

#[test]
fn a_flat_face_looking_away_from_the_sketch_still_takes_the_imprint() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 10})).unwrap();
    let body = s.doc.bodies[0].id;
    let faces0 = s.kernel.face_count(&s.doc.bodies[0].shape).unwrap();
    let below = s.execute("offset_plane", &json!({"from": "xy", "distance": -30})).unwrap().value["plane"].as_u64().unwrap();
    let sk = s.execute("sketch", &json!({"construction": below})).unwrap().value["sketch"].as_u64().unwrap();
    s.execute("circle", &json!({"center": [10, 10], "radius": 4})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    let top = top_face(&mut s);
    s.execute("project_edge", &json!({"to": {"body": body.0, "face": top}, "items": [{"sketch": sk, "region": 0}]})).unwrap();
    assert_eq!(s.kernel.face_count(&s.doc.bodies[0].shape).unwrap(), faces0 + 1);
}

/// The area of face `f` of the first body.
fn face_area(s: &mut Session, f: u64) -> f64 {
    let body = s.doc.bodies[0].id;
    s.execute("measure", &json!({"picks": [{"kind": "face", "body": body.0, "face": f}]})).unwrap().value["items"][0]["area_mm2"]
        .as_f64()
        .unwrap()
}

/// The first body's bounds as (min, max).
fn bounds(s: &mut Session) -> ([f64; 3], [f64; 3]) {
    let b = s.execute("inspect", &json!({"faces": false})).unwrap().value["bodies"][0]["bounds"].clone();
    let p = |k: &str| [0, 1, 2].map(|i| b[k][i].as_f64().unwrap());
    (p("min"), p("max"))
}

/// Whether every triangle of face `f` of the first body lies at y > 10.
fn face_is_behind(s: &Session, f: u32) -> bool {
    let m = &s.doc.bodies[0].mesh;
    m.indices
        .as_chunks::<3>()
        .0
        .iter()
        .zip(&m.triangle_faces)
        .filter(|(_, tf)| **tf == f)
        .all(|(t, _)| t.iter().all(|i| m.positions[*i as usize][1] > 10.0))
}

#[test]
fn a_strip_of_a_revolved_wall_offsets_into_a_rib_or_a_groove() {
    let mut s = session();
    let body = vase(&mut s);
    strip_on_vase(&mut s, body, [0.0, -63.3, 0.0], [0.0, -1.0, 0.0]);
    let v0 = volume(&mut s);
    let top = top_face(&mut s);
    let a0 = face_area(&mut s, top);
    let (min0, max0) = bounds(&mut s);
    let strip = curved_faces(&mut s)[0].0;

    s.execute("offset_face", &json!({"body": body.0, "faces": [strip], "distance": 2})).unwrap();
    assert_eq!(s.doc.bodies.len(), 1);
    let grown = volume(&mut s) - v0;
    assert!((780.0..900.0).contains(&grown), "a 2 mm rib on a 420.7 mm² strip: {grown}");
    let (min, max) = bounds(&mut s);
    assert!(min[2] > -1e-5 && max[2] < 200.0 + 1e-5, "flush with the rims: {min:?} {max:?}");
    assert!(min[1] > min0[1] - 2.01 && max[0] < max0[0] + 0.01 && max[1] < max0[1] + 0.01, "{min:?} {max:?}");
    let top = top_face(&mut s);
    let wider = face_area(&mut s, top) - a0;
    assert!((3.5..4.6).contains(&wider), "the rib reaches the top rim, 2 by 2 mm: {wider}");

    s.execute("undo", &json!({})).unwrap();
    let strip = curved_faces(&mut s)[0].0;
    s.execute("offset_face", &json!({"body": body.0, "faces": [strip], "distance": -2})).unwrap();
    let cut = v0 - volume(&mut s);
    assert!((780.0..900.0).contains(&cut), "{cut}");
    assert!(bounds(&mut s).1[2] < 200.0 + 1e-5);
    let top = top_face(&mut s);
    let narrower = a0 - face_area(&mut s, top);
    assert!((3.5..4.6).contains(&narrower), "the groove reaches the top rim: {narrower}");
}

#[test]
fn a_second_rib_goes_on_a_body_that_has_one() {
    let mut s = session();
    let body = vase(&mut s);
    strip_on_vase(&mut s, body, [0.0, -63.3, 0.0], [0.0, -1.0, 0.0]);
    let strip = curved_faces(&mut s)[0].0;
    s.execute("offset_face", &json!({"body": body.0, "faces": [strip], "distance": 2})).unwrap();
    let v1 = volume(&mut s);
    strip_on_vase(&mut s, body, [0.0, 63.3, 0.0], [0.0, 1.0, 0.0]);
    // The new strip: the curved face lying wholly at y > 10 with a strip's area.
    let strip =
        curved_faces(&mut s).into_iter().find(|(f, a)| (*a - 420.7).abs() < 3.0 && face_is_behind(&s, *f as u32)).map(|(f, _)| f).unwrap();
    s.execute("offset_face", &json!({"body": body.0, "faces": [strip], "distance": 2})).unwrap();
    let grown = volume(&mut s) - v1;
    assert!((780.0..900.0).contains(&grown), "{grown}");
}

#[test]
fn a_groove_deeper_than_the_wall_is_refused_and_leaves_the_body() {
    let mut s = session();
    let body = vase(&mut s);
    strip_on_vase(&mut s, body, [0.0, -63.3, 0.0], [0.0, -1.0, 0.0]);
    let v0 = volume(&mut s);
    let strip = curved_faces(&mut s)[0].0;
    assert!(s.execute("offset_face", &json!({"body": body.0, "faces": [strip], "distance": -70})).is_err());
    assert!((volume(&mut s) - v0).abs() < 1e-6);
}

#[test]
fn an_offset_that_runs_away_fails_instead_of_making_a_wrong_solid() {
    // A half disc extruded both ways with a draft: OCCT's offset of its top runs the drafted wall up to the cone's
    // apex. Refused now (a Shapr3D body like that comes in as Shapr3D's solid: n14's Body 04).
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("circle", &json!({"center": [0, 0], "radius": 5})).unwrap();
    s.execute("line", &json!({"a": [0, -6], "b": [0, 6]})).unwrap();
    let sketch = s.active_sketch.unwrap();
    s.execute("select", &json!({"picks": [{"kind": "region", "sketch": sketch.0, "region": 0}]})).unwrap();
    s.execute("extrude", &json!({"distance": 6, "draft": 5, "sides": "symmetric"})).unwrap();
    let v0 = volume(&mut s);
    let top = top_face(&mut s);
    let body = s.doc.bodies[0].id.0;
    if s.execute("offset_face", &json!({"body": body, "faces": [top], "distance": 2})).is_ok() {
        let v = volume(&mut s);
        assert!(v > v0 && v < v0 + 2.0 * 40.0, "{v0} → {v}");
    }
}

#[test]
fn two_distance_chamfer_runs_its_first_distance_along_the_given_face() {
    // The front-top edge of a 10 mm cube, 1 mm along the given face and 3 mm along the other: the bevel's normal.
    let bevel = |on_top: bool| {
        let mut s = session();
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [10, 10]})).unwrap();
        s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 10})).unwrap();
        let body = s.doc.bodies[0].id;
        let faces = s.execute("inspect", &json!({})).unwrap().value["bodies"][0]["faces"].clone();
        let facing = |axis: usize, sign: f64| {
            faces.as_array().unwrap().iter().find(|f| f["normal"][axis].as_f64().is_some_and(|n| n * sign > 0.999)).unwrap()["face"]
                .as_u64()
                .unwrap()
        };
        let face = if on_top { facing(2, 1.0) } else { facing(1, -1.0) };
        let front = edges_where(&s, 0, |p| p[1].abs() < 1e-3 && (p[2] - 10.0).abs() < 1e-3);
        s.execute("chamfer", &json!({"body": body.0, "edges": front, "distance": 1, "distance2": 3, "face": face})).unwrap();
        assert!((volume(&mut s) - 985.0).abs() < 1e-3);
        assert!(s.execute("chamfer", &json!({"body": body.0, "distance": 0.1, "distance2": 0.2, "face": 9999})).is_err());
        let v = s.execute("inspect", &json!({})).unwrap().value;
        v["bodies"][0]["faces"]
            .as_array()
            .unwrap()
            .iter()
            .find_map(|f| f["normal"][1].as_f64().filter(|y| *y < -1e-3 && *y > -0.999))
            .unwrap()
    };
    // 1 along the top and 3 down the front: the bevel mostly faces forward ((0, -3, 1) / √10); the other way, up.
    assert!((bevel(true) + 3.0 / 10f64.sqrt()).abs() < 1e-3);
    assert!((bevel(false) + 1.0 / 10f64.sqrt()).abs() < 1e-3);
}

#[test]
fn a_g2_round_meets_the_faces_where_a_circular_one_would_and_takes_about_as_much() {
    let cube = |s: &mut Session| {
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [10, 10]})).unwrap();
        s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 10})).unwrap();
        edges_where(s, 0, |p| p[1].abs() < 1e-3 && (p[2] - 10.0).abs() < 1e-3)
    };
    let mut s = session();
    let front = cube(&mut s);
    s.execute("fillet", &json!({"body": 2, "edges": front, "radius": 2})).unwrap();
    let g1 = volume(&mut s);
    let mut s = session();
    let front = cube(&mut s);
    s.execute("fillet", &json!({"body": 2, "edges": front, "radius": 2, "continuity": "g2"})).unwrap();
    let g2 = volume(&mut s);
    // A quarter-round of 2 takes (4 - π) × 10 ≈ 8.58; the G2 curve 0.2106 × 4 × 10 ≈ 8.42.
    assert!((g1 - 991.416).abs() < 1e-2 && (g2 - (1000.0 - 8.424)).abs() < 0.05, "g1 {g1} g2 {g2}");
    let bb = s.kernel.bounds(&s.doc.bodies[0].shape).unwrap();
    assert!((bb.max.z - 10.0).abs() < 1e-6 && bb.min.y.abs() < 1e-6, "the faces stay where they were: {bb:?}");
    // Curved edges are refused rather than rounded wrongly.
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("circle", &json!({"center": [0, 0], "radius": 5})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 10})).unwrap();
    assert!(s.execute("fillet", &json!({"body": 2, "radius": 1, "continuity": "g2"})).is_err());
    assert!(s.execute("fillet", &json!({"body": 2, "radius": 1, "continuity": "g3"})).is_err());
}

/// The manual's Fillet card: Size Type Chordal sizes the round by its chord (on a square edge a chord of w is a
/// radius of w/√2), and Setback corners close each corner where three rounds meet with one smooth patch.
#[test]
fn chordal_fillets_and_setback_corners() {
    let cube = |s: &mut crate::Session, side: f64| {
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [side, side]})).unwrap();
        s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": side})).unwrap();
    };
    let mut s = session();
    cube(&mut s, 10.0);
    let top_front = edges_where(&s, 0, |p| p[1].abs() < 1e-3 && (p[2] - 10.0).abs() < 1e-3);
    s.execute("fillet", &json!({"body": 2, "edges": top_front, "radius": 2, "mode": "chordal"})).unwrap();
    let loss = 1000.0 - volume(&mut s);
    // r² (1 − π/4) per unit length, r² = 2.
    assert!((loss - 10.0 * 2.0 * (1.0 - std::f64::consts::FRAC_PI_4)).abs() < 1e-6, "{loss}");

    let mut rolled = session();
    cube(&mut rolled, 10.0);
    rolled.execute("fillet", &json!({"body": 2, "edges": [], "radius": 2})).unwrap();
    let mut s = session();
    cube(&mut s, 10.0);
    s.execute("fillet", &json!({"body": 2, "edges": [], "radius": 2, "corner": "setback"})).unwrap();
    let (v_roll, v_set) = (volume(&mut rolled), volume(&mut s));
    assert!((v_set - v_roll).abs() > 1e-3 && (v_set - v_roll).abs() < 8.0 * 1.5, "a different corner, about as big: {v_roll} {v_set}");
    // (Measured on the display mesh: the kernel's box grows by the patch's tolerance.)
    let (lo, hi) = s.doc.bodies[0].mesh.positions.iter().flatten().fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(*v), h.max(*v)));
    assert!(lo > -2e-3 && hi < 10.002, "nothing bulges out: {lo} {hi}");
    assert_eq!(
        s.doc.bodies[0].mesh.triangle_faces.iter().max(),
        rolled.doc.bodies[0].mesh.triangle_faces.iter().max(),
        "one patch per corner"
    );
    // Where only two rounds meet there is no corner to set back: the same as a rolling ball.
    let mut a = session();
    cube(&mut a, 10.0);
    let top = edges_where(&a, 0, |p| (p[2] - 10.0).abs() < 1e-3);
    a.execute("fillet", &json!({"body": 2, "edges": top.clone(), "radius": 2, "setback": true})).unwrap();
    let mut b = session();
    cube(&mut b, 10.0);
    b.execute("fillet", &json!({"body": 2, "edges": top, "radius": 2})).unwrap();
    assert!((volume(&mut a) - volume(&mut b)).abs() < 1e-6);
    // Too big for the edges, unknown types, mixed with G2: refused.
    let mut s = session();
    cube(&mut s, 10.0);
    assert!(s.execute("fillet", &json!({"body": 2, "edges": [], "radius": 4.5, "corner": "setback"})).is_err());
    assert!(s.execute("fillet", &json!({"body": 2, "edges": [], "radius": 1, "corner": "cliff"})).is_err());
    assert!(s.execute("fillet", &json!({"body": 2, "edges": [], "radius": 1, "mode": "sideways"})).is_err());
    assert!(s.execute("fillet", &json!({"body": 2, "edges": [], "radius": 1, "mode": "chordal", "continuity": "g2"})).is_err());
    assert!(s.execute("fillet", &json!({"body": 2, "edges": [], "radius": -1, "mode": "chordal"})).is_err());
}

/// The Fillet card's Curvature (the manual's profile slider and Magnitude): -1 is a flat bevel between where the round
/// meets the faces, 1 leaves the corner sharp, and in between the profile bulges more (positive) or less.
#[test]
fn fillet_curvature_runs_from_a_bevel_to_a_sharp_corner() {
    let loss = |curvature: f64, continuity: &str| {
        let mut s = session();
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [10, 10]})).unwrap();
        s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 10})).unwrap();
        let front = edges_where(&s, 0, |p| p[1].abs() < 1e-3 && (p[2] - 10.0).abs() < 1e-3);
        s.execute("fillet", &json!({"body": 2, "edges": front, "radius": 2, "curvature": curvature, "continuity": continuity})).unwrap();
        1000.0 - volume(&mut s)
    };
    // A bevel of 2 × 2 along 10: 20. Sharp: nothing. The round's own 8.58 sits between the halves.
    assert!((loss(-1.0, "g1") - 20.0).abs() < 1e-3);
    assert!(loss(1.0, "g1").abs() < 1e-6);
    let (flatter, sharper) = (loss(-0.5, "g1"), loss(0.5, "g1"));
    assert!(flatter > 8.6 && flatter < 20.0 && sharper > 0.0 && sharper < 8.5, "{flatter} {sharper}");
    let g2 = loss(0.5, "g2");
    assert!(g2 > 0.0 && g2 < 8.4, "{g2}");
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [10, 10]})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 10})).unwrap();
    for bad in [json!(1.5), json!(-2), json!("x")] {
        assert!(s.execute("fillet", &json!({"body": 2, "radius": 1, "curvature": bad})).is_err());
    }
    assert!(s.execute("fillet", &json!({"body": 2, "radius": 1, "curvature": 0.3, "mode": "chordal"})).is_err());
}

/// A chordal fillet where the faces' angle changes along the edge (a twisted loft's top edge): the radius follows
/// the angle, so the chord stays the same; one averaged radius would make the chord drift.
#[test]
fn a_chordal_fillet_keeps_its_chord_where_the_angle_changes() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("polygon", &json!({"center": [0, 0], "radius": 10, "sides": 4, "angle": 45})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    s.execute("sketch", &json!({"origin": [0, 0, 10], "normal": [0, 0, 1]})).unwrap();
    s.execute("polygon", &json!({"center": [0, 0], "radius": 10, "sides": 4, "angle": 75})).unwrap();
    s.execute("exit_sketching", &json!({})).unwrap();
    let sketches: Vec<u64> = s.doc.sketches.iter().map(|k| k.id.0).collect();
    s.execute("loft", &json!({"profiles": [{"sketch": sketches[0], "region": 0}, {"sketch": sketches[1], "region": 0}], "ruled": true}))
        .unwrap();
    let body = s.doc.bodies[0].id.0;
    let top = edges_where(&s, 0, |p| (p[2] - 10.0).abs() < 1e-3);
    assert!(!top.is_empty());
    let before = volume(&mut s);
    s.execute("fillet", &json!({"body": body, "edges": [top[0]], "radius": 1, "mode": "chordal"})).unwrap();
    let after = volume(&mut s);
    assert!(after < before && before - after < 10.0, "{before} {after}");
}

/// A 20 mm block with a blind round pocket (r 4, 10 deep) from the top, centred.
fn pocketed_block(s: &mut Session) -> shapecraft_doc::ItemId {
    pocketed(s, 20.0)
}

/// The same block `long` mm long, the pocket in the middle of its top.
fn pocketed(s: &mut Session, long: f64) -> shapecraft_doc::ItemId {
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [long, 20]})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 20})).unwrap();
    let body = s.doc.bodies[0].id;
    let top = top_face(s);
    s.execute("sketch", &json!({"body": body.0, "face": top})).unwrap();
    s.execute("circle", &json!({"center": [0, 0], "radius": 4})).unwrap();
    let sk = s.active_sketch.unwrap();
    let inner = s.doc.sketch(sk).unwrap().regions().iter().find(|r| r.area < 60.0).map(|r| r.index).unwrap();
    s.execute("extrude", &json!({"sketch": sk.0, "region": inner, "distance": -10})).unwrap();
    assert_eq!(s.doc.bodies.len(), 1);
    body
}

/// Faces of the first body: (index, planar centre z or None, normal z).
fn faces_of(s: &mut Session) -> Vec<(u64, Option<f64>, f64)> {
    let v = s.execute("inspect", &json!({})).unwrap().value;
    v["bodies"][0]["faces"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| (f["face"].as_u64().unwrap(), f["center"][2].as_f64(), f["normal"][2].as_f64().unwrap_or(0.0)))
        .collect()
}

#[test]
fn moving_faces_raises_a_pocket_floor_and_slides_a_whole_pocket() {
    let mut s = session();
    let body = pocketed_block(&mut s);
    let full = 8000.0;
    let pocket = std::f64::consts::PI * 16.0 * 10.0;
    assert!((volume(&mut s) - (full - pocket)).abs() < 1.0);
    // The floor (flat, facing up, 10 mm down) slid up along its normal: an offset, the pocket gets shallower.
    let floor = faces_of(&mut s).into_iter().find(|f| f.1.is_some_and(|z| (z - 10.0).abs() < 1e-3) && f.2 > 0.999).unwrap().0;
    s.execute("move_faces", &json!({"body": body.0, "faces": [floor], "by": [0, 0, 4]})).unwrap();
    assert!((volume(&mut s) - (full - pocket * 0.6)).abs() < 1.0, "floor raised 4 mm: {}", volume(&mut s));
    // The wall and floor together slid sideways: the same pocket somewhere else, the volume unchanged.
    let faces: Vec<u64> =
        faces_of(&mut s).into_iter().filter(|f| f.1.is_none() || f.1.is_some_and(|z| (z - 14.0).abs() < 1e-3)).map(|f| f.0).collect();
    assert_eq!(faces.len(), 2, "pocket wall + floor");
    let before = volume(&mut s);
    let c0 = s.kernel.mass_props(&s.doc.bodies[0].shape).unwrap().centroid;
    s.execute("move_faces", &json!({"body": body.0, "faces": faces, "by": [3, 0, 0]})).unwrap();
    assert!((volume(&mut s) - before).abs() < 1.0);
    let bb = s.kernel.bounds(&s.doc.bodies[0].shape).unwrap();
    assert!((bb.max.x - 20.0).abs() < 1e-6 && bb.min.x.abs() < 1e-6, "the block itself stays put");
    let c1 = s.kernel.mass_props(&s.doc.bodies[0].shape).unwrap().centroid;
    assert!(c1.x < c0.x - 0.01, "the pocket went +x, so the material's centre went -x");
    assert!(s.execute("move_faces", &json!({"body": body.0, "faces": [99], "by": [1, 0, 0]})).is_err());
    assert!(s.execute("move_faces", &json!({"body": body.0, "faces": [0], "by": [f64::NAN, 0, 0]})).is_err());
}

/// A panel from a STEP file whose corners are rounded to a thousandth, as many programs write them: its walls don't quite
/// meet, so a longer panel lands a hair off at the far end, which was taken for a broken body (#162). Every face moves
/// both ways, and the walls stay whole (no seam where the new part starts).
#[test]
fn faces_of_an_imported_panel_with_rounded_corners_move() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/tests/files/rounded_panel.step");
    let mut s = session();
    s.execute("import_file", &json!({"path": file})).unwrap();
    let body = s.doc.bodies[0].id;
    let before = volume(&mut s);
    for (face, by) in [(0, 100.0), (0, -50.0), (1, 100.0), (1, -50.0), (2, 10.0), (3, -30.0), (4, 10.0), (5, -3.0)] {
        s.execute("offset_face", &json!({"body": body.0, "faces": [face], "distance": by})).unwrap_or_else(|e| panic!("{face} {by}: {e}"));
        let now = volume(&mut s);
        assert!((now > before) == (by > 0.0), "{face} {by}: {before} to {now}");
        assert_eq!(faces_of(&mut s).len(), 6, "{face} {by}");
        s.execute("undo", &json!({})).unwrap();
    }
}

/// Copied faces stay where they are and a second set is made in the same body: a pocket's wall and floor make a
/// second pocket, a through hole's wall alone a second hole, slid or turned (#161).
#[test]
fn copied_faces_make_a_second_hole() {
    let mut s = session();
    let body = pocketed(&mut s, 40.0);
    let pocket = std::f64::consts::PI * 16.0 * 10.0;
    let hole: Vec<u64> = faces_of(&mut s)
        .into_iter()
        .filter(|f| f.1.is_none() || f.1.is_some_and(|z| (z - 10.0).abs() < 1e-3) && f.2 > 0.999)
        .map(|f| f.0)
        .collect();
    assert_eq!(hole.len(), 2, "pocket wall + floor");
    let wall = faces_of(&mut s).into_iter().find(|f| f.1.is_none()).unwrap().0;
    let (before, faces) = (volume(&mut s), faces_of(&mut s).len());
    // A pocket's wall without its floor can't be copied: an error, and the body stays as it was.
    let e = s.execute("move_faces", &json!({"body": body.0, "faces": [wall], "by": [9, 0, 0], "copy": true}));
    assert!(e.is_err() && (volume(&mut s) - before).abs() < 1e-6, "{e:?}");
    s.execute("move_faces", &json!({"body": body.0, "faces": hole, "by": [12, 0, 0], "copy": true})).unwrap();
    assert_eq!(s.doc.bodies.len(), 1);
    assert_eq!(faces_of(&mut s).len(), faces + 2, "a wall and a floor more");
    assert!((volume(&mut s) - (before - pocket)).abs() < 1.0, "a second pocket is cut: {}", volume(&mut s));
    assert_eq!(s.selection.len(), 2, "the copy is what stays picked");
}

#[test]
fn a_through_holes_wall_is_copied_and_turned() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [-20, -20], "opposite": [20, 20]})).unwrap();
    s.execute("circle", &json!({"center": [12, 0], "radius": 3})).unwrap();
    let sk = s.active_sketch.unwrap();
    let plate = s.doc.sketch(sk).unwrap().regions().iter().find(|r| r.area > 100.0).map(|r| r.index).unwrap();
    s.execute("extrude", &json!({"sketch": sk.0, "region": plate, "distance": 5})).unwrap();
    let body = s.doc.bodies[0].id;
    let hole = std::f64::consts::PI * 9.0 * 5.0;
    let one = volume(&mut s);
    assert!((one - (8000.0 - hole)).abs() < 1.0, "{one}");
    let wall = faces_of(&mut s).into_iter().find(|f| f.1.is_none()).unwrap().0;
    s.execute("move_faces", &json!({"body": body.0, "faces": [wall], "by": [-8, 0, 0], "copy": true})).unwrap();
    assert!((volume(&mut s) - (one - hole)).abs() < 1.0, "a second hole 8 mm along: {}", volume(&mut s));
    let picked: Vec<u64> =
        s.selection.iter().filter_map(|p| if let Pick::Face { face, .. } = p { Some(*face as u64) } else { None }).collect();
    assert_eq!(picked.len(), 1);
    // The copy, picked now, is copied on a quarter turn about the plate's middle.
    let turn = json!({"body": body.0, "faces": picked, "origin": [0, 0, 0], "axis": [0, 0, 1], "angle": 180, "copy": true});
    s.execute("move_faces", &turn).unwrap();
    let left = volume(&mut s);
    assert!(left < one - hole - 1.0 && left > one - 2.0 * hole - 1.0, "a third hole: {left}");
    assert_eq!(s.doc.bodies.len(), 1);
}

#[test]
fn a_face_turned_about_its_own_edge_tilts() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 20})).unwrap();
    let body = s.doc.bodies[0].id;
    let n = s.kernel.face_count(&s.doc.bodies[0].shape).unwrap();
    // The +x side face, turned 10° outward about its top edge (x = 20, z = 20, along y): the bottom swings out.
    let side = (0..n).find(|f| s.kernel.face_plane(&s.doc.bodies[0].shape, *f).unwrap().is_some_and(|p| p.normal.x > 0.999)).unwrap();
    s.execute("move_faces", &json!({"body": body.0, "faces": [side], "origin": [20, 0, 20], "axis": [0, -1, 0], "angle": 10})).unwrap();
    let grown = 0.5 * 20.0 * (20.0 * 10f64.to_radians().tan()) * 20.0;
    assert!((volume(&mut s) - (8000.0 + grown)).abs() < 1.0, "a wedge added under the turned face: {}", volume(&mut s));
    assert_eq!(s.kernel.face_count(&s.doc.bodies[0].shape).unwrap(), n, "still six faces");
}

/// The gizmo's origin comes from the display mesh, a hair off the face: the face tilts all the same, and then the one
/// across from it does too (#257).
#[test]
fn faces_turned_about_an_origin_a_hair_off_them_tilt_one_after_the_other() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [200, 120]})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 60})).unwrap();
    let body = s.doc.bodies[0].id;
    for (up, z) in [(-1.0, 3e-5), (1.0, 60.0 - 2e-5)] {
        let shape = s.doc.bodies[0].shape.clone();
        let face = (0..6).find(|f| s.kernel.face_plane(&shape, *f).unwrap().is_some_and(|p| p.normal.z * up > 0.9)).unwrap();
        let turn = json!({"body": body.0, "faces": [face], "origin": [100.00001, 60, z], "axis": [0, 1, 0], "angle": 8});
        s.execute("move_faces", &turn).unwrap();
        assert_eq!(s.kernel.face_count(&s.doc.bodies[0].shape).unwrap(), 6, "still six faces");
        // Turned about its middle, a face adds as much on one side as it takes on the other.
        assert!((volume(&mut s) - 200.0 * 120.0 * 60.0).abs() < 2.0, "{}", volume(&mut s));
        let shape = &s.doc.bodies[0].shape;
        let turned = (0..6).filter_map(|f| s.kernel.face_plane(shape, f).unwrap()).find(|p| p.normal.z * up > 0.9).unwrap();
        assert!((turned.normal.z.abs() - 8f64.to_radians().cos()).abs() < 1e-9, "turned by 8°: {}", turned.normal);
    }
}

#[test]
fn moving_an_edge_tilts_the_faces_beside_it() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 20})).unwrap();
    let body = s.doc.bodies[0].id;
    // The top edge along y at x = 20, z = 20, lifted 5 mm: the +x side stretches, the top tilts about x = 0.
    let m = s.doc.bodies[0].mesh.clone();
    let k = m.edges.iter().position(|l| l.iter().all(|q| (q[0] - 20.0).abs() < 1e-4 && (q[2] - 20.0).abs() < 1e-4)).unwrap();
    let edge = m.edge_ids[k];
    s.execute("move_edge", &json!({"body": body.0, "edge": edge, "by": [0, 0, 5]})).unwrap();
    let wedge = 0.5 * 20.0 * 5.0 * 20.0;
    assert!((volume(&mut s) - (8000.0 + wedge)).abs() < 1.0, "a wedge on top: {}", volume(&mut s));
    let bb = s.kernel.bounds(&s.doc.bodies[0].shape).unwrap();
    assert!((bb.max.z - 25.0).abs() < 1e-6 && (bb.max.x - 20.0).abs() < 1e-6);
    // The moved edge stays picked, wherever its id went.
    let Some(shapecraft_doc::Pick::Edge { edge: picked, .. }) = s.selection.first().copied() else { panic!("an edge stays picked") };
    let m = s.doc.bodies[0].mesh.clone();
    let k = m.edge_ids.iter().position(|e| *e == picked).unwrap();
    assert!(m.edges[k].iter().all(|q| (q[0] - 20.0).abs() < 1e-4 && (q[2] - 25.0).abs() < 1e-4), "the lifted edge");
}

#[test]
fn a_straight_edge_scales_and_turns_on_its_own() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [-20, -15], "opposite": [20, 15]})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 12})).unwrap();
    let body = s.doc.bodies[0].id;
    let top_edge = |s: &Session| {
        let m = &s.doc.bodies[0].mesh;
        let k = m.edges.iter().position(|l| l.iter().all(|q| (q[0] - 20.0).abs() < 1e-4 && (q[2] - 12.0).abs() < 1e-4)).unwrap();
        m.edge_ids[k]
    };
    // Scale with the edge picked (y ×1.7951 about its middle): its ends go to y ±26.93, the rest stays.
    s.selection = vec![shapecraft_doc::Pick::Edge { body, edge: top_edge(&s) }];
    s.execute("scale", &json!({"factors": [1.0, 1.7951, 1.0], "center": [20, 0, 12]})).unwrap();
    let bb = s.kernel.bounds(&s.doc.bodies[0].shape).unwrap();
    assert!((bb.max.y - 26.9265).abs() < 1e-2 && (bb.min.x + 20.0).abs() < 1e-6, "{bb:?}");
    assert_eq!(s.doc.bodies.len(), 1);
    s.execute("undo", &json!({})).unwrap();
    // A turn about z through its middle.
    let edge = top_edge(&s);
    s.execute("move_edge", &json!({"body": body.0, "edge": edge, "origin": [20, 0, 12], "axis": [0, 0, 1], "angle": 45})).unwrap();
    let bb = s.kernel.bounds(&s.doc.bodies[0].shape).unwrap();
    assert!((bb.max.x - (20.0 + 15.0 * std::f64::consts::FRAC_1_SQRT_2)).abs() < 1e-2, "{bb:?}");
    assert!((volume(&mut s) - 14400.0).abs() > 1.0);
}

#[test]
fn a_pushed_or_moved_face_stays_picked_where_it_went() {
    let mut s = session();
    let body = pocketed_block(&mut s);
    let picked_z = |s: &mut Session| -> Vec<f64> {
        let faces = faces_of(s);
        s.selection
            .iter()
            .filter_map(|p| match *p {
                shapecraft_doc::Pick::Face { face, .. } => faces.iter().find(|f| f.0 == u64::from(face)).and_then(|f| f.1),
                _ => None,
            })
            .collect()
    };
    let floor =
        |s: &mut Session, z: f64| faces_of(s).into_iter().find(|f| f.1.is_some_and(|c| (c - z).abs() < 1e-3) && f.2 > 0.999).unwrap().0;
    // Offset Face on the pocket floor (z 10) up 2 mm: the floor, now at z 12, is what's picked, not the body.
    let f = floor(&mut s, 10.0);
    s.selection = vec![shapecraft_doc::Pick::Face { body, face: f as u32 }];
    s.execute("offset_face", &json!({"distance": 2})).unwrap();
    assert_eq!(picked_z(&mut s), vec![12.0], "{:?}", s.selection);
    // Move on that face, up 3 more: still the floor, at z 15.
    s.execute("move_faces", &json!({"by": [0, 0, 3]})).unwrap();
    assert_eq!(picked_z(&mut s), vec![15.0], "{:?}", s.selection);
    // Pushed down again by a typed amount through the body's own id: z 13.
    let f = floor(&mut s, 15.0);
    s.execute("offset_face", &json!({"body": body.0, "faces": [f], "distance": -2})).unwrap();
    assert_eq!(picked_z(&mut s), vec![13.0], "{:?}", s.selection);
    // Edge features leave nothing picked (the edges are gone), never the whole body.
    s.execute("fillet", &json!({"body": body.0, "edges": [0], "radius": 1})).unwrap();
    assert!(s.selection.is_empty(), "{:?}", s.selection);
}

#[test]
fn revolve_with_a_height_makes_a_coil() {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xz"})).unwrap();
    s.execute("circle", &json!({"center": [5, 0], "radius": 1})).unwrap();
    // Three turns rising 12 mm: a spring of wire 2 mm thick, 4 mm between turns.
    s.execute("revolve", &json!({"sketch": 1, "region": 0, "axis": "v", "angle": 1080, "height": 12})).unwrap();
    let v = volume(&mut s);
    let want = std::f64::consts::PI * std::f64::consts::TAU * 5.0 * 3.0;
    assert!((v - want).abs() < want * 2e-3, "{v} vs {want}");
    let body = s.doc.bodies.last().unwrap();
    let bb = s.kernel.bounds(&body.shape).unwrap();
    assert!((bb.max.z - bb.min.z - 14.0).abs() < 0.05, "{bb:?}");
    // Turns closer than the profile is tall run into each other: refused.
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xz"})).unwrap();
    s.execute("circle", &json!({"center": [5, 0], "radius": 1})).unwrap();
    assert!(s.execute("revolve", &json!({"sketch": 1, "region": 0, "axis": "v", "angle": 1080, "height": 3})).is_err());
    // Without a height, past one turn is still refused.
    assert!(s.execute("revolve", &json!({"sketch": 1, "region": 0, "axis": "v", "angle": 720})).is_err());
}

/// A variable fillet eases from `radius` at the edge's start to `radius2` at its end (level at both ends, as Open
/// CASCADE's does): rounding a cube's edge from 1 to 3 takes ≈ 9.48 (a rolling ball's envelope; circular sections
/// square to the edge with a straight change would take 9.30), more of it toward the end. Two edges apart take twice.
#[test]
fn variable_fillet_eases_from_one_radius_to_the_other() {
    let cube = || {
        let mut s = session();
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [10, 10]})).unwrap();
        s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 10})).unwrap();
        s
    };
    let mut s = cube();
    let front = edges_where(&s, 0, |p| p[1].abs() < 1e-3 && (p[2] - 10.0).abs() < 1e-3);
    s.execute("fillet", &json!({"body": 2, "edges": front, "radius": 1, "radius2": 3})).unwrap();
    let loss = 1000.0 - volume(&mut s);
    assert!((loss - 9.48).abs() < 0.01, "{loss}");
    let shape = s.doc.bodies[0].shape.clone();
    let halves = s.kernel.split_by_plane(&shape, shapecraft_kernel::DVec3::new(5.0, 0.0, 0.0), shapecraft_kernel::DVec3::X).unwrap();
    let mut by_x: Vec<(f64, f64)> =
        halves.iter().map(|h| (s.kernel.bounds(h).unwrap().min.x, s.kernel.mass_props(h).unwrap().volume)).collect();
    by_x.sort_by(|a, b| a.0.total_cmp(&b.0));
    assert!(by_x.len() == 2 && by_x[0].1 - by_x[1].1 > 4.0, "the start keeps more: {by_x:?}");

    let mut s = cube();
    let apart =
        edges_where(&s, 0, |p| (p[1].abs() < 1e-3 && (p[2] - 10.0).abs() < 1e-3) || ((p[1] - 10.0).abs() < 1e-3 && p[2].abs() < 1e-3));
    assert_eq!(apart.len(), 2);
    s.execute("fillet", &json!({"body": 2, "edges": apart, "radius": 1, "radius2": 3})).unwrap();
    assert!((1000.0 - volume(&mut s) - 2.0 * loss).abs() < 1e-3, "{}", 1000.0 - volume(&mut s));
}

/// Shell's Corner Type: walls meet sharp at an inside corner by default (the wall is thicker across that corner); Round
/// keeps the wall 2 mm there too, so the cavity's corner is a quarter circle around the L's inside corner.
/// An L-shaped block, 10 tall, top open, 2 mm walls: the cavity is the L moved in by 2 and 8 deep.
#[test]
fn shell_corner_type_sharp_or_round() {
    let l_block = || {
        let mut s = session();
        s.execute("sketch", &json!({"plane": "xy"})).unwrap();
        let pts = [[0, 0], [20, 0], [20, 10], [10, 10], [10, 20], [0, 20]];
        for i in 0..pts.len() {
            s.execute("line", &json!({"a": pts[i], "b": pts[(i + 1) % pts.len()]})).unwrap();
        }
        s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 10})).unwrap();
        s
    };
    let mut s = l_block();
    s.execute("shell", &json!({"thickness": 2})).unwrap();
    let sharp = volume(&mut s);
    assert!((sharp - (3000.0 - 156.0 * 8.0)).abs() < 1e-3, "{sharp}");
    let mut s = l_block();
    s.execute("shell", &json!({"thickness": 2, "corners": "round"})).unwrap();
    let round = volume(&mut s);
    let want = 3000.0 - (156.0 + (4.0 - std::f64::consts::PI)) * 8.0;
    assert!((round - want).abs() < 1e-2, "{round} vs {want}");
    let mut s = l_block();
    assert!(s.execute("shell", &json!({"thickness": 2, "corners": "bevel"})).is_err());
}

/// A 10 mm block, its front-right upright edge rounded (3 mm) and a bar joined flush along its top and back
/// (10 → 19.2 by 3 → 10, 7.5 → 10 high): the bar's end face moved down 0.7 mm. As observed, the end goes down as it
/// is, the bar's underside tilts (hinged where it meets the block), the one top face bends into a smooth patch
/// (still 10 high along the block's far edge and its rounding, 9.3 at the end) and nothing else moves.
#[test]
fn an_end_face_moved_across_itself_bends_the_faces_around_it() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [5, 5, 0], "length": 10, "width": 10, "height": 10})).unwrap();
    let body = s.doc.bodies[0].id;
    let edge = edges_where(&s, 0, |p| (p[0] - 10.0).abs() < 1e-4 && p[1].abs() < 1e-4);
    assert_eq!(edge.len(), 1);
    s.execute("fillet", &json!({"body": body.0, "edges": edge, "radius": 3})).unwrap();
    s.execute(
        "primitive",
        &json!({"kind": "box", "at": [14.6, 6.5, 7.5], "length": 9.2, "width": 7, "height": 2.5, "result": "union", "from": [body.0]}),
    )
    .unwrap();
    assert_eq!(s.doc.bodies.len(), 1);
    let faces = s.execute("inspect", &json!({})).unwrap().value["bodies"][0]["faces"].clone();
    let at = |f: &serde_json::Value, k: usize| f["center"][k].as_f64().unwrap_or(f64::NAN);
    let tops = faces.as_array().unwrap().iter().filter(|f| (at(f, 2) - 10.0).abs() < 1e-6).count();
    assert_eq!(tops, 1, "one top face, no seam where the bar joins");
    let end = faces.as_array().unwrap().iter().find(|f| (at(f, 0) - 19.2).abs() < 1e-6).unwrap()["face"].as_u64().unwrap();
    let before = volume(&mut s);
    s.execute("move_faces", &json!({"body": body.0, "faces": [end], "by": [0, 0, -0.7]})).unwrap();
    let b = &s.doc.bodies[0];
    let bb = s.kernel.bounds(&b.shape).unwrap();
    // The smooth top rises a hair over 10 near the rounding, as observed.
    assert!(bb.max.z > 9.99 && bb.max.z < 10.2 && bb.min.z.abs() < 1e-6 && (bb.max.x - 19.2).abs() < 1e-6, "{bb:?}");
    // As observed: 1135.82 mm³ afterwards (from 1141.69).
    let after = volume(&mut s);
    assert!(before > after && (after - 1135.82).abs() < 1.0, "{before} → {after}");
}

/// #116: Include Tangent Edges off rounds (or bevels) the picked edge only: on a slot's top, one straight edge, not the
/// arcs and the other side it runs into smoothly.
#[test]
fn include_tangent_edges_off_rounds_only_the_picked_edge() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return;
    }
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("slot", &json!({"a": [0, 0], "b": [20, 0], "radius": 5})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 10})).unwrap();
    let body = s.doc.bodies[0].id.0;
    let v0 = volume(&mut s);
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    let edge = edges_where(&s, 0, |p| near(p[2], 10.0) && near(p[1], 5.0))[0];
    let corner = 1.0 - std::f64::consts::FRAC_PI_4;
    // On (the default): the whole top outline, both sides and both ends.
    s.execute("fillet", &json!({"body": body, "edges": [edge], "radius": 1})).unwrap();
    // (Both 20 mm sides and the arcs, whose share is less than their length says: the cut sits inside them.)
    assert!(v0 - volume(&mut s) > corner * 40.0 + 1.0, "{}", v0 - volume(&mut s));
    s.execute("undo", &json!({})).unwrap();
    // Off: the 20 mm edge alone.
    s.execute("fillet", &json!({"body": body, "edges": [edge], "radius": 1, "tangent_edges": false})).unwrap();
    assert!((v0 - volume(&mut s) - corner * 20.0).abs() < 0.01, "{}", v0 - volume(&mut s));
    s.execute("undo", &json!({})).unwrap();
    // A chamfer the same: half of 1 × 1 along 20 mm.
    s.execute("chamfer", &json!({"body": body, "edges": [edge], "distance": 1, "tangent_edges": false})).unwrap();
    assert!((v0 - volume(&mut s) - 0.5 * 20.0).abs() < 0.01, "{}", v0 - volume(&mut s));
}

/// A 5 mm plate with a slot 4 mm high on it, as one body; its id, and the slot's straight bottom edge at y = 5.
fn slot_on_a_plate(s: &mut Session) -> (u64, u32) {
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [-20, -20], "opposite": [40, 20]})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": -5})).unwrap();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("slot", &json!({"a": [0, 0], "b": [20, 0], "radius": 5})).unwrap();
    let sketch = s.doc.sketches.last().unwrap().id.0;
    s.execute("extrude", &json!({"sketch": sketch, "region": 0, "distance": 4, "operation": "union"})).unwrap();
    assert_eq!(s.doc.bodies.len(), 1);
    let near = |a: f32, b: f32| (a - b).abs() < 1e-3;
    let edges = edges_where(s, 0, |p| near(p[2], 0.0) && near(p[1], 5.0));
    assert_eq!(edges.len(), 1);
    (s.doc.bodies[0].id.0, edges[0])
}

#[test]
fn a_fillet_step_goes_past_its_walls_height_and_back() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return;
    }
    let mut s = session();
    let (body, edge) = slot_on_a_plate(&mut s);
    s.execute("fillet", &json!({"body": body, "edges": [edge], "radius": 2})).unwrap();
    let small = volume(&mut s);
    let step = s.doc.history.iter().position(|h| h.kind == "fillet").unwrap();
    s.execute("edit_step", &json!({"step": step, "params": {"radius": 6}})).unwrap();
    assert!(s.doc.history.iter().all(|h| h.error.is_none()));
    let large = volume(&mut s);
    assert!(large > small + 1.0, "{small} {large}");
    s.execute("edit_step", &json!({"step": step, "params": {"radius": 2}})).unwrap();
    assert!((volume(&mut s) - small).abs() < 1e-6);
    for (command, want) in [("undo", large), ("undo", small), ("redo", large), ("redo", small)] {
        s.execute(command, &json!({})).unwrap();
        assert!((volume(&mut s) - want).abs() < 1e-6, "{command}");
    }
}

#[test]
fn include_tangent_edges_off_refuses_a_fillet_larger_than_its_wall() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return;
    }
    let mut s = session();
    let (body, edge) = slot_on_a_plate(&mut s);
    let before = volume(&mut s);
    let error = s.execute("fillet", &json!({"body": body, "edges": [edge], "radius": 6, "tangent_edges": false})).unwrap_err();
    assert_eq!(error.to_string(), "This radius doesn't fit on those edges.");
    assert_eq!(volume(&mut s), before);
}

/// What one vertical corner of the 20 mm box loses to a round of `r`.
fn cut(r: f64) -> f64 {
    (1.0 - std::f64::consts::PI / 4.0) * r * r * 20.0
}

/// A 20 mm box with the vertical edge at each `(x, y)` corner rounded at 0.9 mm.
fn rounded_box(s: &mut Session, corners: &[(f32, f32)]) -> u64 {
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": 20})).unwrap();
    let body = s.doc.bodies[0].id.0;
    for &(x, y) in corners {
        let edge = vertical_at(s, x, y);
        s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": [edge], "radius": 0.9})).unwrap();
    }
    body
}

/// The one vertical edge at `(x, y)` on the first body.
fn vertical_at(s: &Session, x: f32, y: f32) -> u32 {
    let e = edges_where(s, 0, |p| (p[0] - x).abs() < 1e-3 && (p[1] - y).abs() < 1e-3);
    assert_eq!(e.len(), 1, "one vertical edge at ({x}, {y})");
    e[0]
}

#[test]
fn a_rounded_corner_takes_a_bigger_fillet() {
    let mut s = session();
    let body = rounded_box(&mut s, &[(0.0, 0.0)]);
    let side = vertical_at(&s, 0.9, 0.0);
    s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": [side], "radius": 3})).unwrap();
    let v = volume(&mut s);
    assert!((v - (8000.0 - cut(3.0))).abs() < 1e-3, "{v}");
}

#[test]
fn rounded_and_sharp_edges_fillet_together() {
    let mut s = session();
    let body = rounded_box(&mut s, &[(0.0, 0.0), (20.0, 0.0)]);
    let edges = [vertical_at(&s, 0.9, 0.0), vertical_at(&s, 20.0, 0.9), vertical_at(&s, 20.0, 20.0)];
    s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": edges, "radius": 3})).unwrap();
    let v = volume(&mut s);
    assert!((v - (8000.0 - 3.0 * cut(3.0))).abs() < 1e-3, "{v}");
}

#[test]
fn both_side_edges_of_one_round_refillet_once() {
    let mut s = session();
    let body = rounded_box(&mut s, &[(0.0, 0.0)]);
    let edges = [vertical_at(&s, 0.9, 0.0), vertical_at(&s, 0.0, 0.9)];
    s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": edges, "radius": 3})).unwrap();
    let v = volume(&mut s);
    assert!((v - (8000.0 - cut(3.0))).abs() < 1e-3, "{v}");
}

#[test]
fn a_rounded_corner_refillets_with_tangent_edges_off() {
    let mut s = session();
    let body = rounded_box(&mut s, &[(0.0, 0.0)]);
    let side = vertical_at(&s, 0.9, 0.0);
    s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": [side], "radius": 3, "tangent_edges": false})).unwrap();
    let v = volume(&mut s);
    assert!((v - (8000.0 - cut(3.0))).abs() < 1e-3, "{v}");
}

#[test]
fn a_rounded_corner_takes_a_variable_fillet() {
    let mut s = session();
    let body = rounded_box(&mut s, &[(0.0, 0.0)]);
    let side = vertical_at(&s, 0.9, 0.0);
    s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": [side], "radius": 2, "radius2": 3})).unwrap();
    let v = volume(&mut s);
    assert!(v < 8000.0 - cut(0.9) - 1.0, "{v}");
}

/// What one vertical corner of the 20 mm box loses to a chamfer of `d`.
fn chop(d: f64) -> f64 {
    0.5 * d * d * 20.0
}

#[test]
fn a_rounded_corner_takes_a_chamfer() {
    let mut s = session();
    let body = rounded_box(&mut s, &[(0.0, 0.0)]);
    let side = vertical_at(&s, 0.9, 0.0);
    s.execute("chamfer", &json!({"replace_rounds": true, "body": body, "edges": [side], "distance": 3})).unwrap();
    let v = volume(&mut s);
    assert!((v - (8000.0 - chop(3.0))).abs() < 1e-3, "{v}");
}

#[test]
fn rounded_and_sharp_edges_chamfer_together() {
    let mut s = session();
    let body = rounded_box(&mut s, &[(0.0, 0.0), (20.0, 0.0)]);
    let edges = [vertical_at(&s, 0.9, 0.0), vertical_at(&s, 20.0, 0.9), vertical_at(&s, 20.0, 20.0)];
    s.execute("chamfer", &json!({"replace_rounds": true, "body": body, "edges": edges, "distance": 3})).unwrap();
    let v = volume(&mut s);
    assert!((v - (8000.0 - 3.0 * chop(3.0))).abs() < 1e-3, "{v}");
}

#[test]
fn both_side_edges_of_one_round_chamfer_once() {
    let mut s = session();
    let body = rounded_box(&mut s, &[(0.0, 0.0)]);
    let edges = [vertical_at(&s, 0.9, 0.0), vertical_at(&s, 0.0, 0.9)];
    s.execute("chamfer", &json!({"replace_rounds": true, "body": body, "edges": edges, "distance": 3})).unwrap();
    let v = volume(&mut s);
    assert!((v - (8000.0 - chop(3.0))).abs() < 1e-3, "{v}");
}

#[test]
fn a_rounded_corner_takes_a_two_distance_chamfer() {
    let mut s = session();
    let body = rounded_box(&mut s, &[(0.0, 0.0)]);
    let side = vertical_at(&s, 0.9, 0.0);
    s.execute("chamfer", &json!({"replace_rounds": true, "body": body, "edges": [side], "distance": 2, "distance2": 3})).unwrap();
    let v = volume(&mut s);
    assert!((v - (8000.0 - 0.5 * 2.0 * 3.0 * 20.0)).abs() < 1e-3, "{v}");
}

/// A 20 mm tall round post (radius 10) with a flat cut at x = 5; its two vertical cut edges rounded at `r` when given.
/// Between two rounds the post's own wall meets both smoothly, so it reads as a round as well.
fn cut_post(s: &mut Session, r: Option<f64>) -> u64 {
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("circle", &json!({"center": [0, 0], "radius": 10})).unwrap();
    s.execute("rectangle", &json!({"corner": [5, -20], "opposite": [20, 20]})).unwrap();
    let sk = s.active_sketch.unwrap();
    let region = s.doc.sketch(sk).unwrap().regions().iter().find(|g| (g.area - 252.7).abs() < 1.0).map(|g| g.index).unwrap();
    s.execute("extrude", &json!({"sketch": sk.0, "region": region, "distance": 20})).unwrap();
    let body = s.doc.bodies[0].id.0;
    if let Some(r) = r {
        let cut_edges = post_cut_edges(s);
        s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": cut_edges, "radius": r})).unwrap();
    }
    body
}

/// The two vertical edges where the post's flat cut meets its wall.
fn post_cut_edges(s: &Session) -> Vec<u32> {
    let at = |y: f32| edges_where(s, 0, |p| (p[0] - 5.0).abs() < 1e-3 && (p[1] - y).abs() < 1e-2);
    let (a, b) = (at(8.660), at(-8.660));
    assert_eq!((a.len(), b.len()), (1, 1));
    vec![a[0], b[0]]
}

#[test]
fn a_round_beside_a_wall_that_reads_as_a_round_refillets() {
    let mut s = session();
    let body = cut_post(&mut s, None);
    let cut_edges = post_cut_edges(&s);
    s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": cut_edges, "radius": 2})).unwrap();
    let want = volume(&mut s);

    let mut s = session();
    let body = cut_post(&mut s, Some(0.9));
    // Each round's edge on the post's wall.
    let side = edges_where(&s, 0, |p| p[1].abs() > 7.0 && p[0] > 0.0 && p[0] < 4.99 && ((p[0] * p[0] + p[1] * p[1]) - 100.0).abs() < 1e-2);
    assert_eq!(side.len(), 2);
    s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": side, "radius": 2})).unwrap();
    let v = volume(&mut s);
    assert!((v - want).abs() < 1e-3, "{v} against {want}");
}

/// Whether the first body still has a round of radius `r`.
fn has_round(s: &Session, r: f64) -> bool {
    let shape = &s.doc.bodies[0].shape;
    (0..s.kernel.face_count(shape).unwrap()).any(|f| s.kernel.blend_of(shape, f).unwrap().is_some_and(|(x, _)| (x - r).abs() < 1e-6))
}

/// The arc where the round on the (0,0) corner meets the box's top.
fn round_top_arc(s: &Session, r: f32) -> u32 {
    let e = edges_where(s, 0, |p| {
        (p[2] - 20.0).abs() < 1e-3 && p[0] <= r + 1e-3 && p[1] <= r + 1e-3 && ((p[0] - r).powi(2) + (p[1] - r).powi(2) - r * r).abs() < 1e-2
    });
    assert_eq!(e.len(), 1);
    e[0]
}

#[test]
fn filleting_the_end_of_a_round_keeps_the_round() {
    let mut s = session();
    let body = rounded_box(&mut s, &[]);
    let corner = vertical_at(&s, 0.0, 0.0);
    s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": [corner], "radius": 2})).unwrap();
    let arc = round_top_arc(&s, 2.0);
    s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": [arc], "radius": 1})).unwrap();
    assert!(has_round(&s, 2.0), "the corner's 2 mm round is still there");
}

#[test]
fn chamfering_the_end_of_a_round_keeps_the_round() {
    let mut s = session();
    let body = rounded_box(&mut s, &[]);
    let corner = vertical_at(&s, 0.0, 0.0);
    s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": [corner], "radius": 2})).unwrap();
    let arc = round_top_arc(&s, 2.0);
    s.execute("chamfer", &json!({"replace_rounds": true, "body": body, "edges": [arc], "distance": 1})).unwrap();
    assert!(has_round(&s, 2.0), "the corner's 2 mm round is still there");
}

#[test]
fn a_two_distance_chamfer_on_a_rounded_corner_keeps_its_first_distance_on_the_picked_face() {
    let mut s = session();
    let body = rounded_box(&mut s, &[(0.0, 0.0)]);
    // The box's front, flat, facing -y.
    let v = s.execute("inspect", &json!({})).unwrap().value;
    let front =
        v["bodies"][0]["faces"].as_array().unwrap().iter().find(|f| f["normal"][1].as_f64().is_some_and(|y| y < -0.999)).unwrap()["face"]
            .as_u64()
            .unwrap();
    let side = vertical_at(&s, 0.9, 0.0);
    s.execute("chamfer", &json!({"replace_rounds": true, "body": body, "edges": [side], "distance": 1, "distance2": 3, "face": front}))
        .unwrap();
    // The first distance runs along the front: the bevel meets it 1 mm from the corner.
    assert_eq!(edges_where(&s, 0, |p| p[1].abs() < 1e-3 && (p[0] - 1.0).abs() < 1e-3).len(), 1, "a bevel edge on the front at x = 1");
}

#[test]
fn a_two_distance_chamfer_measured_from_the_round_runs_along_the_face_beside_it() {
    let mut s = session();
    let body = rounded_box(&mut s, &[(0.0, 0.0)]);
    let shape = s.doc.bodies[0].shape.clone();
    let round = (0..s.kernel.face_count(&shape).unwrap()).find(|f| s.kernel.blend_of(&shape, *f).unwrap().is_some()).unwrap();
    let side = vertical_at(&s, 0.9, 0.0);
    for (d1, d2, x) in [(1.0, 3.0, 1.0), (3.0, 1.0, 3.0)] {
        let mut s = session();
        rounded_box(&mut s, &[(0.0, 0.0)]);
        s.execute(
            "chamfer",
            &json!({"replace_rounds": true, "body": body, "edges": [side], "distance": d1, "distance2": d2, "face": round}),
        )
        .unwrap();
        // The picked edge lies on the front: the first distance runs along it.
        assert_eq!(edges_where(&s, 0, |p| p[1].abs() < 1e-3 && (p[0] - x).abs() < 1e-3).len(), 1, "a bevel edge on the front at x = {x}");
    }
}

/// The round comes off on the way, which numbers the faces afresh: the picked face is followed, whichever it is.
#[test]
fn a_two_distance_chamfer_on_a_rounded_corner_follows_either_face() {
    let facing = |s: &Session, n: [f64; 3]| {
        let shape = &s.doc.bodies[0].shape;
        let looks = |f: &u32| s.kernel.face_plane(shape, *f).unwrap().is_some_and(|p| p.normal.dot(glam::DVec3::from(n)) > 0.999);
        (0..s.kernel.face_count(shape).unwrap()).find(looks).unwrap()
    };
    // The edge where the round meets the front (facing -y), and where it meets the side (facing -x).
    for (edge, normal) in [((0.9, 0.0), [0.0, -1.0, 0.0]), ((0.0, 0.9), [-1.0, 0.0, 0.0])] {
        for (d1, d2) in [(1.0_f32, 3.0_f32), (3.0, 1.0)] {
            let mut s = session();
            let body = rounded_box(&mut s, &[(0.0, 0.0)]);
            let (picked, face) = (vertical_at(&s, edge.0, edge.1), facing(&s, normal));
            let chamfer = json!({"replace_rounds": true, "body": body, "edges": [picked], "distance": d1, "distance2": d2, "face": face});
            s.execute("chamfer", &chamfer).unwrap();
            let (x, y) = if normal[1] != 0.0 { (d1, d2) } else { (d2, d1) };
            vertical_at(&s, x, 0.0);
            vertical_at(&s, 0.0, y);
        }
    }
}

#[test]
fn a_g2_fillet_with_a_rounded_edge_picked_leaves_the_body_as_it_was() {
    let mut s = session();
    let body = rounded_box(&mut s, &[(0.0, 0.0)]);
    let v0 = volume(&mut s);
    let top_back = edges_where(&s, 0, |p| (p[1] - 20.0).abs() < 1e-3 && (p[2] - 20.0).abs() < 1e-3);
    let edges = [vertical_at(&s, 0.9, 0.0), top_back[0]];
    // A shaped round runs on straight edges between flat faces only, and on the body as it stands.
    let _ = s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": edges, "radius": 1, "continuity": "g2"}));
    let _ = s.execute("fillet", &json!({"replace_rounds": true, "body": body, "edges": edges, "radius": 1, "curvature": -0.5}));
    assert!(has_round(&s, 0.9), "the corner's round is still there");
    assert!(volume(&mut s) <= v0 + 1e-6);
}

/// A 41 mm disc 13 mm tall whose top slopes from radius 33 down to 6 mm at the rim, with a groove cut from 3 mm up,
/// between radius 32 and the rim, all round but for a 15° tab. Returns the two vertical corner edges where the tab's
/// sides meet the groove's back wall.
fn tabbed_disc(s: &mut Session) -> [u32; 2] {
    s.execute("sketch", &json!({"plane": "xz"})).unwrap();
    let outline = [[0.0, 0.0], [41.0, 0.0], [41.0, 6.0], [33.0, 13.0], [0.0, 13.0], [0.0, 0.0]];
    for w in outline.windows(2) {
        s.execute("line", &json!({"a": w[0], "b": w[1]})).unwrap();
    }
    let sketch = s.active_sketch.unwrap().0;
    let axis = json!({"origin": [0, 0, 0], "dir": [0, 0, 1]});
    s.execute("revolve", &json!({"sketch": sketch, "region": 0, "axis": axis, "angle": 360})).unwrap();
    s.execute("sketch", &json!({"plane": "xz"})).unwrap();
    s.execute("rectangle", &json!({"corner": [-45, 3], "opposite": [-32, 20]})).unwrap();
    let sketch = s.active_sketch.unwrap().0;
    s.execute("revolve", &json!({"sketch": sketch, "region": 0, "axis": axis, "angle": 345, "result": "subtract"})).unwrap();
    let on_back_wall = |p: [f32; 3]| ((p[0] * p[0] + p[1] * p[1]).sqrt() - 32.0).abs() < 1e-3;
    let shape = &s.doc.bodies[0].shape;
    let corners: Vec<u32> = edges_where(s, 0, on_back_wall)
        .into_iter()
        .filter(|e| matches!(s.kernel.edge_curve(shape, *e).unwrap(), EdgeCurve::Line { a, b } if (a.z - b.z).abs() > 5.0))
        .collect();
    assert_eq!(corners.len(), 2, "{corners:?}");
    [corners[0], corners[1]]
}

#[test]
fn the_corners_either_side_of_a_tab_fillet_in_one_step_as_one_after_the_other() {
    let mut apart = session();
    let [a, b] = tabbed_disc(&mut apart);
    let body = apart.doc.bodies[0].id.0;
    let EdgeCurve::Line { a: b0, b: b1 } = apart.kernel.edge_curve(&apart.doc.bodies[0].shape, b).unwrap() else { panic!() };
    apart.execute("fillet", &json!({"body": body, "edges": [a], "radius": 4})).unwrap();
    let b = edges_where(&apart, 0, |p| (p[0] as f64 - b0.x).hypot(p[1] as f64 - b0.y) < 1e-3 && (b0 - b1).z.abs() > 5.0);
    apart.execute("fillet", &json!({"body": body, "edges": b, "radius": 4})).unwrap();
    let mut together = session();
    let corners = tabbed_disc(&mut together);
    together.execute("fillet", &json!({"body": body, "edges": corners, "radius": 4})).unwrap();
    let (v1, v2) = (volume(&mut apart), volume(&mut together));
    assert!((v1 - v2).abs() < 1e-6 * v1, "{v1} {v2}");
}

/// #202: faces picked on two bodies (one wall of each of two tubes): Offset Face and Move/Rotate work on the faces of
/// both bodies in one step, as the reference does, rather than only the first body's (Offset) or the whole bodies
/// (Move). The step replays from History with both bodies' faces.
#[test]
fn face_tools_work_on_faces_of_several_bodies() {
    use std::f64::consts::PI;
    let mut s = session();
    for x in [0, 60] {
        s.execute("primitive", &json!({"kind": "cylinder", "at": [x, 0, 0], "diameter": 40, "height": 40})).unwrap();
        let id = s.doc.bodies.last().unwrap().id.0;
        s.execute(
            "primitive",
            &json!({"kind": "cylinder", "at": [x, 0, 0], "diameter": 30, "height": 40, "result": "subtract", "from": [id]}),
        )
        .unwrap();
    }
    assert_eq!(s.doc.bodies.len(), 2);
    let outer = |s: &Session, i: usize| {
        let shape = &s.doc.bodies[i].shape;
        (0..s.kernel.face_count(shape).unwrap())
            .find(|f| {
                s.kernel.face_plane(shape, *f).unwrap().is_none()
                    && s.kernel.measure(shape, shapecraft_kernel::SubShape::Face(*f)).unwrap().0 > 4000.0
            })
            .unwrap()
    };
    let pick_both = |s: &mut Session| {
        let picks: Vec<_> = (0..2).map(|i| json!({"kind": "face", "body": s.doc.bodies[i].id.0, "face": outer(s, i)})).collect();
        s.execute("select", &json!({"picks": picks})).unwrap();
    };
    let tube = PI * (400.0 - 225.0) * 40.0;
    // Offset Face −2 on both walls: both tubes get thinner.
    pick_both(&mut s);
    s.execute("offset_face", &json!({"distance": -2})).unwrap();
    let thin = PI * (324.0 - 225.0) * 40.0;
    assert!((volume(&mut s) / (2.0 * thin) - 1.0).abs() < 1e-3, "{} vs {}", volume(&mut s), 2.0 * thin);
    assert_eq!(s.selection.len(), 2, "both moved walls stay picked");
    assert_eq!(s.doc.history.last().unwrap().kind, "offset_face");
    // History replays it with both bodies' faces: edit the step to −1.
    let step = s.all_steps().iter().rposition(|h| h.kind == "offset_face").unwrap();
    s.execute("edit_step", &json!({"step": step, "params": {"distance": -1}})).unwrap();
    let thinner = PI * (361.0 - 225.0) * 40.0;
    assert!((volume(&mut s) / (2.0 * thinner) - 1.0).abs() < 1e-3, "{} vs {}", volume(&mut s), 2.0 * thinner);
    s.execute("undo", &json!({})).unwrap();
    s.execute("undo", &json!({})).unwrap();
    assert!((volume(&mut s) / (2.0 * tube) - 1.0).abs() < 1e-6);

    // Move/Rotate on both walls, 10 up: the walls slide (each tube's wall now 10 higher) and the bodies stay put.
    pick_both(&mut s);
    s.execute("move_faces", &json!({"by": [0, 0, 10]})).unwrap();
    for i in 0..2 {
        let bb = s.kernel.bounds(&s.doc.bodies[i].shape).unwrap();
        assert!((bb.max.z - 50.0).abs() < 1e-3 && bb.min.z.abs() < 1e-3, "body {i}: {bb:?}");
    }
    assert_eq!(s.selection.len(), 2);
    // Named outright, as the step stores it.
    s.execute("undo", &json!({})).unwrap();
    let (a, b) = (s.doc.bodies[0].id.0, s.doc.bodies[1].id.0);
    let (fa, fb) = (outer(&s, 0), outer(&s, 1));
    s.execute("offset_face", &json!({"body": a, "faces": [fa], "more": [{"body": b, "faces": [fb]}], "distance": -2})).unwrap();
    assert!((volume(&mut s) / (2.0 * thin) - 1.0).abs() < 1e-3);
    assert!(s.execute("offset_face", &json!({"body": a, "faces": [fa], "more": [{"body": a, "faces": [fa]}], "distance": 1})).is_err());
}

/// #220: a loft from a circle to a slot shells cleanly (both open at its ends and closed), while a wall too thick
/// for the loft or a cylinder is still refused as not fitting.
#[test]
fn shell_of_a_circle_to_slot_loft_hollows_cleanly() {
    let make_loft = || {
        let mut s = session();
        let mut profiles = Vec::new();
        for (z, kind, shape) in
            [(0, "circle", json!({"center": [0, 0], "radius": 20})), (30, "slot", json!({"a": [-30, 0], "b": [30, 0], "radius": 6}))]
        {
            s.execute("sketch", &json!({"origin": [0, 0, z], "normal": [0, 0, 1], "x_dir": [1, 0, 0]})).unwrap();
            s.execute(kind, &shape).unwrap();
            profiles.push(json!({"sketch": s.active_sketch.unwrap().0, "region": 0}));
        }
        s.execute("loft", &json!({"profiles": profiles})).unwrap();
        let body = s.doc.bodies[0].id.0;
        let before = volume(&mut s);
        let ends: Vec<u32> = (0..s.kernel.face_count(&s.doc.bodies[0].shape).unwrap())
            .filter(|f| s.kernel.face_plane(&s.doc.bodies[0].shape, *f).unwrap().is_some())
            .collect();
        assert_eq!(ends.len(), 2);
        (s, body, before, ends)
    };
    for open_ends in [true, false] {
        for thickness in [0.2, 2.0] {
            let (mut s, body, before, ends) = make_loft();
            let faces: &[u32] = if open_ends { &ends } else { &[] };
            s.execute("shell", &json!({"body": body, "faces": faces, "thickness": thickness})).unwrap();
            let after = volume(&mut s);
            assert!(after > 100.0 && after < before * 0.5, "open={open_ends} t={thickness}: {after} / {before}");
        }
        let (mut s, body, before, ends) = make_loft();
        let faces: &[u32] = if open_ends { &ends } else { &[] };
        let e = s.execute("shell", &json!({"body": body, "faces": faces, "thickness": 10.0})).unwrap_err().to_string();
        assert!(!e.contains("can't follow"), "open={open_ends} t=10: {e}");
        assert!((volume(&mut s) - before).abs() < 1e-6);
    }
    let (mut s, _, _, _) = make_loft();
    let made = s.execute("primitive", &json!({"kind": "cylinder", "at": [100, 0, 0], "diameter": 20, "height": 60})).unwrap();
    let id = made.value["body"].as_u64().unwrap_or(s.doc.bodies[1].id.0);
    let e = s.execute("shell", &json!({"body": id, "faces": [], "thickness": 12})).unwrap_err().to_string();
    assert!(!e.contains("can't follow"), "{e}");
}

/// A tube 100 across with an 80 hole, 50 tall, standing on z = 0.
fn wide_tube() -> Session {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 100, "height": 50})).unwrap();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 80, "height": 50, "result": "subtract", "from": [1]}))
        .unwrap();
    s
}

/// The circle of this radius at this height on the first body.
fn rim_at(s: &Session, z: f64, radius: f64) -> u32 {
    let shape = &s.doc.bodies[0].shape;
    (0..s.kernel.edge_count(shape).unwrap())
        .find(|e| {
            matches!(s.kernel.edge_curve(shape, *e).unwrap(), shapecraft_kernel::EdgeCurve::Circle { center, radius: r, .. }
                if (center.z - z).abs() < 1e-3 && (r - radius).abs() < 1e-3)
        })
        .unwrap_or_else(|| panic!("no circle of radius {radius} at z {z}"))
}

fn pick_rim(s: &mut Session, z: f64, radius: f64) {
    s.selection = vec![shapecraft_doc::Pick::Edge { body: s.doc.bodies[0].id, edge: rim_at(s, z, radius) }];
}

/// The one edge picked, a circle: its center and radius.
fn picked_rim(s: &Session) -> (glam::DVec3, f64) {
    let [shapecraft_doc::Pick::Edge { body, edge }] = s.selection[..] else { panic!("one edge stays picked: {:?}", s.selection) };
    match s.kernel.edge_curve(&s.doc.body(body).unwrap().shape, edge).unwrap() {
        EdgeCurve::Circle { center, radius, .. } => (center, radius),
        other => panic!("a circle stays picked: {other:?}"),
    }
}

fn near(a: f64, b: f64) -> bool {
    (a / b - 1.0).abs() < 1e-3
}

const TUBE: f64 = 45000.0 * std::f64::consts::PI;

#[test]
fn a_moved_tube_edge_stays_picked_and_moves_again() {
    use std::f64::consts::PI;
    let mut s = wide_tube();
    pick_rim(&mut s, 50.0, 40.0);
    s.execute("move_edge", &json!({"by": [0, 0, -10]})).unwrap();
    assert!(near(volume(&mut s), 122000.0 / 3.0 * PI), "{}", volume(&mut s));
    let (center, radius) = picked_rim(&s);
    assert!(center.distance(glam::DVec3::Z * 40.0) < 1e-3 && (radius - 40.0).abs() < 1e-3, "{center} {radius}");
    s.execute("move_edge", &json!({"by": [0, 0, 10]})).unwrap();
    assert!(near(volume(&mut s), TUBE), "{}", volume(&mut s));
    pick_rim(&mut s, 50.0, 50.0);
    s.execute("move_edge", &json!({"by": [0, 0, -10]})).unwrap();
    assert!(near(volume(&mut s), 121000.0 / 3.0 * PI), "{}", volume(&mut s));
    assert!((picked_rim(&s).1 - 50.0).abs() < 1e-3);
}

#[test]
fn a_turned_tube_edge_stays_picked() {
    let mut s = wide_tube();
    pick_rim(&mut s, 50.0, 40.0);
    s.execute("move_edge", &json!({"origin": [0, 0, 50], "axis": [1, 0, 0], "angle": 10})).unwrap();
    let (center, radius) = picked_rim(&s);
    assert!(center.distance(glam::DVec3::Z * 50.0) < 1e-3 && (radius - 40.0).abs() < 1e-3, "{center} {radius}");
    assert!(s.kernel.bounds(&s.doc.bodies[0].shape).unwrap().max.z > 56.9);
}

fn pick_rims(s: &mut Session, rims: &[(f64, f64)]) {
    let body = s.doc.bodies[0].id;
    s.selection = rims.iter().map(|(z, radius)| shapecraft_doc::Pick::Edge { body, edge: rim_at(s, *z, *radius) }).collect();
}

/// The edges picked, all circles: each one's center and radius.
fn picked_rims(s: &Session) -> Vec<(glam::DVec3, f64)> {
    let rim = |p: &shapecraft_doc::Pick| {
        let shapecraft_doc::Pick::Edge { body, edge } = *p else { panic!("only edges stay picked: {:?}", s.selection) };
        match s.kernel.edge_curve(&s.doc.body(body).unwrap().shape, edge).unwrap() {
            EdgeCurve::Circle { center, radius, .. } => (center, radius),
            other => panic!("a circle stays picked: {other:?}"),
        }
    };
    s.selection.iter().map(rim).collect()
}

/// The lowest and highest z of the first body.
fn z_bounds(s: &Session) -> (f64, f64) {
    let b = s.kernel.bounds(&s.doc.bodies[0].shape).unwrap();
    (b.min.z, b.max.z)
}

#[test]
fn tube_edges_picked_together_move_as_one_step() {
    let mut s = wide_tube();
    pick_rims(&mut s, &[(50.0, 40.0), (0.0, 40.0)]);
    let depth = s.undo_depth();
    s.execute("move_edge", &json!({"by": [0, 0, 10]})).unwrap();
    assert!(near(volume(&mut s), TUBE), "{}", volume(&mut s));
    assert!((z_bounds(&s).1 - 60.0).abs() < 1e-3, "{:?}", z_bounds(&s));
    assert_eq!(s.undo_depth(), depth + 1);
    let picked = picked_rims(&s);
    let [(top, r), (bottom, q)] = picked[..] else { panic!("two edges stay picked: {picked:?}") };
    assert!(top.distance(glam::DVec3::Z * 60.0) < 1e-3 && bottom.distance(glam::DVec3::Z * 10.0) < 1e-3, "{picked:?}");
    assert!((r - 40.0).abs() < 1e-3 && (q - 40.0).abs() < 1e-3, "{picked:?}");
    s.execute("undo", &json!({})).unwrap();
    assert!(near(volume(&mut s), TUBE), "{}", volume(&mut s));
    assert!((z_bounds(&s).1 - 50.0).abs() < 1e-3, "{:?}", z_bounds(&s));
    s.execute("redo", &json!({})).unwrap();
    assert!((z_bounds(&s).1 - 60.0).abs() < 1e-3, "{:?}", z_bounds(&s));
    assert_eq!(picked_rims(&s).len(), 2);
}

#[test]
fn tube_edges_named_in_the_command_move_together() {
    let mut s = wide_tube();
    let edges = [rim_at(&s, 50.0, 40.0), rim_at(&s, 0.0, 50.0)];
    s.execute("move_edge", &json!({"body": 1, "edges": edges, "by": [0, 0, 10]})).unwrap();
    assert!(near(volume(&mut s), 134000.0 / 3.0 * std::f64::consts::PI), "{}", volume(&mut s));
    assert_eq!(picked_rims(&s).len(), 2);
}

#[test]
fn tube_edges_move_through_where_one_alone_cant() {
    let mut s = wide_tube();
    pick_rim(&mut s, 50.0, 40.0);
    s.execute("move_edge", &json!({"by": [0, 0, -60]})).unwrap_err();
    pick_rims(&mut s, &[(50.0, 40.0), (0.0, 40.0)]);
    s.execute("move_edge", &json!({"by": [0, 0, -60]})).unwrap();
    assert!(near(volume(&mut s), TUBE), "{}", volume(&mut s));
    assert!((z_bounds(&s).0 + 60.0).abs() < 1e-3, "{:?}", z_bounds(&s));
}

#[test]
fn tube_edges_turn_together() {
    for turn in [json!({"origin": [0, 0, 25], "axis": [1, 0, 0], "angle": 5}), json!({"origin": [0, 0, 25], "axis": [1, 1, 0], "angle": 5})]
    {
        let mut s = wide_tube();
        pick_rims(&mut s, &[(50.0, 40.0), (0.0, 40.0)]);
        s.execute("move_edge", &turn).unwrap_or_else(|e| panic!("{turn}: {e}"));
        let picked = picked_rims(&s);
        assert!(matches!(picked[..], [(_, r), (_, q)] if (r - 40.0).abs() < 1e-3 && (q - 40.0).abs() < 1e-3), "{turn}: {picked:?}");
        let axis = glam::DVec3::from_array(serde_json::from_value(turn["axis"].clone()).unwrap()).normalize();
        let about =
            |p: glam::DVec3| glam::DVec3::Z * 25.0 + glam::DQuat::from_axis_angle(axis, 5f64.to_radians()) * (p - glam::DVec3::Z * 25.0);
        assert!(
            picked[0].0.distance(about(glam::DVec3::Z * 50.0)) < 1e-3 && picked[1].0.distance(about(glam::DVec3::ZERO)) < 1e-3,
            "{turn}: {picked:?}"
        );
        assert!((volume(&mut s) / TUBE - 1.0).abs() < 0.02, "{turn}: {}", volume(&mut s));
    }
}

#[test]
fn several_edges_with_a_straight_one_are_refused() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 10, "width": 10, "height": 10})).unwrap();
    let body = s.doc.bodies[0].id;
    s.selection = vec![shapecraft_doc::Pick::Edge { body, edge: 0 }, shapecraft_doc::Pick::Edge { body, edge: 1 }];
    let (before, picked) = (volume(&mut s), s.selection.clone());
    let e = s.execute("move_edge", &json!({"by": [0, 0, 1]})).unwrap_err().to_string();
    assert!(e.contains("round"), "{e}");
    assert!((volume(&mut s) - before).abs() < 1e-9);
    assert_eq!(s.selection, picked);
}

#[test]
fn edges_of_two_bodies_are_refused() {
    let mut s = wide_tube();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [200, 0, 0], "diameter": 100, "height": 50})).unwrap();
    let other = &s.doc.bodies[1];
    let round = |e: &u32| matches!(s.kernel.edge_curve(&other.shape, *e).unwrap(), EdgeCurve::Circle { .. });
    let edge = (0..s.kernel.edge_count(&other.shape).unwrap()).find(round).unwrap();
    let picks = vec![
        shapecraft_doc::Pick::Edge { body: s.doc.bodies[0].id, edge: rim_at(&s, 50.0, 40.0) },
        shapecraft_doc::Pick::Edge { body: other.id, edge },
    ];
    s.selection = picks.clone();
    let before = volume(&mut s);
    let e = s.execute("move_edge", &json!({"by": [0, 0, 5]})).unwrap_err().to_string();
    assert!(e.contains("one body"), "{e}");
    assert!((volume(&mut s) - before).abs() < 1e-9);
    assert_eq!(s.selection, picks);
}

#[test]
fn bad_edge_lists_are_refused_and_change_nothing() {
    let mut s = wide_tube();
    let (e, f) = (rim_at(&s, 50.0, 40.0), rim_at(&s, 0.0, 40.0));
    let many: Vec<u32> = (0..65).collect();
    for bad in [
        json!({"body": 1, "edges": [e, e], "by": [0, 0, 5]}),
        json!({"body": 1, "edges": many, "by": [0, 0, 5]}),
        json!({"body": 1, "edges": [], "by": [0, 0, 5]}),
        json!({"body": 1, "edges": [e, 4000], "by": [0, 0, 5]}),
        json!({"body": 1, "edges": [e, f], "by": [0, 0, f64::NAN]}),
        json!({"body": 1, "edges": [e, f], "by": [0, 0, "1e400"]}),
        json!({"body": 1, "edges": [e, f], "origin": [0, 0, 25], "axis": [0, 0, 0], "angle": 5}),
        json!({"body": 1, "edges": [e, f], "origin": [0, 0, 25], "axis": [1, 0, 0], "angle": f64::INFINITY}),
        json!({"edges": [e, f], "by": [0, 0, 5]}),
    ] {
        assert!(s.execute("move_edge", &bad).is_err(), "{bad}");
        assert!(near(volume(&mut s), TUBE), "{bad}: {}", volume(&mut s));
    }
}

#[test]
fn a_zero_move_of_several_edges_changes_nothing() {
    for still in [json!({"by": [0, 0, 0]}), json!({"origin": [0, 0, 25], "axis": [1, 0, 0], "angle": 0})] {
        let mut s = wide_tube();
        pick_rims(&mut s, &[(50.0, 40.0), (0.0, 40.0)]);
        let picked = s.selection.clone();
        s.execute("move_edge", &still).unwrap_or_else(|e| panic!("{still}: {e}"));
        assert!(near(volume(&mut s), TUBE), "{still}: {}", volume(&mut s));
        assert_eq!(s.selection, picked, "{still}");
    }
}

#[test]
fn tube_edges_moved_through_the_body_are_refused() {
    let mut s = wide_tube();
    pick_rims(&mut s, &[(50.0, 40.0), (0.0, 50.0)]);
    let picked = s.selection.clone();
    s.execute("move_edge", &json!({"by": [0, 0, -60]})).unwrap_err();
    assert!(near(volume(&mut s), TUBE), "{}", volume(&mut s));
    assert_eq!(s.selection, picked);
}

#[test]
fn an_edited_move_of_several_edges_keeps_the_next_one_on_its_edges() {
    let mut s = wide_tube();
    let first = s.doc.history.len();
    pick_rims(&mut s, &[(50.0, 40.0), (0.0, 40.0)]);
    s.execute("move_edge", &json!({"by": [0, 0, -10]})).unwrap();
    s.execute("move_edge", &json!({"by": [3, 0, -5]})).unwrap();
    s.execute("edit_step", &json!({"step": first, "params": {"by": [0, 0, 5]}})).unwrap();
    let mut direct = wide_tube();
    pick_rims(&mut direct, &[(50.0, 40.0), (0.0, 40.0)]);
    direct.execute("move_edge", &json!({"by": [0, 0, 5]})).unwrap();
    direct.execute("move_edge", &json!({"by": [3, 0, -5]})).unwrap();
    assert!((volume(&mut s) - volume(&mut direct)).abs() < 0.1, "{} {}", volume(&mut s), volume(&mut direct));
    let (now, want) = (z_bounds(&s), z_bounds(&direct));
    assert!((now.0 - want.0).abs() < 1e-3 && (now.1 - want.1).abs() < 1e-3, "{now:?} {want:?}");
    for z in [50.0, 0.0] {
        let shape = &s.doc.bodies[0].shape;
        let there = |e: &u32| {
            matches!(s.kernel.edge_curve(shape, *e).unwrap(), EdgeCurve::Circle { center, radius, .. }
                if center.distance(glam::DVec3::new(3.0, 0.0, z)) < 1e-3 && (radius - 40.0).abs() < 1e-3)
        };
        assert!((0..s.kernel.edge_count(shape).unwrap()).any(|e| there(&e)), "no inner edge at z {z}");
    }
}

#[test]
fn a_step_with_one_edge_from_an_older_file_replays() {
    let old = json!({"body": 1, "edge": true, "index": 3, "kind": "circle", "center": [0, 0, 50], "rel": [0.5, 0.5, 1], "size": 251.3, "moved": 2});
    let r: shapecraft_doc::TopoRef = serde_json::from_value(old.clone()).unwrap();
    assert_eq!((r.moved, r.moved_at), (2, 0));
    assert!(serde_json::to_value(&r).unwrap().get("moved_at").is_none(), "an edge that is the step's first is written as before");
}

#[test]
fn a_tube_edge_moved_through_the_body_is_refused() {
    for by in [[0, 0, -60], [15, 0, 0]] {
        let mut s = wide_tube();
        let steps = s.doc.history.len();
        pick_rim(&mut s, 50.0, 40.0);
        let e = s.execute("move_edge", &json!({"by": by})).unwrap_err().to_string();
        // Sideways out of its flat ring, the kernel refuses it first, in its own words.
        assert!(by[0] != 0 || e.contains("cross itself"), "{by:?}: {e}");
        assert!(near(volume(&mut s), TUBE), "{by:?}");
        assert_eq!(s.doc.history.len(), steps);
    }
}

#[test]
fn an_edited_edge_move_keeps_the_next_one_on_its_edge() {
    let mut s = wide_tube();
    let first = s.doc.history.len();
    pick_rim(&mut s, 50.0, 40.0);
    s.execute("move_edge", &json!({"by": [0, 0, -10]})).unwrap();
    pick_rim(&mut s, 50.0, 50.0);
    s.execute("move_edge", &json!({"by": [0, 0, -5]})).unwrap();
    s.execute("edit_step", &json!({"step": first, "params": {"by": [0, 0, -20]}})).unwrap();
    rim_at(&s, 30.0, 40.0);
    rim_at(&s, 45.0, 50.0);
}

#[test]
fn a_sloped_ring_offsets() {
    let mut s = wide_tube();
    pick_rim(&mut s, 50.0, 50.0);
    s.execute("move_edge", &json!({"by": [0, 0, -10]})).unwrap();
    let before = volume(&mut s);
    let b = &s.doc.bodies[0];
    let ring = (0..s.kernel.face_count(&b.shape).unwrap())
        .find(|f| {
            let edges = s.kernel.face_edges(&b.shape, *f).unwrap();
            [rim_at(&s, 50.0, 40.0), rim_at(&s, 40.0, 50.0)].iter().all(|e| edges.contains(e))
        })
        .unwrap();
    let body = b.id.0;
    s.execute("offset_face", &json!({"body": body, "faces": [ring], "distance": 2})).unwrap();
    // The slope rises by 2 square to itself: 2·√2 up, over the whole ring.
    let want = before + 900.0 * std::f64::consts::PI * 2.0 * std::f64::consts::SQRT_2;
    assert!(near(volume(&mut s), want), "{} vs {want}", volume(&mut s));
}

/// The wide tube with its outer top edge rounded by 5.
fn filleted_tube() -> Session {
    let mut s = wide_tube();
    let edge = rim_at(&s, 50.0, 50.0);
    s.execute("fillet", &json!({"body": 1, "edges": [edge], "radius": 5})).unwrap();
    assert!(near(volume(&mut s), 139723.84), "{}", volume(&mut s));
    s
}

/// The radii of the first body's fillets.
fn blends(s: &Session) -> Vec<f64> {
    let shape = &s.doc.bodies[0].shape;
    (0..s.kernel.face_count(shape).unwrap()).filter_map(|f| s.kernel.blend_of(shape, f).unwrap()).map(|(r, _)| r).collect()
}

/// Asserts the picked edge is a circle about the z axis at this height, this far across.
fn assert_picked(s: &Session, z: f64, across: f64) {
    let (center, radius) = picked_rim(s);
    assert!(center.distance(glam::DVec3::Z * z) < 1e-3 && (radius * 2.0 - across).abs() < 1e-2, "{center} {radius}");
}

#[test]
fn a_filleted_tube_edge_keeps_its_fillet() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    for (by, left, across, z) in [(-2, 137412.4, 91.96, 48.804), (2, 141739.86, 88.04, 50.804)] {
        let mut s = filleted_tube();
        pick_rim(&mut s, 50.0, 45.0);
        s.execute("move_edge", &json!({"by": [0, 0, by]})).unwrap();
        assert!(near(volume(&mut s), left), "{by}: {}", volume(&mut s));
        assert_eq!(s.kernel.face_count(&s.doc.bodies[0].shape).unwrap(), 5);
        assert_picked(&s, z, across);
        assert!(matches!(blends(&s)[..], [r] if (r - 5.0).abs() < 1e-6), "{:?}", blends(&s));
        if by == -2 {
            rim_at(&s, 43.901, 50.0);
        }
    }
}

#[test]
fn a_filleted_tube_edge_moves_again() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    let mut s = filleted_tube();
    pick_rim(&mut s, 50.0, 45.0);
    s.execute("move_edge", &json!({"by": [0, 0, -2]})).unwrap();
    s.execute("move_edge", &json!({"by": [0, 0, 2]})).unwrap();
    assert!(near(volume(&mut s), 139723.84), "{}", volume(&mut s));
    assert_picked(&s, 50.0, 90.0);
}

#[test]
fn a_fillets_lower_edge_moves_the_same_corner() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    let mut s = filleted_tube();
    pick_rim(&mut s, 45.0, 50.0);
    s.execute("move_edge", &json!({"by": [0, 0, -2]})).unwrap();
    assert!(near(volume(&mut s), 137412.4), "{}", volume(&mut s));
    assert_picked(&s, 43.901, 100.0);
}

#[test]
fn a_filleted_solid_cylinder_grows_with_its_fillet() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    let mut s = session();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 100, "height": 50})).unwrap();
    let edge = rim_at(&s, 50.0, 50.0);
    s.execute("fillet", &json!({"body": 1, "edges": [edge], "radius": 5})).unwrap();
    let before = volume(&mut s);
    pick_rim(&mut s, 50.0, 45.0);
    s.execute("move_edge", &json!({"by": [0, 0, 10]})).unwrap();
    assert!(near(volume(&mut s), before + 25000.0 * std::f64::consts::PI), "{}", volume(&mut s));
    assert_picked(&s, 60.0, 90.0);
    assert!(matches!(blends(&s)[..], [r] if (r - 5.0).abs() < 1e-6), "{:?}", blends(&s));
}

#[test]
fn a_fillet_that_no_longer_fits_is_refused() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    // 0.1 of the wall is left, and the fillet needs 0.5 of it.
    let mut s = filleted_tube();
    pick_rim(&mut s, 50.0, 45.0);
    let e = s.execute("move_edge", &json!({"by": [0, 0, -49.9]})).unwrap_err().to_string();
    assert!(e.contains("fillet beside this edge"), "{e}");
    assert!(near(volume(&mut s), 139723.84), "{}", volume(&mut s));
}

#[test]
fn a_filleted_tube_edge_moves_again_from_anywhere() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    for by in [[0, 0, 15], [0, 0, -20], [3, 0, 0], [3, 0, -3]] {
        let mut s = filleted_tube();
        pick_rim(&mut s, 50.0, 45.0);
        s.execute("move_edge", &json!({"by": by})).unwrap();
        let back = by.map(|v| -v);
        s.execute("move_edge", &json!({"by": back})).unwrap_or_else(|e| panic!("{by:?}: {e}"));
        assert!(near(volume(&mut s), 139723.84), "{by:?}: {}", volume(&mut s));
        assert_picked(&s, 50.0, 90.0);
        assert!(matches!(blends(&s)[..], [r] if (r - 5.0).abs() < 1e-6), "{by:?}: {:?}", blends(&s));
    }
}

/// The filleted tube with these edges moved one after the other.
fn filleted_tube_moved_in_turn(rims: &[(f64, f64)], by: [i32; 3]) -> Session {
    let mut s = filleted_tube();
    for (z, radius) in rims {
        pick_rim(&mut s, *z, *radius);
        s.execute("move_edge", &json!({"by": by})).unwrap_or_else(|e| panic!("{z} {radius}: {e}"));
    }
    s
}

#[test]
fn filleted_tube_edges_move_together_and_keep_the_fillet() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    let rims = [(50.0, 40.0), (0.0, 40.0)];
    let mut s = filleted_tube();
    pick_rims(&mut s, &rims);
    s.execute("move_edge", &json!({"by": [0, 0, 2]})).unwrap();
    assert!(matches!(blends(&s)[..], [r] if (r - 5.0).abs() < 1e-4), "{:?}", blends(&s));
    let picked = picked_rims(&s);
    let [(top, r), (bottom, q)] = picked[..] else { panic!("two edges stay picked: {picked:?}") };
    assert!(top.distance(glam::DVec3::Z * 52.0) < 1e-3 && bottom.distance(glam::DVec3::Z * 2.0) < 1e-3, "{picked:?}");
    assert!((r - 40.0).abs() < 1e-3 && (q - 40.0).abs() < 1e-3, "{picked:?}");
    let mut want = filleted_tube_moved_in_turn(&rims, [0, 0, 2]);
    assert!(near(volume(&mut s), volume(&mut want)), "{} {}", volume(&mut s), volume(&mut want));
}

#[test]
fn a_fillets_edge_and_another_move_together() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    let rims = [(45.0, 50.0), (0.0, 50.0)];
    let mut s = filleted_tube();
    pick_rims(&mut s, &rims);
    s.execute("move_edge", &json!({"by": [0, 0, -2]})).unwrap();
    assert!(matches!(blends(&s)[..], [r] if (r - 5.0).abs() < 1e-4), "{:?}", blends(&s));
    let picked = picked_rims(&s);
    let [(side, r), (bottom, q)] = picked[..] else { panic!("two edges stay picked: {picked:?}") };
    assert!(side.distance(glam::DVec3::Z * 43.901) < 1e-3 && bottom.distance(glam::DVec3::Z * -2.0) < 1e-3, "{picked:?}");
    assert!((r - 50.0).abs() < 1e-3 && (q - 50.0).abs() < 1e-3, "{picked:?}");
    let mut want = filleted_tube_moved_in_turn(&rims, [0, 0, -2]);
    assert!(near(volume(&mut s), volume(&mut want)), "{} {}", volume(&mut s), volume(&mut want));
}

#[test]
fn both_sides_of_one_fillet_move_as_its_corner() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    let mut s = filleted_tube();
    pick_rims(&mut s, &[(50.0, 45.0), (45.0, 50.0)]);
    s.execute("move_edge", &json!({"by": [0, 0, -2]})).unwrap();
    let mut want = filleted_tube_moved_in_turn(&[(45.0, 50.0)], [0, 0, -2]);
    assert!((volume(&mut s) / volume(&mut want) - 1.0).abs() < 1e-6, "{} {}", volume(&mut s), volume(&mut want));
    let picked = picked_rims(&s);
    let [(upper, r), (lower, q)] = picked[..] else { panic!("two edges stay picked: {picked:?}") };
    assert!(upper.distance(glam::DVec3::Z * 48.804) < 1e-3 && (r * 2.0 - 91.96).abs() < 1e-2, "{picked:?}");
    assert!(lower.distance(glam::DVec3::Z * 43.901) < 1e-3 && (q - 50.0).abs() < 1e-3, "{picked:?}");
}

#[test]
fn a_fillet_that_doesnt_fit_after_several_edges_move_is_refused() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    let mut s = filleted_tube();
    pick_rims(&mut s, &[(50.0, 40.0), (0.0, 40.0)]);
    let picked = s.selection.clone();
    s.execute("move_edge", &json!({"by": [0, 0, -49.9]})).unwrap_err();
    assert!(near(volume(&mut s), 139723.84), "{}", volume(&mut s));
    assert_eq!(s.selection, picked);
}

#[test]
fn an_edited_edge_move_keeps_each_later_one_on_its_edge() {
    // The inner edge, then the outer one: the inner edge now ends above it.
    let mut s = wide_tube();
    let first = s.doc.history.len();
    pick_rim(&mut s, 50.0, 40.0);
    s.execute("move_edge", &json!({"by": [0, 0, -10]})).unwrap();
    pick_rim(&mut s, 50.0, 50.0);
    s.execute("move_edge", &json!({"by": [0, 0, -5]})).unwrap();
    s.execute("edit_step", &json!({"step": first, "params": {"by": [0, 0, 5]}})).unwrap();
    rim_at(&s, 55.0, 40.0);
    rim_at(&s, 45.0, 50.0);
    // The inner edge twice.
    let mut s = wide_tube();
    pick_rim(&mut s, 50.0, 40.0);
    s.execute("move_edge", &json!({"by": [0, 0, -10]})).unwrap();
    s.execute("move_edge", &json!({"by": [0, 0, -5]})).unwrap();
    s.execute("edit_step", &json!({"step": first, "params": {"by": [0, 0, 5]}})).unwrap();
    rim_at(&s, 50.0, 40.0);
    rim_at(&s, 50.0, 50.0);
}

#[test]
fn an_edge_move_whose_last_one_is_gone_keeps_its_edge() {
    for gone in ["delete_step", "suppress_step"] {
        let mut s = wide_tube();
        pick_rim(&mut s, 50.0, 50.0);
        s.execute("move_edge", &json!({"by": [0, 0, -5]})).unwrap();
        let second = s.doc.history.len();
        pick_rim(&mut s, 50.0, 40.0);
        s.execute("move_edge", &json!({"by": [0, 0, 6]})).unwrap();
        s.execute("move_edge", &json!({"by": [0, 0, 4]})).unwrap();
        s.replayed = Default::default(); // as in a project just opened: every step runs again
        s.execute(gone, &json!({"step": second})).unwrap();
        rim_at(&s, 45.0, 50.0);
        rim_at(&s, 54.0, 40.0);
        s.execute("edit_step", &json!({"step": second - 1, "params": {"by": [0, 0, 3]}})).unwrap();
        rim_at(&s, 53.0, 50.0);
        rim_at(&s, 54.0, 40.0);
    }
}

#[test]
fn an_edited_fillet_edge_move_keeps_the_next_one_on_its_edge() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    let mut s = filleted_tube();
    let first = s.doc.history.len();
    pick_rim(&mut s, 50.0, 45.0);
    s.execute("move_edge", &json!({"by": [0, 0, -2]})).unwrap();
    s.execute("move_edge", &json!({"by": [0, 0, -3]})).unwrap();
    s.execute("edit_step", &json!({"step": first, "params": {"by": [0, 0, 4]}})).unwrap();
    let mut once = filleted_tube();
    pick_rim(&mut once, 50.0, 45.0);
    once.execute("move_edge", &json!({"by": [0, 0, 1]})).unwrap();
    assert!((volume(&mut s) - volume(&mut once)).abs() < 0.1, "{} {}", volume(&mut s), volume(&mut once));
    rim_at(&s, 50.0, 40.0);
    assert_eq!(blends(&s).len(), 1);
}

#[test]
fn an_edge_moved_across_from_a_fillet_keeps_it() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    // (radius of the fillet on the outer top edge, of the one on the inner, the edge picked, its corner, the move)
    for (outer, inner, picked, corner, by) in [
        (5.0, 0.0, (50.0, 40.0), 40.0, [0, 0, -5]),
        (5.0, 0.0, (50.0, 40.0), 40.0, [0, 0, 3]),
        (5.0, 0.0, (50.0, 40.0), 40.0, [2, 0, -3]),
        (3.0, 3.0, (50.0, 43.0), 40.0, [0, 0, -4]),
        (3.0, 3.0, (50.0, 47.0), 50.0, [0, 0, 4]),
    ] {
        let lift = |r: f64| if corner == r { f64::from(by[2]) } else { 0.0 };
        let round = |s: &mut Session, moved: f64| {
            for (r, size) in [(50.0, outer), (40.0, inner)].into_iter().filter(|(_, size)| *size > 0.0) {
                let edge = rim_at(s, 50.0 + moved * lift(r), r);
                s.execute("fillet", &json!({"body": 1, "edges": [edge], "radius": size})).unwrap();
            }
        };
        // Rounded, then moved: the same body as moved, then rounded.
        let mut s = wide_tube();
        round(&mut s, 0.0);
        pick_rim(&mut s, picked.0, picked.1);
        s.execute("move_edge", &json!({"by": by})).unwrap_or_else(|e| panic!("{outer} {inner} {by:?}: {e}"));
        assert_eq!(s.selection.len(), 1);
        let mut want = wide_tube();
        pick_rim(&mut want, 50.0, corner);
        want.execute("move_edge", &json!({"by": by})).unwrap();
        round(&mut want, 1.0);
        assert!((volume(&mut s) - volume(&mut want)).abs() < 0.5, "{by:?}: {} {}", volume(&mut s), volume(&mut want));
        assert_eq!(blends(&s).len(), blends(&want).len(), "{by:?}");
    }
}

#[test]
fn a_solid_cylinders_edge_moved_through_its_far_end_is_refused() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 100, "height": 50})).unwrap();
    for by in [-50, -60] {
        pick_rim(&mut s, 50.0, 50.0);
        s.execute("move_edge", &json!({"by": [0, 0, by]})).unwrap_err();
        assert!(near(volume(&mut s), 125000.0 * std::f64::consts::PI), "{by}");
    }
}

#[test]
fn a_turned_fillet_edge_says_why_it_stays() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    let mut s = filleted_tube();
    pick_rim(&mut s, 50.0, 45.0);
    let turn = json!({"origin": [0, 0, 50], "axis": [1, 0, 0], "angle": 5});
    s.execute("move_edge", &turn).unwrap();
    for again in [turn, json!({"by": [0, 0, 1]})] {
        let e = s.execute("move_edge", &again).unwrap_err().to_string();
        assert!(e.contains("part of the fillet"), "{e}");
    }
}

/// The round wall of the first body whose round edges are circles of this radius.
fn wall(s: &Session, radius: f64) -> u32 {
    let shape = &s.doc.bodies[0].shape;
    (0..s.kernel.face_count(shape).unwrap())
        .find(|f| {
            s.kernel.face_plane(shape, *f).unwrap().is_none()
                && s.kernel.axis_of(shape, shapecraft_kernel::SubShape::Face(*f)).unwrap().is_some()
                && s.kernel.face_edges(shape, *f).unwrap().iter().all(|e| match s.kernel.edge_curve(shape, *e).unwrap() {
                    EdgeCurve::Circle { radius: r, .. } => (r - radius).abs() < 1e-3,
                    curve => matches!(curve, EdgeCurve::Line { .. }), // where the wall closes on itself
                })
        })
        .unwrap_or_else(|| panic!("no round wall of radius {radius}"))
}

#[test]
fn a_tubes_inner_wall_moves_as_its_edges() {
    let mut s = wide_tube();
    let inner = wall(&s, 40.0);
    s.execute("move_faces", &json!({"body": 1, "faces": [inner], "by": [0, 0, 10]})).unwrap();
    assert!(near(volume(&mut s), TUBE), "{}", volume(&mut s));
    assert!((z_bounds(&s).1 - 60.0).abs() < 1e-3, "{:?}", z_bounds(&s));
    let [Pick::Face { body, face }] = s.selection[..] else { panic!("one face stays picked: {:?}", s.selection) };
    assert!(s.kernel.face_plane(&s.doc.body(body).unwrap().shape, face).unwrap().is_none(), "the wall stays picked");
}

#[test]
fn a_tubes_outer_wall_moves_as_its_edges() {
    let mut s = wide_tube();
    let outer = wall(&s, 50.0);
    s.execute("move_faces", &json!({"body": 1, "faces": [outer], "by": [0, 0, 10]})).unwrap();
    assert!(near(volume(&mut s), TUBE), "{}", volume(&mut s));
    let (low, high) = z_bounds(&s);
    assert!(low.abs() < 1e-3 && (high - 60.0).abs() < 1e-3, "{low} {high}");
}

#[test]
fn both_walls_of_a_tube_move_it() {
    let mut s = wide_tube();
    let walls = [wall(&s, 40.0), wall(&s, 50.0)];
    s.execute("move_faces", &json!({"body": 1, "faces": walls, "by": [0, 0, 10]})).unwrap();
    assert!(near(volume(&mut s), TUBE), "{}", volume(&mut s));
    let (low, high) = z_bounds(&s);
    assert!((low - 10.0).abs() < 1e-3 && (high - 60.0).abs() < 1e-3, "{low} {high}");
}

#[test]
fn a_tubes_wall_turns_as_its_edges() {
    for axis in [[1, 0, 0], [1, 1, 0]] {
        let turn = json!({"origin": [0, 0, 25], "axis": axis, "angle": 5});
        let mut s = wide_tube();
        let mut faces = turn.clone();
        faces["body"] = json!(1);
        faces["faces"] = json!([wall(&s, 40.0)]);
        s.execute("move_faces", &faces).unwrap_or_else(|e| panic!("{axis:?}: {e}"));
        let mut twin = wide_tube();
        pick_rims(&mut twin, &[(50.0, 40.0), (0.0, 40.0)]);
        twin.execute("move_edge", &turn).unwrap_or_else(|e| panic!("{axis:?}: {e}"));
        assert!((volume(&mut s) - volume(&mut twin)).abs() < 1e-6, "{axis:?}: {} {}", volume(&mut s), volume(&mut twin));
    }
}

#[test]
fn a_solid_cylinders_wall_moves_it() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 100, "height": 50})).unwrap();
    let side = wall(&s, 50.0);
    s.execute("move_faces", &json!({"body": 1, "faces": [side], "by": [0, 0, 10]})).unwrap();
    assert!(near(volume(&mut s), 125000.0 * std::f64::consts::PI), "{}", volume(&mut s));
    let (low, high) = z_bounds(&s);
    assert!((low - 10.0).abs() < 1e-3 && (high - 60.0).abs() < 1e-3, "{low} {high}");
}

#[test]
fn a_stepped_shafts_wall_slopes_the_shoulder() {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 100, "height": 50})).unwrap();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 50], "diameter": 60, "height": 30, "result": "union"})).unwrap();
    assert_eq!(s.doc.bodies.len(), 1);
    let neck = wall(&s, 30.0);
    s.execute("move_faces", &json!({"body": 1, "faces": [neck], "by": [0, 0, 10]})).unwrap();
    assert!(near(volume(&mut s), 505000.0 / 3.0 * std::f64::consts::PI), "{}", volume(&mut s));
    assert!((z_bounds(&s).1 - 90.0).abs() < 1e-3, "{:?}", z_bounds(&s));
}

/// A plate 120 by 120, 10 thick, with a hole 40 across through its middle.
fn holed_plate() -> Session {
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 120, "width": 120, "height": 10})).unwrap();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 40, "height": 10, "result": "subtract", "from": [1]}))
        .unwrap();
    s
}

#[test]
fn a_hole_through_a_plate_moves_as_before() {
    let mut s = holed_plate();
    let before = volume(&mut s);
    let hole = wall(&s, 20.0);
    s.execute("move_faces", &json!({"body": 1, "faces": [hole], "by": [10, 0, 0]})).unwrap();
    assert!((volume(&mut s) / before - 1.0).abs() < 1e-6, "{} {before}", volume(&mut s));
    let shape = &s.doc.bodies[0].shape;
    let moved = (0..s.kernel.edge_count(shape).unwrap()).any(|e| {
        matches!(s.kernel.edge_curve(shape, e).unwrap(), EdgeCurve::Circle { center, radius, .. }
            if (radius - 20.0).abs() < 1e-3 && (center.x - 10.0).abs() < 1e-3 && center.y.abs() < 1e-3)
    });
    assert!(moved, "the hole is 10 along x");
}

#[test]
fn rims_of_a_hole_through_a_plate_say_why_they_dont_move_together() {
    let mut s = holed_plate();
    let before = volume(&mut s);
    pick_rims(&mut s, &[(10.0, 20.0), (0.0, 20.0)]);
    let picked = s.selection.clone();
    let e = s.execute("move_edge", &json!({"by": [0, 0, 2]})).unwrap_err().to_string();
    assert!(e.contains("only between round walls and flat ends"), "{e}");
    assert!((volume(&mut s) - before).abs() < 1e-9, "{} {before}", volume(&mut s));
    assert_eq!(s.selection, picked);
}

#[test]
fn a_copied_wall_goes_the_old_way() {
    let mut s = wide_tube();
    let inner = wall(&s, 40.0);
    s.execute("move_faces", &json!({"body": 1, "faces": [inner], "by": [0, 0, 10], "copy": true})).unwrap();
    assert!((volume(&mut s) / 141371.66941154076 - 1.0).abs() < 1e-6, "{}", volume(&mut s));
    assert_eq!(s.kernel.face_count(&s.doc.bodies[0].shape).unwrap(), 4);
}

#[test]
fn a_wall_with_a_fillet_across_a_face_beside_it_goes_the_old_way() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    // A second, smaller hole with its top edge rounded: a fillet at the far side of the plate's top.
    let mut s = holed_plate();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [40, 0, 0], "diameter": 10, "height": 10, "result": "subtract", "from": [1]}))
        .unwrap();
    let small = edges_where(&s, 0, |p| (p[2] - 10.0).abs() < 1e-3 && ((p[0] - 40.0).hypot(p[1]) - 5.0).abs() < 1e-2);
    s.execute("fillet", &json!({"body": 1, "edges": small, "radius": 1})).unwrap();
    assert_eq!(blends(&s).len(), 1);
    let hole = wall(&s, 20.0);
    s.execute("move_faces", &json!({"body": 1, "faces": [hole], "by": [-10, 0, 0]})).unwrap();
    assert!((volume(&mut s) / 130641.18812115476 - 1.0).abs() < 1e-6, "{}", volume(&mut s));
    assert_eq!(s.kernel.face_count(&s.doc.bodies[0].shape).unwrap(), 9);
    assert_eq!(blends(&s).len(), 1);
}

#[test]
fn more_walls_than_edges_move_together_go_the_old_way() {
    // 33 holes through a strip: 66 edges.
    let mut s = session();
    s.execute("primitive", &json!({"kind": "box", "at": [0, 0, 0], "length": 340, "width": 20, "height": 5})).unwrap();
    for i in 0..33 {
        let hole = json!({"kind": "cylinder", "at": [10 * i - 160, 0, 0], "diameter": 4, "height": 5, "result": "subtract", "from": [1]});
        s.execute("primitive", &hole).unwrap();
    }
    let before = volume(&mut s);
    let shape = &s.doc.bodies[0].shape;
    let walls: Vec<u32> = (0..s.kernel.face_count(shape).unwrap()).filter(|f| s.kernel.face_plane(shape, *f).unwrap().is_none()).collect();
    assert_eq!(walls.len(), 33);
    s.execute("move_faces", &json!({"body": 1, "faces": walls, "by": [0, 3, 0]})).unwrap();
    assert!((volume(&mut s) / before - 1.0).abs() < 1e-6, "{} {before}", volume(&mut s));
    assert_eq!(s.selection.len(), 33);
}

/// The first body's one fillet face.
fn fillet_face(s: &Session) -> u32 {
    let shape = &s.doc.bodies[0].shape;
    let found: Vec<u32> = (0..s.kernel.face_count(shape).unwrap()).filter(|f| s.kernel.blend_of(shape, *f).unwrap().is_some()).collect();
    let [face] = found[..] else { panic!("one fillet: {found:?}") };
    face
}

#[test]
fn a_tubes_fillet_moves_as_its_corner() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    for by in [-2, 2] {
        let mut s = filleted_tube();
        let face = fillet_face(&s);
        s.execute("move_faces", &json!({"body": 1, "faces": [face], "by": [0, 0, by]})).unwrap();
        let mut twin = filleted_tube();
        pick_rim(&mut twin, 50.0, 45.0);
        twin.execute("move_edge", &json!({"by": [0, 0, by]})).unwrap();
        assert!((volume(&mut s) - volume(&mut twin)).abs() < 1e-6, "{by}: {} {}", volume(&mut s), volume(&mut twin));
        assert!((volume(&mut s) - 139723.84).abs() > 1000.0, "{by}: the body changed");
        assert!(matches!(blends(&s)[..], [r] if (r - 5.0).abs() < 1e-6), "{by}: {:?}", blends(&s));
    }
}

#[test]
fn a_fillet_round_a_plates_hole_moves_the_old_way() {
    if std::env::var("SHAPECRAFT_TEST_KERNEL").as_deref() == Ok("rust") {
        return; // it can't take a fillet off yet
    }
    let mut s = holed_plate();
    let rim = edges_where(&s, 0, |p| (p[2] - 10.0).abs() < 1e-3 && (p[0].hypot(p[1]) - 20.0).abs() < 1e-2);
    s.execute("fillet", &json!({"body": 1, "edges": rim, "radius": 2})).unwrap();
    let face = fillet_face(&s);
    s.execute("move_faces", &json!({"body": 1, "faces": [face], "by": [0, 0, 1]})).unwrap();
    assert!((volume(&mut s) / 131422.68138559823 - 1.0).abs() < 1e-6, "{}", volume(&mut s));
    assert_eq!(s.kernel.face_count(&s.doc.bodies[0].shape).unwrap(), 8);
}

/// A 20 × 20 box `depth` high (its extrude is step 1), its body, top and bottom.
fn boxed(depth: f64) -> (Session, shapecraft_doc::ItemId, u32, u32) {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [0, 0], "opposite": [20, 20]})).unwrap();
    s.execute("extrude", &json!({"sketch": 1, "region": 0, "distance": depth})).unwrap();
    s.selection.clear();
    let (body, top, bottom) = (s.doc.bodies[0].id, face_facing(&s, glam::DVec3::Z), face_facing(&s, glam::DVec3::NEG_Z));
    (s, body, top, bottom)
}

fn height(s: &Session) -> f64 {
    crate::cmd::body_box(s, &s.doc.bodies[0]).unwrap().max.z
}

#[test]
fn a_total_keeps_its_total_when_the_box_changes() {
    for (total, distance, after) in [(true, 62.0, 62.0), (false, 10.0, 50.0)] {
        let (mut s, body, top, bottom) = boxed(52.0);
        let mut p = json!({"body": body.0, "faces": [top], "distance": distance});
        if total {
            p["distance_type"] = json!("total");
            p["opposite"] = json!({"body": body.0, "face": bottom});
        }
        s.execute("offset_face", &p).unwrap();
        assert!((height(&s) - 62.0).abs() < 1e-5, "{}", height(&s));
        s.execute("edit_step", &json!({"step": 1, "params": {"distance": 40}})).unwrap();
        assert!((height(&s) - after).abs() < 1e-5, "total {total}: {}", height(&s));
    }
}

#[test]
fn a_total_steps_distance_can_be_the_gap_or_an_expression() {
    let (mut s, body, top, bottom) = boxed(52.0);
    let opposite = json!({"body": body.0, "face": bottom});
    s.execute("offset_face", &json!({"body": body.0, "faces": [top], "distance": 60, "distance_type": "total", "opposite": opposite}))
        .unwrap();
    for (distance, after) in [(json!("60 + 2"), 62.0), (json!(52), 52.0)] {
        s.execute("edit_step", &json!({"step": 2, "params": {"distance": distance}})).unwrap();
        assert!((height(&s) - after).abs() < 1e-5, "{}", height(&s));
        assert_eq!(s.doc.history.last().unwrap().kind, "offset_face");
    }
}

#[test]
fn a_total_is_refused_with_a_reason() {
    // The box with a lower shelf at 30 beside it, and a cylinder of its own.
    let (mut s, body, ..) = boxed(52.0);
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    s.execute("rectangle", &json!({"corner": [20, 0], "opposite": [30, 20]})).unwrap();
    let sketch = s.active_sketch.unwrap().0;
    s.execute("extrude", &json!({"sketch": sketch, "region": 0, "distance": 30, "result": "union"})).unwrap();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [100, 0, 0], "diameter": 20, "height": 60})).unwrap();
    s.selection.clear();
    let b = s.doc.body(body).unwrap().shape.clone();
    let face = |z: f64, up: f64| {
        (0..s.kernel.face_count(&b).unwrap())
            .find(|&f| s.kernel.face_plane(&b, f).unwrap().is_some_and(|p| p.normal.z * up > 0.9 && (p.origin.z - z).abs() < 1e-6))
            .unwrap()
    };
    let (top, shelf, bottom, side) = (face(52.0, 1.0), face(30.0, 1.0), face(0.0, -1.0), face_facing(&s, glam::DVec3::NEG_X));
    let rod = s.doc.bodies.iter().find(|b| b.id != body).unwrap();
    let (rod_id, rod_shape) = (rod.id, rod.shape.clone());
    let wall = (0..3).find(|&f| s.kernel.face_plane(&rod_shape, f).unwrap().is_none()).unwrap();
    let to = |body: shapecraft_doc::ItemId, face: u32| json!({"body": body.0, "face": face});
    let cases = [
        ("nothing left", json!({"body": body.0, "faces": [top], "distance": 0, "opposite": to(body, bottom)})),
        ("below nothing", json!({"body": body.0, "faces": [top], "distance": -5, "opposite": to(body, bottom)})),
        ("two faces", json!({"body": body.0, "faces": [top, shelf], "distance": 60, "opposite": to(body, bottom)})),
        ("no opposite", json!({"body": body.0, "faces": [top], "distance": 60})),
        ("itself", json!({"body": body.0, "faces": [top], "distance": 60, "opposite": to(body, top)})),
        ("a side", json!({"body": body.0, "faces": [top], "distance": 60, "opposite": to(body, side)})),
        ("in front", json!({"body": body.0, "faces": [shelf], "distance": 60, "opposite": to(body, top)})),
        ("another body", json!({"body": body.0, "faces": [top], "distance": 60, "opposite": to(rod_id, 0)})),
        ("no such face", json!({"body": body.0, "faces": [top], "distance": 60, "opposite": to(body, 999)})),
        ("round", json!({"body": rod_id.0, "faces": [wall], "distance": 60, "opposite": to(rod_id, (wall + 1) % 3)})),
    ];
    let steps = s.doc.history.len();
    for (why, mut p) in cases {
        p["distance_type"] = json!("total");
        let e = s.execute("offset_face", &p);
        assert!(e.is_err(), "{why}");
        assert!((height(&s) - 52.0).abs() < 1e-5, "{why}");
        assert_eq!(s.doc.history.len(), steps, "{why}");
    }
    // A parallel face that looks the same way is fine as long as it lies behind.
    let p = json!({"body": body.0, "faces": [top], "distance": 32, "distance_type": "total", "opposite": to(body, shelf)});
    s.execute("offset_face", &p).unwrap();
    assert!((height(&s) - 62.0).abs() < 1e-5, "{}", height(&s));
}

#[test]
fn setting_the_type_to_offset_drops_the_opposite_face() {
    let (mut s, body, top, bottom) = boxed(52.0);
    let opposite = json!({"body": body.0, "face": bottom});
    s.execute("offset_face", &json!({"body": body.0, "faces": [top], "distance": 62, "distance_type": "total", "opposite": opposite}))
        .unwrap();
    s.execute("edit_step", &json!({"step": 2, "params": {"distance_type": "offset", "distance": 10}})).unwrap();
    assert!(s.doc.history[2].entries[0].params.get("opposite").is_none());
    assert!((height(&s) - 62.0).abs() < 1e-5);
}

#[test]
fn a_total_survives_saving_and_opening() {
    let (mut s, body, top, bottom) = boxed(52.0);
    let opposite = json!({"body": body.0, "face": bottom});
    s.execute("offset_face", &json!({"body": body.0, "faces": [top], "distance": 62, "distance_type": "total", "opposite": opposite}))
        .unwrap();
    let dir = std::env::temp_dir().join(format!("shapecraft-offset-total-{}", std::process::id()));
    s.execute("save", &json!({"path": dir.to_string_lossy()})).unwrap();
    let doc = shapecraft_doc::project::load(s.kernel.as_ref(), &dir).unwrap();
    let mut t = Session::with_document(s.kernel.clone(), doc, None);
    t.execute("edit_step", &json!({"step": 1, "params": {"distance": 40}})).unwrap();
    assert!((height(&t) - 62.0).abs() < 1e-5, "{}", height(&t));
    let _ = std::fs::remove_dir_all(&dir);
}

/// A 30 × 30 × 10 plate with a 10 mm hole through it, or a 10 mm rod: the circle is in step 0. With its round wall.
fn round_wall(hole: bool) -> (Session, shapecraft_doc::ItemId, u32) {
    let mut s = session();
    s.execute("sketch", &json!({"plane": "xy"})).unwrap();
    if hole {
        s.execute("rectangle", &json!({"corner": [-15, -15], "opposite": [15, 15]})).unwrap();
    }
    s.execute("circle", &json!({"center": [0, 0], "radius": 5})).unwrap();
    let sketch = s.active_sketch.unwrap();
    let regions = s.doc.sketch(sketch).unwrap().regions();
    let biggest = regions.iter().max_by(|a, b| a.area.total_cmp(&b.area)).unwrap().index;
    s.execute("extrude", &json!({"sketch": sketch.0, "region": biggest, "distance": 10, "result": "new"})).unwrap();
    s.selection.clear();
    let b = &s.doc.bodies[0];
    let wall = (0..s.kernel.face_count(&b.shape).unwrap()).find(|&f| s.kernel.face_plane(&b.shape, f).unwrap().is_none()).unwrap();
    let id = b.id;
    (s, id, wall)
}

/// The radius of the first body's round wall.
fn wall_radius(s: &Session) -> f64 {
    let b = &s.doc.bodies[0];
    (0..s.kernel.face_count(&b.shape).unwrap()).find_map(|f| s.face_radius(b.id, f)).unwrap()
}

#[test]
fn a_round_face_ends_up_at_the_size_given() {
    for hole in [false, true] {
        for (kind, distance, radius) in [("diameter", 14.0, 7.0), ("diameter", 6.0, 3.0), ("radius", 7.0, 7.0), ("radius", 3.0, 3.0)] {
            let (mut s, body, wall) = round_wall(hole);
            s.execute("offset_face", &json!({"body": body.0, "faces": [wall], "distance": distance, "distance_type": kind})).unwrap();
            assert!((wall_radius(&s) - radius).abs() < 1e-5, "hole {hole}, {kind} {distance}: {}", wall_radius(&s));
        }
    }
}

#[test]
fn a_diameter_stays_when_the_cylinder_changes() {
    for (kind, distance, after) in [(Some("diameter"), 14.0, 7.0), (Some("radius"), 7.0, 7.0), (None, 2.0, 8.0)] {
        let mut s = session();
        s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 10, "height": 10})).unwrap();
        s.selection.clear();
        let b = &s.doc.bodies[0];
        let (body, wall) = (b.id, (0..3).find(|&f| s.kernel.face_plane(&b.shape, f).unwrap().is_none()).unwrap());
        let mut p = json!({"body": body.0, "faces": [wall], "distance": distance});
        if let Some(kind) = kind {
            p["distance_type"] = json!(kind);
        }
        s.execute("offset_face", &p).unwrap();
        assert!((wall_radius(&s) - 7.0).abs() < 1e-5);
        s.execute("edit_step", &json!({"step": 0, "params": {"diameter": 12}})).unwrap();
        assert!((wall_radius(&s) - after).abs() < 1e-5, "{kind:?}: {}", wall_radius(&s));
    }
}

#[test]
fn a_diameter_is_refused_with_a_reason() {
    let (mut s, body, wall) = round_wall(false);
    let steps = s.doc.history.len();
    let flat = (wall + 1) % 3;
    for (face, distance, why) in
        [(wall, 0.0, "the diameter must be positive"), (wall, -4.0, "the diameter must be positive"), (flat, 12.0, "round faces")]
    {
        let p = json!({"body": body.0, "faces": [face], "distance": distance, "distance_type": "diameter"});
        let e = s.execute("offset_face", &p).unwrap_err().to_string();
        assert!(e.contains(why), "{e}");
        assert_eq!((s.doc.history.len(), (wall_radius(&s) * 1e4).round()), (steps, 5e4));
    }
}

#[test]
fn a_rod_cut_at_a_slant_takes_a_diameter() {
    // Neither end of its wall is a circle.
    let mut s = session();
    s.execute("primitive", &json!({"kind": "cylinder", "at": [0, 0, 0], "diameter": 10, "height": 40})).unwrap();
    s.execute("sketch", &json!({"plane": "xz"})).unwrap();
    let corners = [[-20, 5], [20, 15], [20, 35], [-20, 25]];
    for i in 0..4 {
        s.execute("line", &json!({"a": corners[i], "b": corners[(i + 1) % 4]})).unwrap();
    }
    let sketch = s.active_sketch.unwrap().0;
    s.execute("extrude", &json!({"sketch": sketch, "region": 0, "distance": 60, "sides": "symmetric", "result": "intersect"})).unwrap();
    s.selection.clear();
    let b = &s.doc.bodies[0];
    let (body, wall) = (b.id, (0..3).find(|&f| s.kernel.face_plane(&b.shape, f).unwrap().is_none()).unwrap());
    assert!((wall_radius(&s) - 5.0).abs() < 1e-5);
    s.execute("offset_face", &json!({"body": body.0, "faces": [wall], "distance": 12, "distance_type": "diameter"})).unwrap();
    assert!((wall_radius(&s) - 6.0).abs() < 1e-4, "{}", wall_radius(&s));
}

/// A slab with round ends on a round plate's own rim, reaching a little into the plate: joined, scraps of the walls they
/// share stayed inside, and no edge of the body could be rounded any more (#258).
#[test]
fn a_slab_on_a_round_plates_rim_joins_closed() {
    let mut s = session();
    let mut run = |steps: &[(&str, serde_json::Value)]| {
        for (command, params) in steps {
            s.execute(command, params).unwrap();
        }
    };
    run(&[
        ("sketch", json!({"plane": "xy"})),
        ("circle", json!({"center": [0, 0], "radius": 15})),
        ("extrude", json!({"sketch": 1, "region": 0, "distance": 12})),
        ("sketch", json!({"at": {"origin": [0, 0, 12], "x": [1, 0, 0], "y": [0, 1, 0]}, "body": 2, "face": 2})),
        ("rectangle", json!({"center": [0, 0], "size": [34, 10]})),
        ("project", json!({"edges": [{"body": 2, "edge": 2}]})),
        ("trim", json!({"at": [-12.9377, -7.33026], "entity": 4})),
        ("trim", json!({"at": [-7.73054, 12.7256], "entity": 4})),
        ("trim", json!({"at": [-15.8417, -5.0951], "entity": 0})),
        ("extrude", json!({"sketch": 3, "region": 0, "distance": 25, "result": "new"})),
        ("sketch", json!({"plane": "yz"})),
        ("line", json!({"a": [-5, 12], "b": [-3, 37]})),
        ("line", json!({"a": [-3, 37], "b": [3, 37]})),
        ("line", json!({"a": [3, 37], "b": [5, 12]})),
        ("line", json!({"a": [5, 12], "b": [-5, 12]})),
        ("extrude", json!({"sketch": 5, "region": 0, "distance": 19.9, "sides": "symmetric", "result": "intersect", "from": [4]})),
        ("sketch", json!({"plane": "xz"})),
        ("rectangle", json!({"corner": [-9.5, 11.9999], "opposite": [9.5, 31]})),
        (
            "extrude",
            json!({"sketch": 6, "region": 0, "distance": -21.5, "extent": "through_all", "sides": "symmetric", "result": "subtract", "from": [4]}),
        ),
        ("fillet", json!({"body": 4, "edges": [20, 23], "radius": 3.4})),
        ("offset_face", json!({"body": 4, "faces": [10, 3], "distance": 1.4})),
        ("union", json!({"target": 4, "tools": [2], "keep": "none"})),
    ]);
    let joined = s.doc.bodies[0].clone();
    assert!(s.kernel.is_valid(&joined.shape).unwrap(), "a whole body");
    let mesh = &joined.mesh;
    let foot = mesh.edges.iter().position(|l| l.iter().all(|q| (q[0] - 9.5).abs() < 1e-3 && (q[2] - 12.0).abs() < 1e-3)).unwrap();
    s.execute("fillet", &json!({"body": 4, "edges": [mesh.edge_ids[foot]], "radius": 2})).unwrap();
}
