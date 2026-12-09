//! The Print workspace's checks, fixes and exports.

use glam::DVec3;
use serde_json::json;
use std::sync::Arc;

use super::session;
use crate::Session;
use crate::print::analysis::{self, Limits, SpanKind};
use crate::print::mesh::PMesh;
use shapecraft_doc::{Body, ItemId};
use shapecraft_kernel::{BoolOp, Shape};

fn add(s: &mut Session, shape: Shape) -> ItemId {
    let mesh = Arc::new(s.kernel.tessellate(&shape, shapecraft_doc::project::deflection()).unwrap());
    let id = s.doc.alloc_id();
    let name = s.doc.next_body_name();
    s.doc.bodies.push(Body { id, name, shape, mesh, visible: true, appearance: None, face_colors: Vec::new(), facets: None });
    id
}

fn cube(s: &Session, lo: [f64; 3], size: [f64; 3]) -> Shape {
    s.kernel.make_box(DVec3::from_array(lo), DVec3::from_array(size)).unwrap()
}

fn union(s: &Session, parts: &[Shape]) -> Shape {
    let mut out = parts[0].clone();
    for p in &parts[1..] {
        out = s.kernel.boolean(BoolOp::Union, &out, p).unwrap();
    }
    out
}

fn findings(s: &Session, id: ItemId, lim: &Limits) -> analysis::Findings {
    let b = s.doc.body(id).unwrap();
    analysis::analyze(&PMesh::new(&b.mesh, s.doc.print.pose(id)), lim)
}

#[test]
fn a_plain_block_needs_no_support_and_fits_the_plate() {
    let mut s = session();
    let shape = cube(&s, [0.0, 0.0, 0.0], [20.0, 20.0, 10.0]);
    let id = add(&mut s, shape);
    let f = findings(&s, id, &Limits::default());
    assert!(f.support.is_empty() && f.islands.is_empty() && f.spans.is_empty() && f.thin.is_empty(), "{f:?}");
    assert!((f.contact_area - 400.0).abs() < 1.0, "{}", f.contact_area);
    assert!((f.volume - 4000.0).abs() < 1.0, "{}", f.volume);
    assert!(f.fits && !f.turn_to_fit);
    // Too long for an A1 mini's plate, but it fits turned.
    let lim = Limits { bed: [15.0, 30.0, 30.0], ..Default::default() };
    let tall = cube(&s, [0.0, 0.0, 0.0], [25.0, 10.0, 10.0]);
    let tid = add(&mut s, tall);
    let f = findings(&s, tid, &lim);
    assert!(f.fits && f.turn_to_fit);
}

#[test]
fn an_arch_is_a_bridge_that_is_fine_until_it_is_too_long() {
    let mut s = session();
    let parts = [
        cube(&s, [0.0, 0.0, 0.0], [5.0, 10.0, 10.0]),
        cube(&s, [25.0, 0.0, 0.0], [5.0, 10.0, 10.0]),
        cube(&s, [0.0, 0.0, 10.0], [30.0, 10.0, 3.0]),
    ];
    let shape = union(&s, &parts);
    let id = add(&mut s, shape);
    let f = findings(&s, id, &Limits { bridge: 25.0, ..Default::default() });
    let bridge = f
        .spans
        .iter()
        .find(|x| x.kind == SpanKind::Bridge)
        .unwrap_or_else(|| panic!("a bridge: {:?}", f.spans.iter().map(|x| (x.kind, x.length, x.center)).collect::<Vec<_>>()));
    assert!((bridge.length - 20.0).abs() < 0.2, "{}", bridge.length);
    assert!(f.support.is_empty(), "a 20 mm bridge prints with a 25 mm limit");
    let f = findings(&s, id, &Limits { bridge: 15.0, ..Default::default() });
    assert_eq!(f.long_bridges(&Limits { bridge: 15.0, ..Default::default() }), 1);
    assert!((f.support_area - 200.0).abs() < 2.0, "{}", f.support_area);
    assert!((f.support_volume - 2000.0).abs() < 20.0, "{}", f.support_volume);
}

#[test]
fn a_t_has_ledges_and_the_best_pose_is_upside_down() {
    let mut s = session();
    let parts = [cube(&s, [10.0, 0.0, 0.0], [10.0, 10.0, 20.0]), cube(&s, [0.0, 0.0, 20.0], [30.0, 10.0, 3.0])];
    let shape = union(&s, &parts);
    let id = add(&mut s, shape);
    let f = findings(&s, id, &Limits::default());
    let ledges: Vec<_> = f.spans.iter().filter(|x| x.kind == SpanKind::Ledge).collect();
    assert_eq!(ledges.len(), 2, "{:?}", f.spans);
    assert!(ledges.iter().all(|l| (l.length - 10.0).abs() < 0.2));
    assert!(f.support_area > 150.0);
    let v = s.execute("print_orient", &json!({"body": id.0})).unwrap().value;
    let best = &v["poses"][0];
    assert!(best["support_area"].as_f64().unwrap() < 1.0, "{best}");
    // Upside down (cap on the plate) or on its side (the T's outline on the plate): both need nothing.
    let down: Vec<f64> = serde_json::from_value(best["down"].clone()).unwrap();
    assert!(down[2] > -0.5, "not as modelled: {down:?}");
    let as_modelled = v["as_modelled"]["support_area"].as_f64().unwrap();
    assert!(as_modelled > 150.0, "{as_modelled}");
    // Set it: the model stays, the checks see it upside down.
    s.execute("print_pose", &json!({"items": [id.0], "down": down})).unwrap();
    assert!(s.doc.print.has_pose(id));
    let f = findings(&s, id, &Limits::default());
    assert!(f.support.is_empty() && f.spans.is_empty(), "{f:?}");
    assert!(s.doc.history.is_empty(), "a pose is no History step");
    s.execute("undo", &json!({})).unwrap();
    assert!(!s.doc.print.has_pose(id));
}

#[test]
fn a_floating_lump_starts_in_mid_air_and_thin_walls_and_narrow_gaps_show() {
    let mut s = session();
    let parts = [cube(&s, [0.0, 0.0, 0.0], [5.0, 5.0, 10.0]), cube(&s, [20.0, 0.0, 5.0], [5.0, 5.0, 5.0])];
    let shape = union(&s, &parts);
    let id = add(&mut s, shape);
    let f = findings(&s, id, &Limits::default());
    assert!(f.spans.iter().any(|x| x.kind == SpanKind::Floating));
    assert!(f.islands.iter().any(|p| (p.z - 5.0).abs() < 1e-6 && p.x > 19.0), "{:?}", f.islands);

    let fin = cube(&s, [0.0, 50.0, 0.0], [20.0, 0.5, 10.0]);
    let fid = add(&mut s, fin);
    let f = findings(&s, fid, &Limits::default());
    assert!(!f.thin.is_empty() && f.thin.iter().all(|(_, t)| (t - 0.5).abs() < 1e-3), "{:?}", &f.thin[..f.thin.len().min(3)]);

    let pair = [cube(&s, [0.0, 80.0, 0.0], [10.0, 10.0, 10.0]), cube(&s, [10.1, 80.0, 0.0], [10.0, 10.0, 10.0])];
    let shape = union(&s, &pair);
    let gid = add(&mut s, shape);
    let f = findings(&s, gid, &Limits::default());
    assert!(!f.narrow.is_empty() && f.narrow.iter().all(|(_, g)| (g - 0.1).abs() < 1e-3));
}

#[test]
fn clearances_between_parts_find_tight_gaps_and_overlaps() {
    let mut s = session();
    let shapes = [
        cube(&s, [0.0, 0.0, 0.0], [10.0, 10.0, 10.0]),
        cube(&s, [10.15, 0.0, 0.0], [10.0, 10.0, 10.0]),
        cube(&s, [5.0, 20.0, 0.0], [10.0, 10.0, 10.0]),
        cube(&s, [12.0, 22.0, 2.0], [10.0, 5.0, 5.0]),
    ];
    let ids: Vec<ItemId> = shapes.into_iter().map(|x| add(&mut s, x)).collect();
    let v = s.execute("print_check", &json!({"items": ids.iter().map(|i| i.0).collect::<Vec<_>>()})).unwrap().value;
    let c = v["clearances"].as_array().unwrap();
    let tight = c.iter().find(|x| x["a"] == ids[0].0 && x["b"] == ids[1].0).expect("the 0.15 gap");
    assert!((tight["min_gap"].as_f64().unwrap() - 0.15).abs() < 1e-3 && tight["overlap"] == false, "{tight}");
    let hit = c.iter().find(|x| x["a"] == ids[2].0 && x["b"] == ids[3].0).expect("the overlap");
    assert_eq!(hit["overlap"], true);
    assert_eq!(c.len(), 2, "{c:?}");
}

#[test]
fn a_side_hole_becomes_a_teardrop_and_stops_needing_support() {
    let mut s = session();
    let block = cube(&s, [0.0, 0.0, 0.0], [20.0, 20.0, 20.0]);
    let hole = s.kernel.extrude_circle(DVec3::new(-1.0, 10.0, 10.0), 4.0, DVec3::X * 22.0).unwrap();
    let shape = s.kernel.boolean(BoolOp::Subtract, &block, &hole).unwrap();
    let id = add(&mut s, shape);
    let lim = Limits::default();
    let before = findings(&s, id, &lim).support_area;
    assert!(before > 10.0, "the hole's roof overhangs: {before}");
    let holes = crate::print::side_holes(&s, id, 1.5).unwrap();
    assert_eq!(holes.len(), 1);
    assert!((holes[0].radius - 4.0).abs() < 0.05);
    let v0 = super::volume(&mut s);
    s.execute("print_teardrop", &json!({"body": id.0, "all": true})).unwrap();
    let cut = v0 - super::volume(&mut s);
    assert!(cut > 1.0 && cut < 100.0, "roof volume {cut}");
    let after = findings(&s, id, &lim).support_area;
    assert!(after < before * 0.2, "{before} → {after}");
    assert!(crate::print::side_holes(&s, id, 1.5).unwrap().is_empty());
    assert_eq!(s.doc.history.last().unwrap().kind, "print_teardrop");
    // Stood on its end the hole is upright: nothing to fix.
    s.execute("undo", &json!({})).unwrap();
    s.execute("print_pose", &json!({"items": [id.0], "down": [-1, 0, 0]})).unwrap();
    assert!(crate::print::side_holes(&s, id, 1.5).unwrap().is_empty());
}

#[test]
fn the_base_chamfer_bevels_only_the_edges_on_the_plate() {
    let mut s = session();
    let shape = cube(&s, [0.0, 0.0, 0.0], [20.0, 10.0, 5.0]);
    let id = add(&mut s, shape);
    assert_eq!(crate::print::base_edges(&s, id).unwrap().len(), 4);
    let v0 = super::volume(&mut s);
    s.execute("print_base_chamfer", &json!({"body": id.0, "distance": 0.5})).unwrap();
    let cut = v0 - super::volume(&mut s);
    // A 0.5 × 0.5 / 2 prism along 60 mm of edge.
    assert!((cut - 7.5).abs() < 0.2, "{cut}");
}

#[test]
fn the_fit_test_makes_a_bar_and_a_peg() {
    let mut s = session();
    let v = s.execute("print_fit_test", &json!({"diameter": 6, "clearances": [0.3, 0.1, 0.2]})).unwrap().value;
    assert_eq!(v["bodies"].as_array().unwrap().len(), 2);
    assert_eq!(v["clearances"], json!([0.1, 0.2, 0.3]));
    assert!(s.doc.bodies[0].name.starts_with("Fit Test"));
    // Three holes through the bar: 3 × π r² × 5 out of the block.
    let bar = s.kernel.mass_props(&s.doc.bodies[0].shape).unwrap().volume;
    let pitch = 6.0 + 0.6 + 4.0;
    let block = (pitch * 3.0 + 2.0) * 16.0 * 5.0;
    let holes: f64 = [0.1, 0.2, 0.3].iter().map(|c| std::f64::consts::PI * (3.0 + c) * (3.0 + c) * 5.0).sum();
    assert!(block - holes - bar > 0.0 && block - holes - bar < 40.0, "notches only: {}", block - holes - bar);
    // Its notches' floors are low points, but they stand on the bar: nothing starts in mid-air.
    for id in [s.doc.bodies[0].id, s.doc.bodies[1].id] {
        let f = findings(&s, id, &Limits::default());
        assert!(f.islands.is_empty(), "{:?}", f.islands);
    }
}

#[test]
fn colours_slightly_off_a_spool_snap_to_it() {
    let mut s = session();
    let shape = cube(&s, [0.0, 0.0, 0.0], [10.0, 10.0, 10.0]);
    let id = add(&mut s, shape);
    // Bambu PLA Basic Red is #C12E1F; this is a touch off. Face 0 is a colour of its own (far from any spool).
    s.execute(
        "set_appearance",
        &json!({"items": [id.0], "appearance": {"name": "Red", "color": [0.77, 0.19, 0.13], "metal": 0, "gloss": 0.3}}),
    )
    .unwrap();
    s.execute("set_face_color", &json!({"body": id.0, "faces": [0], "color": [0.5, 0.95, 0.1]})).unwrap();
    let (sp, d) = crate::print::spools::nearest([0.77, 0.19, 0.13]);
    assert_eq!(sp.name, "Red");
    assert!(d > 0.6 && d < 3.0, "{d}");
    s.execute("print_snap_colors", &json!({})).unwrap();
    let b = s.doc.body(id).unwrap();
    let c = b.appearance.as_ref().unwrap().color;
    assert_eq!(c.map(|v| (v * 255.0).round() as u32), [0xC1, 0x2E, 0x1F]);
    let near = crate::print::spools::nearest([0.5, 0.95, 0.1]).1;
    if near > crate::print::spools::SLIGHTLY_OFF {
        assert_eq!(b.face_colors[0].1, [0.5, 0.95, 0.1], "a colour far from every spool stays");
    }
}

#[test]
fn a_3mf_carries_painted_faces_per_triangle_and_bodies_go_in_their_print_pose() {
    let mut s = session();
    let shape = cube(&s, [0.0, 0.0, 0.0], [10.0, 10.0, 50.0]);
    let id = add(&mut s, shape);
    s.execute("set_appearance", &json!({"items": [id.0], "appearance": {"name": "White", "color": [1, 1, 1], "metal": 0, "gloss": 0.3}}))
        .unwrap();
    s.execute("set_face_color", &json!({"body": id.0, "faces": [0], "color": [0, 0, 0]})).unwrap();
    let dir = std::env::temp_dir().join(format!("shapecraft-print-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("p.3mf");
    s.execute("export_3mf", &json!({"path": path})).unwrap();
    let parts = crate::formats::read_3mf(&std::fs::read(&path).unwrap()).unwrap();
    assert_eq!(parts.len(), 1);
    let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
    assert!(text.contains("#000000FF") && text.contains("#FFFFFFFF"));
    let painted = text.matches(" p1=\"1\"").count();
    assert!(painted >= 2, "the black face's triangles: {painted}");

    // Lying down for printing: 10 mm tall in the file, on the plate, the model untouched.
    s.execute("print_pose", &json!({"items": [id.0], "down": [1, 0, 0]})).unwrap();
    let stl = dir.join("p.stl");
    s.execute("export_stl", &json!({"path": stl, "print_pose": true, "printer": "bambu-a1-mini"})).unwrap();
    let (pts, _) = crate::formats::read_stl(&std::fs::read(&stl).unwrap()).unwrap();
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in &pts {
        for k in 0..3 {
            lo[k] = lo[k].min(p[k]);
            hi[k] = hi[k].max(p[k]);
        }
    }
    assert!((hi[2] - lo[2] - 10.0).abs() < 1e-3 && lo[2].abs() < 1e-3, "{lo:?} {hi:?}");
    assert!(lo[0] >= 0.0 && hi[0] <= 180.0 && lo[1] >= 0.0 && hi[1] <= 180.0, "on the A1 mini's plate: {lo:?} {hi:?}");
    let (_, model_hi) = s.doc.body(id).unwrap().mesh.bounds().unwrap();
    assert!((model_hi[2] - 50.0).abs() < 1e-3);
    let _ = std::fs::remove_dir_all(&dir);
}
